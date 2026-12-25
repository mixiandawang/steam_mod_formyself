use crate::db::Database;
use crate::error::AppError;
use crate::models::{DownloadJob, DownloadPathKind, DownloadProgressEvent, DownloadStatus};
use futures_util::StreamExt;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_RANGE, RANGE};
use reqwest::StatusCode;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(100);
const EMA_ALPHA: f64 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelReason {
    Pause,
    Cancel,
}

#[derive(Debug, Clone)]
pub struct DownloadControl {
    pub token: CancellationToken,
    reason: Arc<AtomicU8>,
}

impl Default for DownloadControl {
    fn default() -> Self {
        Self::new()
    }
}

impl DownloadControl {
    pub fn new() -> Self {
        Self {
            token: CancellationToken::new(),
            reason: Arc::new(AtomicU8::new(0)),
        }
    }

    pub fn pause(&self) {
        self.reason.store(1, Ordering::SeqCst);
        self.token.cancel();
    }

    pub fn cancel(&self) {
        self.reason.store(2, Ordering::SeqCst);
        self.token.cancel();
    }

    pub fn cancel_reason(&self) -> Option<CancelReason> {
        match self.reason.load(Ordering::SeqCst) {
            1 => Some(CancelReason::Pause),
            2 => Some(CancelReason::Cancel),
            _ => {
                if self.token.is_cancelled() {
                    Some(CancelReason::Cancel)
                } else {
                    None
                }
            }
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpDownloadOutcome {
    Completed {
        staged_path: PathBuf,
        bytes_downloaded: u64,
        total_bytes: u64,
    },
    Paused {
        bytes_downloaded: u64,
        total_bytes: u64,
    },
    Cancelled,
}

pub async fn download_http_fast_path(
    client: &reqwest::Client,
    db: &Database,
    job: &DownloadJob,
    staging_dir: &Path,
    control: &DownloadControl,
    app_handle: Option<&AppHandle>,
) -> Result<HttpDownloadOutcome, AppError> {
    let file_url = job
        .file_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::InvalidInput("HTTP fast-path requires non-empty file_url".into()))?;

    let http_dir = staging_dir.join("http");
    fs::create_dir_all(&http_dir).await?;
    let part_path = http_dir.join(format!("{}.part", job.job_id));

    if let Some(reason) = control.cancel_reason() {
        return handle_interrupt(reason, &part_path, 0, job.file_size, job, app_handle).await;
    }

    let existing_len = match fs::metadata(&part_path).await {
        Ok(meta) => meta.len(),
        Err(_) => 0,
    };

    let mut req = client.get(file_url);
    if existing_len > 0 {
        req = req.header(RANGE, format!("bytes={existing_len}-"));
    }

    let mut resp = tokio::select! {
        _ = control.token.cancelled() => {
            let reason = control.cancel_reason().unwrap_or(CancelReason::Cancel);
            return handle_interrupt(reason, &part_path, existing_len, job.file_size, job, app_handle).await;
        }
        res = req.send() => res?,
    };

    let mut content_disposition = resp
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let mut bytes_downloaded: u64;
    let mut total_bytes: u64;
    let mut append_mode = false;
    let mut already_complete = false;

    match resp.status() {
        StatusCode::PARTIAL_CONTENT => {
            append_mode = true;
            bytes_downloaded = existing_len;
            total_bytes = parse_content_range_total(
                resp.headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok()),
            )
            .or_else(|| resp.content_length().map(|len| existing_len + len))
            .unwrap_or(job.file_size.max(existing_len));
        }
        StatusCode::OK => {
            bytes_downloaded = 0;
            total_bytes = resp.content_length().unwrap_or(job.file_size);
        }
        StatusCode::RANGE_NOT_SATISFIABLE => {
            let range_total = parse_content_range_total(
                resp.headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok()),
            );
            let expected = range_total.unwrap_or(job.file_size);
            if existing_len > 0 && expected > 0 && existing_len == expected {
                bytes_downloaded = existing_len;
                total_bytes = existing_len;
                already_complete = true;
            } else {
                let _ = fs::remove_file(&part_path).await;
                resp = client.get(file_url).send().await?;
                if !resp.status().is_success() {
                    return Err(AppError::Parse(format!(
                        "HTTP fast-path download failed with status {}",
                        resp.status()
                    )));
                }
                content_disposition = resp
                    .headers()
                    .get(CONTENT_DISPOSITION)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                bytes_downloaded = 0;
                total_bytes = resp.content_length().unwrap_or(job.file_size);
            }
        }
        other => {
            return Err(AppError::Parse(format!(
                "HTTP fast-path download failed with status {other}"
            )));
        }
    }

