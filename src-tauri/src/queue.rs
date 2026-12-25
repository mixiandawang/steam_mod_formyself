use crate::db::Database;
use crate::downloader::{self, CancelReason, DownloadControl, HttpDownloadOutcome};
use crate::error::AppError;
use crate::models::{
    now_unix_secs, DownloadJob, DownloadPathKind, DownloadProgressEvent, DownloadStatus,
    EnqueueItemRequest, InstalledMod, ModLibraryUpdatedEvent, QueueUpdatedEvent,
};
use crate::paths::AppPaths;
use crate::steam_api;
use crate::steamcmd::SteamCmdRunner;
use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};
use tokio::sync::{Notify, Semaphore};

const MAX_CONCURRENCY_LIMIT: usize = 8;

pub trait ModInstallHandler: Send + Sync {
    fn install_staged<'a>(
        &'a self,
        job: &'a DownloadJob,
    ) -> Pin<Box<dyn Future<Output = Result<InstalledMod, AppError>> + Send + 'a>>;
}

struct ActiveJobControl {
    control: DownloadControl,
    path_used: DownloadPathKind,
}

#[derive(Clone)]
pub struct QueueManager {
    db: Database,
    paths: AppPaths,
    /// Kept in a lock so the network route can change without restarting the app.
    http_client: Arc<Mutex<reqwest::Client>>,
    /// Same route as `http_client`, but without the global request timeout (file transfers).
    download_client: Arc<Mutex<reqwest::Client>>,
    steamcmd: Arc<SteamCmdRunner>,
    install_handler: Arc<dyn ModInstallHandler>,
    semaphore: Arc<Semaphore>,
    active_controls: Arc<Mutex<HashMap<String, ActiveJobControl>>>,
    active_count: Arc<AtomicUsize>,
    notify: Arc<Notify>,
    app_handle: Arc<Mutex<Option<AppHandle>>>,
    worker_started: Arc<AtomicBool>,
}

impl QueueManager {
    pub fn new(
        db: Database,
        paths: AppPaths,
        http_client: reqwest::Client,
        steamcmd: Arc<SteamCmdRunner>,
        install_handler: Arc<dyn ModInstallHandler>,
    ) -> Self {
        Self {
            db,
            paths,
            http_client: Arc::new(Mutex::new(http_client.clone())),
            download_client: Arc::new(Mutex::new(http_client)),
            steamcmd,
            install_handler,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENCY_LIMIT)),
            active_controls: Arc::new(Mutex::new(HashMap::new())),
            active_count: Arc::new(AtomicUsize::new(0)),
            notify: Arc::new(Notify::new()),
            app_handle: Arc::new(Mutex::new(None)),
            worker_started: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Swaps the HTTP client after the user changes the network route.
    pub fn set_http_client(&self, client: reqwest::Client) {
        if let Ok(mut guard) = self.http_client.lock() {
            *guard = client;
        }
    }

    fn client(&self) -> reqwest::Client {
        self.http_client
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_else(|_| reqwest::Client::new())
    }

    /// Swaps the download client (same route, no global timeout) after a route change.
    pub fn set_download_client(&self, client: reqwest::Client) {
        if let Ok(mut guard) = self.download_client.lock() {
            *guard = client;
        }
    }

    fn download_client(&self) -> reqwest::Client {
        self.download_client
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_else(|_| self.client())
    }

    pub fn set_app_handle(&self, handle: AppHandle) {
        if let Ok(mut guard) = self.app_handle.lock() {
            *guard = Some(handle);
        }
    }

    fn get_app_handle(&self) -> Option<AppHandle> {
        self.app_handle.lock().ok().and_then(|g| g.clone())
    }

    pub fn start(&self, app_handle: AppHandle) {
        self.set_app_handle(app_handle);
        self.start_worker_loop();
    }

    pub fn start_worker_loop(&self) {
        if self
            .worker_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            self.notify.notify_one();
            return;
        }

