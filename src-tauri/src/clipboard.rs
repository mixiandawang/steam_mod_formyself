use crate::db::Database;
use crate::models::ClipboardWorkshopDetectedEvent;
use crate::steam_api;
use arboard::{Clipboard, Error as ArboardError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio_util::sync::CancellationToken;

const POLL_INTERVAL: Duration = Duration::from_millis(750);

#[derive(Clone)]
pub struct ClipboardWatcher {
    db: Database,
    cancel_token: CancellationToken,
    started: Arc<AtomicBool>,
}

impl ClipboardWatcher {
    pub fn new(db: Database) -> Self {
        Self {
            db,
            cancel_token: CancellationToken::new(),
            started: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn start(&self, app_handle: AppHandle) {
        if self
            .started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }

        let db = self.db.clone();
        let cancel_token = self.cancel_token.clone();

        tauri::async_runtime::spawn(async move {
            run_clipboard_loop(db, app_handle, cancel_token).await;
        });
    }

    pub fn stop(&self) {
        self.cancel_token.cancel();
    }
}

async fn run_clipboard_loop(
    db: Database,
    app_handle: AppHandle,
    cancel_token: CancellationToken,
) {
    let mut was_enabled = false;
    let mut needs_seed = true;
    let mut last_seen: Option<String> = None;

    // Seed immediately on startup if clipboard text is accessible
    if let Ok(Some(initial_text)) = read_clipboard_text().await {
        last_seen = Some(initial_text);
    }

    loop {
        tokio::select! {
            _ = cancel_token.cancelled() => break,
            _ = tokio::time::sleep(POLL_INTERVAL) => {}
        }

        let enabled = db
            .get_stored_settings()
            .map(|s| s.clipboard_watch)
            .unwrap_or(false);

        if !enabled {
            was_enabled = false;
            needs_seed = true;
            continue;
        }

        if !was_enabled {
            was_enabled = true;
            needs_seed = true;
        }

        match read_clipboard_text().await {
            Ok(Some(text)) => {
                if needs_seed {
                    last_seen = Some(text);
                    needs_seed = false;
                    continue;
                }

                if last_seen.as_deref() != Some(text.as_str()) {
                    last_seen = Some(text.clone());
                    if !text.is_empty() {
                        let ids = steam_api::parse_workshop_input(&text);
                        if !ids.is_empty() {
                            let _ = app_handle.emit(
                                "clipboard-workshop-detected",
                                ClipboardWorkshopDetectedEvent {
                                    raw_url: text,
                                    ids,
                                },
                            );
                        }
                    }
                }
            }
            Ok(None) => {
                // Non-text content in clipboard
                last_seen = None;
                needs_seed = false;
            }
            Err(()) => {
                // Transient OpenClipboard lock or system clipboard error: silently ignore
            }
        }
    }
}

async fn read_clipboard_text() -> Result<Option<String>, ()> {
    tokio::task::spawn_blocking(|| {
        let mut clipboard = Clipboard::new().map_err(|_| ())?;
        match clipboard.get_text() {
            Ok(text) => Ok(Some(text.trim().to_string())),
            Err(ArboardError::ContentNotAvailable) => Ok(None),
            Err(_) => Err(()),
        }
    })
    .await
    .map_err(|_| ())?
}