    if !already_complete {
        let mut file = if append_mode {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&part_path)
                .await?
        } else {
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)
                .await?
        };

        let _ = db.update_download_job_progress(&job.job_id, bytes_downloaded, Some(total_bytes));

        let mut stream = resp.bytes_stream();
        let mut ema_bps: f64 = 0.0;
        let mut last_emit = Instant::now();
        let mut window_start = Instant::now();
        let mut window_bytes: u64 = 0;

        loop {
            let next_chunk = tokio::select! {
                _ = control.token.cancelled() => {
                    let _ = file.flush().await;
                    drop(file);
                    let reason = control.cancel_reason().unwrap_or(CancelReason::Cancel);
                    let _ = db.update_download_job_progress(&job.job_id, bytes_downloaded, Some(total_bytes));
                    return handle_interrupt(reason, &part_path, bytes_downloaded, total_bytes, job, app_handle).await;
                }
                chunk = stream.next() => chunk,
            };

            match next_chunk {
                Some(Ok(bytes)) => {
                    file.write_all(&bytes).await?;
                    let chunk_len = bytes.len() as u64;
                    bytes_downloaded = bytes_downloaded.saturating_add(chunk_len);
                    window_bytes = window_bytes.saturating_add(chunk_len);
                    if total_bytes < bytes_downloaded {
                        total_bytes = bytes_downloaded;
                    }

                    let elapsed = last_emit.elapsed();
                    if elapsed >= PROGRESS_EMIT_INTERVAL {
                        let win_secs = window_start.elapsed().as_secs_f64().max(0.001);
                        let inst_bps = (window_bytes as f64) / win_secs;
                        ema_bps = if ema_bps == 0.0 {
                            inst_bps
                        } else {
                            EMA_ALPHA * inst_bps + (1.0 - EMA_ALPHA) * ema_bps
                        };

                        let speed_bps = ema_bps.round().max(0.0) as u64;
                        let eta_seconds = if speed_bps > 0 && total_bytes > bytes_downloaded {
                            Some((total_bytes - bytes_downloaded) / speed_bps)
                        } else {
                            None
                        };

                        let _ = db.update_download_job_progress(
                            &job.job_id,
                            bytes_downloaded,
                            Some(total_bytes),
                        );

                        emit_progress(
                            app_handle,
                            DownloadProgressEvent {
                                job_id: job.job_id.clone(),
                                bytes_downloaded,
                                total_bytes,
                                speed_bps,
                                eta_seconds,
                                status: DownloadStatus::Downloading,
                                path_used: DownloadPathKind::HttpFastPath,
                            },
                        );

                        last_emit = Instant::now();
                        window_start = Instant::now();
                        window_bytes = 0;
                    }
                }
                Some(Err(e)) => {
                    let _ = file.flush().await;
                    let _ = db.update_download_job_progress(
                        &job.job_id,
                        bytes_downloaded,
                        Some(total_bytes),
                    );
                    return Err(AppError::Http(e));
                }
                None => {
                    file.flush().await?;
                    break;
                }
            }
        }
    }

    let final_total = total_bytes.max(bytes_downloaded);
    let _ = db.update_download_job_progress(&job.job_id, bytes_downloaded, Some(final_total));

    emit_progress(
        app_handle,
        DownloadProgressEvent {
            job_id: job.job_id.clone(),
            bytes_downloaded,
            total_bytes: final_total,
            speed_bps: 0,
            eta_seconds: Some(0),
            status: DownloadStatus::Downloading,
            path_used: DownloadPathKind::HttpFastPath,
        },
    );

    let filename = determine_output_filename(
        &job.title,
        &job.published_file_id,
        content_disposition.as_deref(),
        file_url,
        &part_path,
    );

    let completed_dir = staging_dir
        .join("completed")
        .join(job.app_id.to_string())
        .join(&job.published_file_id);
    fs::create_dir_all(&completed_dir).await?;
    let dest_path = completed_dir.join(filename);

    move_part_atomically(&part_path, &dest_path).await?;

    // Size + structure + digest check before the file is handed to the installer.
    match crate::verify::ensure_staged_ok(&dest_path, Some(final_total)) {
        Ok(report) => crate::logger::info(
            "download",
            &format!(
                "verified {} ({}, {} bytes, sha256={})",
                dest_path.display(),
                report.kind.as_str(),
                report.bytes,
                report.sha256
            ),
        ),
        Err(err) => {
            let _ = fs::remove_file(&dest_path).await;
            return Err(err);
        }
    }

    Ok(HttpDownloadOutcome::Completed {
        staged_path: dest_path,
        bytes_downloaded,
        total_bytes: final_total,
    })
}