        let manager = self.clone();
        tauri::async_runtime::spawn(async move {
            manager.dispatcher_loop().await;
        });
    }

    pub fn notify_queue(&self) {
        self.notify.notify_one();
    }

    pub fn is_busy(&self) -> Result<bool, AppError> {
        let active_db = self.db.count_active_jobs()?;
        let active_mem = self.active_count.load(Ordering::SeqCst);
        Ok(active_db > 0 || active_mem > 0)
    }

    pub async fn enqueue_items(
        &self,
        items: Vec<EnqueueItemRequest>,
    ) -> Result<Vec<DownloadJob>, AppError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }

        let mut created = Vec::with_capacity(items.len());
        let now = now_unix_secs();

        for item in items {
            let pfid = item.published_file_id.trim().to_string();
            if pfid.is_empty() {
                continue;
            }
            let job = DownloadJob {
                job_id: uuid::Uuid::new_v4().to_string(),
                published_file_id: pfid,
                app_id: item.app_id,
                title: item.title,
                author: item.author,
                preview_url: item.preview_url,
                file_url: item.file_url.filter(|u| !u.trim().is_empty()),
                file_size: item.file_size,
                bytes_downloaded: 0,
                speed_bps: 0,
                eta_seconds: None,
                status: DownloadStatus::Queued,
                path_used: DownloadPathKind::Pending,
                error_message: None,
                dependency_of: item.dependency_of,
                time_updated: item.time_updated,
                staged_path: None,
                awaiting_game_folder: false,
                created_at: now,
                updated_at: now,
            };

            let inserted = self.db.insert_download_job(&job)?;
            created.push(inserted);
        }

        self.emit_queue_updated();
        self.notify.notify_one();

        Ok(created)
    }

    pub fn get_queue(&self) -> Result<Vec<DownloadJob>, AppError> {
        self.db.list_download_jobs()
    }

    pub fn pause_job(&self, job_id: &str) -> Result<DownloadJob, AppError> {
        let existing = self
            .db
            .get_download_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("Download job '{job_id}' not found")))?;

        let mut killed_steamcmd = false;
        if let Ok(guard) = self.active_controls.lock() {
            if let Some(active) = guard.get(job_id) {
                active.control.pause();
                if active.path_used == DownloadPathKind::Steamcmd {
                    killed_steamcmd = true;
                }
            }
        }
        if killed_steamcmd {
            self.steamcmd.kill_active_process();
        }

        let updated = if existing.status == DownloadStatus::Completed
            || existing.status == DownloadStatus::Cancelled
        {
            existing
        } else {
            self.db.update_download_job_status(
                job_id,
                DownloadStatus::Paused,
                None,
                None,
            )?
        };

        self.emit_queue_updated();
        Ok(updated)
    }

    pub fn resume_job(&self, job_id: &str) -> Result<DownloadJob, AppError> {
        let existing = self
            .db
            .get_download_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("Download job '{job_id}' not found")))?;

        if existing.status == DownloadStatus::Queued || existing.status.is_active() {
            return Ok(existing);
        }
        if existing.status == DownloadStatus::Completed {
            return Err(AppError::InvalidInput(
                "Cannot resume an already completed job".into(),
            ));
        }

        let updated = self
            .db
            .update_download_job_status(job_id, DownloadStatus::Queued, None, None)?;
        self.emit_queue_updated();
        self.notify.notify_one();
        Ok(updated)
    }

    pub fn cancel_job(&self, job_id: &str) -> Result<DownloadJob, AppError> {
        let _existing = self
            .db
            .get_download_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("Download job '{job_id}' not found")))?;

        let mut killed_steamcmd = false;
        if let Ok(guard) = self.active_controls.lock() {
            if let Some(active) = guard.get(job_id) {
                active.control.cancel();
                if active.path_used == DownloadPathKind::Steamcmd {
                    killed_steamcmd = true;
                }
            }
        }
        if killed_steamcmd {
            self.steamcmd.kill_active_process();
        }

        // Remove any lingering .part file if the job was paused when cancelled
        if let Ok(settings) = self.db.get_settings(&self.paths) {
            let part_path = Path::new(&settings.effective_staging_dir)
                .join("http")
                .join(format!("{job_id}.part"));
            let _ = std::fs::remove_file(part_path);
        }

        let updated = self.db.update_download_job_status(
            job_id,
            DownloadStatus::Cancelled,
            None,
            None,
        )?;
        self.emit_queue_updated();
        Ok(updated)
    }

    pub fn retry_job(&self, job_id: &str) -> Result<DownloadJob, AppError> {
        let existing = self
            .db
            .get_download_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("Download job '{job_id}' not found")))?;

        if existing.status.is_active() {
            return Ok(existing);
        }

        let updated = self.db.update_download_job_status(
            job_id,
            DownloadStatus::Queued,
            Some(DownloadPathKind::Pending),
            None,
        )?;
        self.emit_queue_updated();
        self.notify.notify_one();
        Ok(updated)
    }

    pub fn clear_completed_jobs(&self) -> Result<u64, AppError> {
        let deleted = self.db.clear_completed_jobs()?;
        self.emit_queue_updated();
        Ok(deleted)
    }

    pub fn emit_queue_updated(&self) {
        if let Some(handle) = self.get_app_handle() {
            if let Ok(jobs) = self.db.list_download_jobs() {
                let _ = handle.emit("queue-updated", QueueUpdatedEvent { jobs });
            }
        }
    }

    fn emit_mod_library_updated(&self, app_id: u32) {
        if let Some(handle) = self.get_app_handle() {
            let _ = handle.emit("mod-library-updated", ModLibraryUpdatedEvent { app_id });
        }
    }

    async fn dispatcher_loop(self) {
        loop {
            let max_concurrency = self
                .db
                .get_settings(&self.paths)
                .map(|s| (s.concurrency as usize).clamp(1, MAX_CONCURRENCY_LIMIT))
                .unwrap_or(3);

            let current_active = self.active_count.load(Ordering::SeqCst);
            let available_slots = max_concurrency.saturating_sub(current_active);

            if available_slots > 0 {
                let active_in_flight = self
                    .active_controls
                    .lock()
                    .map(|g| g.len())
                    .unwrap_or(0);
                if let Ok(queued) = self
                    .db
                    .list_queued_jobs(available_slots.saturating_add(active_in_flight))
                {
                    let mut spawned_any = false;
                    for job in queued {
                        if self.active_count.load(Ordering::SeqCst) >= max_concurrency {
                            break;
                        }
                        let still_unwinding = self
                            .active_controls
                            .lock()
                            .map(|g| g.contains_key(&job.job_id))
                            .unwrap_or(false);
                        if still_unwinding {
                            continue;
                        }

                        let Ok(permit) = self.semaphore.clone().try_acquire_owned() else {
                            break;
                        };

                        // Claim job synchronously before spawning so we never double-dispatch
                        if self
                            .db
                            .update_download_job_status(
                                &job.job_id,
                                DownloadStatus::Resolving,
                                Some(DownloadPathKind::Pending),
                                None,
                            )
                            .is_err()
                        {
                            drop(permit);
                            continue;
                        }

                        self.active_count.fetch_add(1, Ordering::SeqCst);
                        spawned_any = true;
                        let manager = self.clone();
                        tauri::async_runtime::spawn(async move {
                            let _permit = permit;
                            manager.run_single_job(job).await;
                        });
                    }
                    if spawned_any {
                        self.emit_queue_updated();
                    }
                }
            }

            self.notify.notified().await;
        }
    }

    async fn run_single_job(&self, mut job: DownloadJob) {
        let control = DownloadControl::new();
        {
            if let Ok(mut guard) = self.active_controls.lock() {
                guard.insert(
                    job.job_id.clone(),
                    ActiveJobControl {
                        control: control.clone(),
                        path_used: DownloadPathKind::Pending,
                    },
                );
            }
        }

        let _cleanup = JobSlotGuard {
            job_id: job.job_id.clone(),
            active_controls: self.active_controls.clone(),
            active_count: self.active_count.clone(),
            notify: self.notify.clone(),
        };

        // 1. Resolve fresh metadata when file_url/title/app_id/time_updated are incomplete
        let needs_resolve = job.file_url.as_deref().is_none_or(|u| u.trim().is_empty())
            || job.app_id == 0
            || job.title.trim().is_empty()
            || job.time_updated == 0;

        if needs_resolve {
            let client = self.client();
            if let Ok(details) =
                steam_api::fetch_published_file_details(&client, &[job.published_file_id.clone()])
                    .await
            {
                if let Some(detail) = details.into_iter().next() {
                    let title = if detail.title.trim().is_empty() {
                        job.title.clone()
                    } else {
                        detail.title
                    };
                    let author = if detail.author.trim().is_empty() {
                        job.author.clone()
                    } else {
                        detail.author
                    };
                    let preview_url = if detail.preview_url.trim().is_empty() {
                        job.preview_url.clone()
                    } else {
                        detail.preview_url
                    };
                    let file_url = detail.file_url.or(job.file_url.clone());
                    let file_size = if detail.file_size > 0 {
                        detail.file_size
                    } else {
                        job.file_size
                    };
                    let time_updated = if detail.time_updated > 0 {
                        detail.time_updated
                    } else {
                        job.time_updated
                    };

                    let resolved_app_id = if detail.app_id != 0 {
                        detail.app_id
                    } else {
                        job.app_id
                    };

                    let _ = self.db.update_download_job_metadata(
                        &job.job_id,
                        resolved_app_id,
                        &title,
                        &author,
                        &preview_url,
                        file_url.as_deref(),
                        file_size,
                        time_updated,
                    );

                    job.app_id = resolved_app_id;
                    job.title = title;
                    job.author = author;
                    job.preview_url = preview_url;
                    job.file_url = file_url;
                    job.file_size = file_size;
                    job.time_updated = time_updated;
                }
            }
        }

        if let Some(reason) = control.cancel_reason() {
            self.finalize_interrupt(&job.job_id, DownloadPathKind::Pending, reason);
            return;
        }

        // 2. Load effective settings and choose Path A vs Path B
        let settings = match self.db.get_settings(&self.paths) {
            Ok(s) => s,
            Err(e) => {
                self.mark_failed(&job.job_id, DownloadPathKind::Pending, &e.to_string());
                return;
            }
        };

        let staging_dir = Path::new(&settings.effective_staging_dir);
        let steamcmd_dir = Path::new(&settings.effective_steamcmd_dir);

        if let Err(e) = tokio::fs::create_dir_all(staging_dir).await {
            self.mark_failed(&job.job_id, DownloadPathKind::Pending, &e.to_string());
            return;
        }

        let path_used = if job
            .file_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
        {
            DownloadPathKind::HttpFastPath
        } else {
            DownloadPathKind::Steamcmd
        };

        if let Ok(mut guard) = self.active_controls.lock() {
            if let Some(entry) = guard.get_mut(&job.job_id) {
                entry.path_used = path_used;
            }
        }

        if self
            .db
            .update_download_job_status(&job.job_id, DownloadStatus::Downloading, Some(path_used), None)
            .is_err()
        {
            return;
        }
        self.emit_queue_updated();

        let app_handle = self.get_app_handle();

        // 3. Execute selected download path
        let client = self.client();
        // File transfers use the timeout-free client so large items are not cut off.
        let download_client = self.download_client();
        let (staged_path, bytes_downloaded, total_bytes) = match path_used {
            DownloadPathKind::HttpFastPath => {
                match downloader::download_http_fast_path(
                    &download_client,
                    &self.db,
                    &job,
                    staging_dir,
                    &control,
                    app_handle.as_ref(),
                )
                .await
                {
                    Ok(HttpDownloadOutcome::Completed {
                        staged_path,
                        bytes_downloaded,
                        total_bytes,
                    }) => (staged_path, bytes_downloaded, total_bytes),
                    Ok(HttpDownloadOutcome::Paused {
                        bytes_downloaded,
                        total_bytes,
                    }) => {
                        let _ = self.db.update_download_job_progress(
                            &job.job_id,
                            bytes_downloaded,
                            Some(total_bytes),
                        );
                        self.finalize_interrupt(&job.job_id, path_used, CancelReason::Pause);
                        return;
                    }
                    Ok(HttpDownloadOutcome::Cancelled) => {
                        self.finalize_interrupt(&job.job_id, path_used, CancelReason::Cancel);
                        return;
                    }
                    Err(e) => {
                        self.mark_failed(&job.job_id, path_used, &e.to_string());
                        return;
                    }
                }
            }
            DownloadPathKind::Steamcmd => {
                downloader::emit_progress(
                    app_handle.as_ref(),
                    DownloadProgressEvent {
                        job_id: job.job_id.clone(),
                        bytes_downloaded: 0,
                        total_bytes: job.file_size,
                        speed_bps: 0,
                        eta_seconds: None,
                        status: DownloadStatus::Downloading,
                        path_used: DownloadPathKind::Steamcmd,
                    },
                );

                match self
                    .steamcmd
                    .download_workshop_item(
                        steamcmd_dir,
                        staging_dir,
                        job.app_id,
                        &job.published_file_id,
                        settings.auth_mode,
                        &settings.steam_username,
                        &client,
                        control.token.clone(),
                    )
                    .await
                {
                    Ok(output_dir) => {
                        let size = dir_size_bytes(&output_dir).max(job.file_size);
                        (output_dir, size, size)
                    }
                    Err(e) => {
                        if let Some(reason) = control.cancel_reason() {
                            self.finalize_interrupt(&job.job_id, path_used, reason);
                        } else {
                            self.mark_failed(&job.job_id, path_used, &e.to_string());
                        }
                        return;
                    }
                }
            }
            DownloadPathKind::Pending => return,
        };

        if let Some(reason) = control.cancel_reason() {
            self.finalize_interrupt(&job.job_id, path_used, reason);
            return;
        }

        let staged_path_str = staged_path.to_string_lossy().into_owned();
        if let Err(e) = self
            .db
            .update_download_job_staged_path(&job.job_id, Some(&staged_path_str))
        {
            self.mark_failed(&job.job_id, path_used, &e.to_string());
            return;
        }

        // 4. Auto-install if AppID is already mapped; otherwise stay completed with awaitingGameFolder=true
        let has_mapping = self
            .db
            .get_app_mapping(job.app_id)
            .map(|m| m.is_some())
            .unwrap_or(false);

        if has_mapping {
            if self
                .db
                .update_download_job_status(
                    &job.job_id,
                    DownloadStatus::Installing,
                    Some(path_used),
                    None,
                )
                .is_err()
            {
                return;
            }
            self.emit_queue_updated();

            let refreshed_job = self
                .db
                .get_download_job(&job.job_id)
                .ok()
                .flatten()
                .unwrap_or_else(|| {
                    let mut fallback = job.clone();
                    fallback.staged_path = Some(staged_path_str.clone());
                    fallback.path_used = path_used;
                    fallback
                });

            match self.install_handler.install_staged(&refreshed_job).await {
                Ok(_) => {
                    let _ = self.db.update_download_job_completed(
                        &job.job_id,
                        bytes_downloaded,
                        total_bytes,
                        path_used,
                        Some(&staged_path_str),
                    );
                    self.emit_mod_library_updated(job.app_id);
                    self.emit_queue_updated();
                }
                Err(e) => {
                    self.mark_failed(&job.job_id, path_used, &e.to_string());
                }
            }
        } else {
            let _ = self.db.update_download_job_completed(
                &job.job_id,
                bytes_downloaded,
                total_bytes,
                path_used,
                Some(&staged_path_str),
            );
            self.emit_queue_updated();
        }
    }

    fn finalize_interrupt(
        &self,
        job_id: &str,
        path_used: DownloadPathKind,
        reason: CancelReason,
    ) {
        let target_status = match reason {
            CancelReason::Pause => DownloadStatus::Paused,
            CancelReason::Cancel => DownloadStatus::Cancelled,
        };
        if let Ok(Some(current)) = self.db.get_download_job(job_id) {
            if !current.status.is_active() && current.status != target_status {
                return;
            }
        }
        let _ = self
            .db
            .update_download_job_status(job_id, target_status, Some(path_used), None);
        self.emit_queue_updated();
    }

    fn mark_failed(&self, job_id: &str, path_used: DownloadPathKind, error_msg: &str) {
        if let Ok(Some(current)) = self.db.get_download_job(job_id) {
            if !current.status.is_active() {
                return;
            }
        }
        let _ = self.db.update_download_job_status(
            job_id,
            DownloadStatus::Failed,
            Some(path_used),
            Some(error_msg),
        );
        self.emit_queue_updated();
    }
}

struct JobSlotGuard {
    job_id: String,
    active_controls: Arc<Mutex<HashMap<String, ActiveJobControl>>>,
    active_count: Arc<AtomicUsize>,
    notify: Arc<Notify>,
}

impl Drop for JobSlotGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.active_controls.lock() {
            guard.remove(&self.job_id);
        }
        self.active_count.fetch_sub(1, Ordering::SeqCst);
        self.notify.notify_waiters();
    }
}

fn dir_size_bytes(path: &Path) -> u64 {
    if path.is_file() {
        return std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    walkdir::WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}
