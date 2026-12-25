//! Generic multi-connection Range downloader for arbitrary URLs.
//!
//! Deliberately independent of the workshop queue: it probes the server for
//! partial-content support, splits the file into N segments, and falls back to a
//! single stream when the server ignores `Range`. Progress is pushed to the UI
//! through the `generic-download` event, and a shared flag allows cancelling.

use crate::error::AppError;
use crate::models::{GenericDownloadEvent, GenericDownloadResult};
use futures_util::StreamExt;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_RANGE, RANGE, USER_AGENT};
use reqwest::StatusCode;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

const CHROME_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Files below this size gain nothing from parallel segments.
const MIN_MULTI_PART_BYTES: u64 = 2 * 1024 * 1024;
const MAX_CONNECTIONS: u32 = 8;
const SEGMENT_RETRIES: u32 = 3;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

struct Progress {
    done: AtomicU64,
    total: AtomicU64,
}

impl Progress {
    fn new(total: u64) -> Self {
        Self {
            done: AtomicU64::new(0),
            total: AtomicU64::new(total),
        }
    }

    fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }

    fn set_total(&self, total: u64) {
        if total > 0 {
            self.total.store(total, Ordering::Relaxed);
        }
    }

    fn snapshot(&self) -> (u64, u64) {
        (
            self.done.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }
}

struct Probe {
    final_url: String,
    total: u64,
    ranged: bool,
    filename: Option<String>,
}

/// Sends a two-byte ranged request to learn size, range support and file name.
async fn probe(client: &reqwest::Client, url: &str) -> Result<Probe, AppError> {
    let resp = client
        .get(url)
        .header(USER_AGENT, CHROME_USER_AGENT)
        .header(RANGE, "bytes=0-1")
        .send()
        .await?;
    let status = resp.status();
    let final_url = resp.url().to_string();
    let filename = resp
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|value| value.to_str().ok())
        .and_then(parse_disposition_filename);

    if status == StatusCode::PARTIAL_CONTENT {
        let total = parse_content_range_total(
            resp.headers()
                .get(CONTENT_RANGE)
                .and_then(|value| value.to_str().ok()),
        )
        .unwrap_or(0);
        return Ok(Probe {
            final_url,
            total,
            ranged: total > 0,
            filename,
        });
    }

    if status.is_success() {
        let total = resp.content_length().unwrap_or(0);
        return Ok(Probe {
            final_url,
            total,
            ranged: false,
            filename,
        });
    }

    Err(AppError::Parse(format!(
        "下载失败：服务器返回 HTTP {status}"
    )))
}