async fn handle_interrupt(
    reason: CancelReason,
    part_path: &Path,
    bytes_downloaded: u64,
    total_bytes: u64,
    job: &DownloadJob,
    app_handle: Option<&AppHandle>,
) -> Result<HttpDownloadOutcome, AppError> {
    match reason {
        CancelReason::Pause => {
            emit_progress(
                app_handle,
                DownloadProgressEvent {
                    job_id: job.job_id.clone(),
                    bytes_downloaded,
                    total_bytes,
                    speed_bps: 0,
                    eta_seconds: None,
                    status: DownloadStatus::Paused,
                    path_used: DownloadPathKind::HttpFastPath,
                },
            );
            Ok(HttpDownloadOutcome::Paused {
                bytes_downloaded,
                total_bytes,
            })
        }
        CancelReason::Cancel => {
            let _ = fs::remove_file(part_path).await;
            emit_progress(
                app_handle,
                DownloadProgressEvent {
                    job_id: job.job_id.clone(),
                    bytes_downloaded: 0,
                    total_bytes,
                    speed_bps: 0,
                    eta_seconds: None,
                    status: DownloadStatus::Cancelled,
                    path_used: DownloadPathKind::HttpFastPath,
                },
            );
            Ok(HttpDownloadOutcome::Cancelled)
        }
    }
}

pub fn emit_progress(app_handle: Option<&AppHandle>, event: DownloadProgressEvent) {
    if let Some(handle) = app_handle {
        let _ = handle.emit("download-progress", event);
    }
}

async fn move_part_atomically(src: &Path, dst: &Path) -> Result<(), AppError> {
    if dst.exists() {
        let _ = fs::remove_file(dst).await;
    }
    match fs::rename(src, dst).await {
        Ok(()) => Ok(()),
        Err(_) => {
            fs::copy(src, dst).await?;
            let _ = fs::remove_file(src).await;
            Ok(())
        }
    }
}

fn parse_content_range_total(header: Option<&str>) -> Option<u64> {
    let raw = header?.trim();
    let slash_idx = raw.rfind('/')?;
    let total_part = raw[slash_idx + 1..].trim();
    if total_part == "*" {
        return None;
    }
    total_part.parse::<u64>().ok()
}

pub fn sanitize_filename_stem(raw: &str, fallback_id: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control()
            || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let trimmed = cleaned.trim().trim_matches('.').trim();
    let base = if trimmed.is_empty() {
        fallback_id.trim()
    } else {
        trimmed
    };

    let upper = base.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );

    let mut out = if is_reserved {
        format!("_{base}")
    } else {
        base.to_string()
    };

    if out.len() > 100 {
        out = out.chars().take(100).collect();
    }
    out
}

fn extract_extension_from_name(name: &str) -> Option<String> {
    let lower = name.trim().to_ascii_lowercase();
    if lower.ends_with(".tar.gz") {
        return Some("tar.gz".to_string());
    }
    let dot_pos = lower.rfind('.')?;
    let ext = &lower[dot_pos + 1..];
    if ext.is_empty() || ext.len() > 10 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(ext.to_string())
}