pub async fn download(
    client: reqwest::Client,
    app: Option<AppHandle>,
    task_id: &str,
    url: &str,
    dest_dir: &Path,
    filename_override: Option<&str>,
    connections: u32,
    cancel: Arc<AtomicBool>,
) -> Result<GenericDownloadResult, AppError> {
    let started = Instant::now();
    let probed = match probe(&client, url).await {
        Ok(probed) => probed,
        Err(err) => {
            crate::logger::warn("download", &format!("generic download probe failed: {url}: {err}"));
            emit(
                &app,
                GenericDownloadEvent {
                    task_id: task_id.to_string(),
                    bytes_downloaded: 0,
                    total_bytes: 0,
                    speed_bps: 0,
                    eta_seconds: None,
                    connections: 1,
                    status: "failed".to_string(),
                    message: err.to_string(),
                },
            );
            return Err(err);
        }
    };

    let file_name = pick_filename(
        filename_override,
        probed.filename.as_deref(),
        &probed.final_url,
        url,
    );
    fs::create_dir_all(dest_dir).await?;
    let dest = dest_dir.join(&file_name);
    let part = dest_dir.join(format!("{file_name}.part"));
    let _ = fs::remove_file(&part).await;

    let wanted = connections.clamp(1, MAX_CONNECTIONS);
    let segments = if probed.ranged && probed.total >= MIN_MULTI_PART_BYTES {
        wanted
    } else {
        1
    };
    let ranged = segments > 1;

    let progress = Arc::new(Progress::new(probed.total));
    let stop_reporting = Arc::new(AtomicBool::new(false));
    let reporter = spawn_reporter(
        app.clone(),
        task_id.to_string(),
        progress.clone(),
        stop_reporting.clone(),
        segments,
    );

    let outcome = if ranged {
        download_ranged(
            &client,
            &probed.final_url,
            &part,
            probed.total,
            segments,
            progress.clone(),
            cancel.clone(),
        )
        .await
    } else {
        download_single(
            &client,
            &probed.final_url,
            &part,
            progress.clone(),
            cancel.clone(),
        )
        .await
    };

    stop_reporting.store(true, Ordering::Relaxed);
    let _ = reporter.await;

    if let Err(err) = outcome {
        crate::logger::warn(
            "download",
            &format!(
                "generic download failed: {url} ({}, {} byte(s) written): {err}",
                segments,
                progress.snapshot().0
            ),
        );
        let _ = fs::remove_file(&part).await;
        let status = if cancel.load(Ordering::Relaxed) {
            "cancelled"
        } else {
            "failed"
        };
        emit(
            &app,
            GenericDownloadEvent {
                task_id: task_id.to_string(),
                bytes_downloaded: progress.snapshot().0,
                total_bytes: progress.snapshot().1,
                speed_bps: 0,
                eta_seconds: None,
                connections: segments,
                status: status.to_string(),
                message: err.to_string(),
            },
        );
        return Err(err);
    }

    let (done, total) = progress.snapshot();
    let expected = if total > 0 { total } else { done };
    if expected > 0 && done != expected {
        let _ = fs::remove_file(&part).await;
        let err = AppError::Parse(format!(
            "下载不完整：已写入 {done} 字节，期望 {expected} 字节"
        ));
        emit(
            &app,
            GenericDownloadEvent {
                task_id: task_id.to_string(),
                bytes_downloaded: done,
                total_bytes: expected,
                speed_bps: 0,
                eta_seconds: None,
                connections: segments,
                status: "failed".to_string(),
                message: err.to_string(),
            },
        );
        return Err(err);
    }

    move_into_place(&part, &dest).await?;
    let elapsed_ms = started.elapsed().as_millis() as u64;

    // Final integrity gate: size mismatch or a broken archive fails the task.
    let verified = match crate::verify::ensure_staged_ok(&dest, Some(expected)) {
        Ok(report) => report,
        Err(err) => {
            let _ = fs::remove_file(&dest).await;
            emit(
                &app,
                GenericDownloadEvent {
                    task_id: task_id.to_string(),
                    bytes_downloaded: done,
                    total_bytes: expected,
                    speed_bps: 0,
                    eta_seconds: None,
                    connections: segments,
                    status: "failed".to_string(),
                    message: err.to_string(),
                },
            );
            return Err(err);
        }
    };

    crate::logger::info(
        "download",
        &format!(
            "generic download done: {} ({} bytes, {} conns, {}, sha256={}, {elapsed_ms} ms)",
            dest.display(),
            expected,
            segments,
            verified.kind.as_str(),
            verified.sha256
        ),
    );
    emit(
        &app,
        GenericDownloadEvent {
            task_id: task_id.to_string(),
            bytes_downloaded: expected,
            total_bytes: expected,
            speed_bps: 0,
            eta_seconds: Some(0),
            connections: segments,
            status: "completed".to_string(),
            message: String::new(),
        },
    );

    Ok(GenericDownloadResult {
        task_id: task_id.to_string(),
        path: dest.to_string_lossy().to_string(),
        bytes: expected,
        total_bytes: expected,
        connections: segments,
        ranged,
        elapsed_ms,
    })
}

async fn download_single(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    progress: Arc<Progress>,
    cancel: Arc<AtomicBool>,
) -> Result<(), AppError> {
    let resp = client
        .get(url)
        .header(USER_AGENT, CHROME_USER_AGENT)
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(AppError::Parse(format!(
            "下载失败：服务器返回 HTTP {}",
            resp.status()
        )));
    }
    if let Some(len) = resp.content_length() {
        progress.set_total(len);
    }

    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(part)
        .await?;
    let mut stream = resp.bytes_stream();

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = file.flush().await;
            return Err(AppError::Internal("下载已取消".into()));
        }
        match stream.next().await {
            Some(Ok(chunk)) => {
                file.write_all(&chunk).await?;
                progress.add(chunk.len() as u64);
            }
            Some(Err(err)) => {
                let _ = file.flush().await;
                return Err(AppError::Http(err));
            }
            None => break,
        }
    }

    file.flush().await?;
    Ok(())
}

async fn download_ranged(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    total: u64,
    segments: u32,
    progress: Arc<Progress>,
    cancel: Arc<AtomicBool>,
) -> Result<(), AppError> {
    {
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(part)
            .await?;
        file.set_len(total).await?;
    }

    let chunk = total.div_ceil(segments as u64);
    let mut handles = Vec::new();
    for index in 0..segments as u64 {
        let start = index * chunk;
        if start >= total {
            break;
        }
        let end = ((index + 1) * chunk).min(total) - 1;
        handles.push(tokio::spawn(download_segment(
            client.clone(),
            url.to_string(),
            part.to_path_buf(),
            start,
            end,
            progress.clone(),
            cancel.clone(),
        )));
    }

    let mut first_error: Option<AppError> = None;
    for handle in handles {
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(err.into());
                }
            }
        }
    }

    match first_error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

async fn download_segment(
    client: reqwest::Client,
    url: String,
    part: PathBuf,
    start: u64,
    end: u64,
    progress: Arc<Progress>,
    cancel: Arc<AtomicBool>,
) -> Result<(), AppError> {
    let mut pos = start;
    let mut attempt: u32 = 0;

    while pos <= end {
        if cancel.load(Ordering::Relaxed) {
            return Err(AppError::Internal("下载已取消".into()));
        }
        attempt += 1;
        if attempt > SEGMENT_RETRIES {
            return Err(AppError::Parse(format!(
                "分段下载失败（bytes={pos}-{end}），服务器多次中断连接"
            )));
        }

        let sent = client
            .get(&url)
            .header(USER_AGENT, CHROME_USER_AGENT)
            .header(RANGE, format!("bytes={pos}-{end}"))
            .send()
            .await;

        let resp = match sent {
            Ok(resp) if resp.status() == StatusCode::PARTIAL_CONTENT => resp,
            Ok(resp) => {
                crate::logger::warn(
                    "download",
                    &format!(
                        "segment bytes={start}-{end}: server replied {}, retrying",
                        resp.status()
                    ),
                );
                tokio::time::sleep(Duration::from_millis(400 * attempt as u64)).await;
                continue;
            }
            Err(err) => {
                crate::logger::warn(
                    "download",
                    &format!("segment bytes={start}-{end}: {err}, retrying"),
                );
                tokio::time::sleep(Duration::from_millis(400 * attempt as u64)).await;
                continue;
            }
        };

        let mut file = OpenOptions::new().write(true).open(&part).await?;
        file.seek(SeekFrom::Start(pos)).await?;
        let mut stream = resp.bytes_stream();

        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = file.flush().await;
                return Err(AppError::Internal("下载已取消".into()));
            }
            match stream.next().await {
                Some(Ok(chunk)) => {
                    let remaining = (end - pos + 1) as usize;
                    let slice = &chunk[..chunk.len().min(remaining)];
                    if let Err(err) = file.write_all(slice).await {
                        crate::logger::warn(
                            "download",
                            &format!("segment bytes={start}-{end}: write failed {err}"),
                        );
                        break;
                    }
                    pos += slice.len() as u64;
                    progress.add(slice.len() as u64);
                    if pos > end {
                        break;
                    }
                }
                Some(Err(err)) => {
                    crate::logger::warn(
                        "download",
                        &format!("segment bytes={start}-{end}: stream error {err}"),
                    );
                    break;
                }
                None => break,
            }
        }
        let _ = file.flush().await;

        if pos > end {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(300 * attempt as u64)).await;
    }

    Ok(())
}

fn spawn_reporter(
    app: Option<AppHandle>,
    task_id: String,
    progress: Arc<Progress>,
    stop: Arc<AtomicBool>,
    connections: u32,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_at = Instant::now();
        let mut last_bytes = 0u64;
        let mut ema: f64 = 0.0;
        loop {
            tokio::time::sleep(PROGRESS_INTERVAL).await;
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let (done, total) = progress.snapshot();
            let secs = last_at.elapsed().as_secs_f64().max(0.001);
            let instant = done.saturating_sub(last_bytes) as f64 / secs;
            ema = if ema == 0.0 {
                instant
            } else {
                0.3 * instant + 0.7 * ema
            };
            let speed = ema.round().max(0.0) as u64;
            let eta = if speed > 0 && total > done {
                Some((total - done) / speed)
            } else {
                None
            };
            emit(
                &app,
                GenericDownloadEvent {
                    task_id: task_id.clone(),
                    bytes_downloaded: done,
                    total_bytes: total,
                    speed_bps: speed,
                    eta_seconds: eta,
                    connections,
                    status: "downloading".to_string(),
                    message: String::new(),
                },
            );
            last_at = Instant::now();
            last_bytes = done;
        }
    })
}