fn parse_content_disposition_filename(header: &str) -> Option<String> {
    for part in header.split(';') {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("filename*=") {
            let orig_rest = &trimmed[trimmed.len() - rest.len()..];
            let candidate = orig_rest
                .split("''")
                .last()
                .unwrap_or(orig_rest)
                .trim()
                .trim_matches('"');
            if !candidate.is_empty() {
                return Some(candidate.to_string());
            }
        } else if let Some(rest) = lower.strip_prefix("filename=") {
            let orig_rest = &trimmed[trimmed.len() - rest.len()..];
            let candidate = orig_rest.trim().trim_matches('"');
            if !candidate.is_empty() {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

fn extract_url_extension(url: &str) -> Option<String> {
    let without_query = url.split(&['?', '#'][..]).next().unwrap_or(url);
    let last_segment = without_query.rsplit('/').next().unwrap_or("");
    extract_extension_from_name(last_segment)
}

pub fn detect_magic_extension(file_path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(file_path).ok()?;
    let mut buf = [0u8; 16];
    let n = file.read(&mut buf).ok()?;
    let slice = &buf[..n];

    if slice.len() >= 4 && &slice[..4] == b"GMAD" {
        Some("gma".to_string())
    } else if slice.len() >= 2 && &slice[..2] == b"PK" {
        Some("zip".to_string())
    } else if slice.len() >= 6 && slice[..6] == [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C] {
        Some("7z".to_string())
    } else if slice.len() >= 2 && slice[..2] == [0x1F, 0x8B] {
        Some("tar.gz".to_string())
    } else if slice.len() >= 4 && slice[..4] == [0x34, 0x12, 0xAA, 0x55] {
        Some("vpk".to_string())
    } else {
        None
    }
}

pub fn determine_output_filename(
    title: &str,
    published_file_id: &str,
    content_disposition: Option<&str>,
    file_url: &str,
    part_path: &Path,
) -> String {
    let stem = sanitize_filename_stem(title, published_file_id);

    let cd_ext = content_disposition
        .and_then(parse_content_disposition_filename)
        .and_then(|name| extract_extension_from_name(&name));

    let url_ext = extract_url_extension(file_url);
    let magic_ext = detect_magic_extension(part_path);

    let chosen_ext = match (cd_ext, url_ext, magic_ext) {
        (Some(ext), _, _) if ext != "bin" => ext,
        (_, Some(ext), _) if ext != "bin" => ext,
        (_, _, Some(ext)) => ext,
        (Some(ext), _, _) => ext,
        (_, Some(ext), _) => ext,
        _ => "bin".to_string(),
    };

    format!("{stem}.{chosen_ext}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn detect_magic_extension_identifies_formats() {
        let dir = tempdir().unwrap();

        let gma = dir.path().join("a.part");
        std::fs::File::create(&gma)
            .unwrap()
            .write_all(b"GMAD\x03\x00\x00")
            .unwrap();
        assert_eq!(detect_magic_extension(&gma).as_deref(), Some("gma"));

        let zip = dir.path().join("b.part");
        std::fs::File::create(&zip)
            .unwrap()
            .write_all(b"PK\x03\x04test")
            .unwrap();
        assert_eq!(detect_magic_extension(&zip).as_deref(), Some("zip"));

        let vpk = dir.path().join("c.part");
        std::fs::File::create(&vpk)
            .unwrap()
            .write_all(&[0x34, 0x12, 0xAA, 0x55, 0x02, 0x00])
            .unwrap();
        assert_eq!(detect_magic_extension(&vpk).as_deref(), Some("vpk"));
    }

    #[test]
    fn content_disposition_and_sanitization_work() {
        let dir = tempdir().unwrap();
        let part = dir.path().join("x.part");
        std::fs::write(&part, b"hello").unwrap();

        let name = determine_output_filename(
            "My: Cool/Mod?",
            "12345",
            Some("attachment; filename=\"awesome_pack.vpk\""),
            "https://steamuserimages-a.akamaihd.net/ugc/999/file.bin",
            &part,
        );
        assert_eq!(name, "My_ Cool_Mod_.vpk");
    }

    #[test]
    fn parse_content_range_extracts_total() {
        assert_eq!(
            parse_content_range_total(Some("bytes 100-199/500")),
            Some(500)
        );
        assert_eq!(parse_content_range_total(Some("bytes */1024")), Some(1024));
        assert_eq!(parse_content_range_total(Some("bytes 0-10/*")), None);
    }
}