fn emit(app: &Option<AppHandle>, event: GenericDownloadEvent) {
    if let Some(handle) = app {
        let _ = handle.emit("generic-download", event);
    }
}

async fn move_into_place(part: &Path, dest: &Path) -> Result<(), AppError> {
    if dest.exists() {
        let _ = fs::remove_file(dest).await;
    }
    match fs::rename(part, dest).await {
        Ok(()) => Ok(()),
        Err(_) => {
            fs::copy(part, dest).await?;
            let _ = fs::remove_file(part).await;
            Ok(())
        }
    }
}

fn parse_content_range_total(header: Option<&str>) -> Option<u64> {
    let raw = header?.trim();
    let slash = raw.rfind('/')?;
    let total = raw[slash + 1..].trim();
    if total.is_empty() || total == "*" {
        return None;
    }
    total.parse::<u64>().ok()
}

fn parse_disposition_filename(header: &str) -> Option<String> {
    for part in header.split(';') {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();
        let rest = if let Some(rest) = lower.strip_prefix("filename*=") {
            let original = &trimmed[trimmed.len() - rest.len()..];
            original.split("''").last().unwrap_or(original)
        } else if let Some(rest) = lower.strip_prefix("filename=") {
            &trimmed[trimmed.len() - rest.len()..]
        } else {
            continue;
        };
        let candidate = rest.trim().trim_matches('"').trim();
        if !candidate.is_empty() {
            return Some(candidate.to_string());
        }
    }
    None
}

fn pick_filename(
    override_name: Option<&str>,
    disposition: Option<&str>,
    final_url: &str,
    raw_url: &str,
) -> String {
    if let Some(name) = override_name.map(str::trim).filter(|name| !name.is_empty()) {
        return sanitize_file_name(name, "download");
    }
    if let Some(name) = disposition {
        return sanitize_file_name(name, "download");
    }
    let from_url = url_segment_name(final_url)
        .or_else(|| url_segment_name(raw_url))
        .unwrap_or_else(|| "download".to_string());
    sanitize_file_name(&from_url, "download")
}

fn url_segment_name(url: &str) -> Option<String> {
    let without_fragment = url.split('#').next().unwrap_or(url);
    let without_query = without_fragment.split('?').next().unwrap_or(without_fragment);
    let segment = without_query.rsplit('/').next()?.trim();
    if segment.is_empty() {
        return None;
    }
    Some(segment.to_string())
}

fn sanitize_file_name(raw: &str, fallback: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let trimmed = cleaned.trim().trim_matches('.').trim();
    let mut name = if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    };
    if name.chars().count() > 120 {
        name = name.chars().take(120).collect();
    }
    if !name.contains('.') {
        name.push_str(".bin");
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range_total_is_parsed() {
        assert_eq!(parse_content_range_total(Some("bytes 0-1/12345")), Some(12345));
        assert_eq!(parse_content_range_total(Some("bytes */1024")), Some(1024));
        assert_eq!(parse_content_range_total(Some("bytes 0-1/*")), None);
    }

    #[test]
    fn filename_prefers_override_then_disposition_then_url() {
        assert_eq!(
            pick_filename(Some("my file.zip"), None, "https://x/y/a.bin", "https://x/y/a.bin"),
            "my file.zip"
        );
        assert_eq!(
            parse_disposition_filename("attachment; filename=\"pack.7z\"").as_deref(),
            Some("pack.7z")
        );
        assert_eq!(
            parse_disposition_filename("attachment; filename*=UTF-8''na%20me.zip").as_deref(),
            Some("na%20me.zip")
        );
        assert_eq!(
            pick_filename(None, Some("pack.7z"), "https://x/y/a.bin", "https://x/y/a.bin"),
            "pack.7z"
        );
        assert_eq!(
            pick_filename(None, None, "https://cdn.example.com/files/mod_v2.zip?x=1", ""),
            "mod_v2.zip"
        );
    }

    #[test]
    fn sanitize_strips_illegal_characters_and_adds_extension() {
        assert_eq!(sanitize_file_name("a:b/c", "download"), "a_b_c.bin");
        assert_eq!(sanitize_file_name("...", "download"), "download.bin");
    }
}
