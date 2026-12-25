pub mod archive;
pub mod clipboard;
pub mod commands;
pub mod db;
pub mod downloader;
pub mod error;
pub mod gma;
pub mod installer;
pub mod logger;
pub mod models;
pub mod net;
pub mod paradox;
pub mod paths;
pub mod presets;
pub mod queue;
pub mod range_dl;
pub mod scanner;
pub mod sources;
pub mod steam_api;
pub mod steam_lib;
pub mod steamcmd;
pub mod translate;
pub mod verify;

use crate::clipboard::ClipboardWatcher;
use crate::db::Database;
use crate::error::AppError;
use crate::models::{DownloadJob, InstalledMod};
use crate::paths::AppPaths;
use crate::queue::{ModInstallHandler, QueueManager};
use crate::steamcmd::SteamCmdRunner;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use tauri::{Manager, RunEvent};

pub struct AppState {
    pub paths: AppPaths,
    pub db: Database,
    pub http_client: reqwest::Client,
    /// Ignores every proxy so Steam++'s hosts-based reverse proxy is reachable.
    pub direct_client: reqwest::Client,
    /// Cached clients for user-supplied proxy URLs.
    pub proxy_clients: std::sync::Mutex<std::collections::HashMap<String, reqwest::Client>>,
    /// Client matching the saved routing mode; every outbound request should use this.
    pub active_client: std::sync::RwLock<reqwest::Client>,
    /// Same route as `active_client` but without the global request timeout, so long
    /// file downloads are not cut off after 45s. Only download paths use this.
    pub download_client: std::sync::RwLock<reqwest::Client>,
    /// Cancellation flags for user-initiated "download any link" tasks.
    pub generic_downloads:
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    pub steamcmd: Arc<SteamCmdRunner>,
    pub queue: QueueManager,
    pub clipboard: ClipboardWatcher,
    pub app_version: String,
}

impl AppState {
    /// Picks the HTTP client that matches the configured routing mode.
    /// Unknown modes and unusable proxy URLs fall back to the default client.
    pub fn client_for_network(&self, mode: &str, proxy_url: &str) -> reqwest::Client {
        let mode = mode.trim().to_ascii_lowercase();
        let proxy_url = proxy_url.trim();
        match mode.as_str() {
            net::MODE_DIRECT => self.direct_client.clone(),
            net::MODE_MANUAL if !proxy_url.is_empty() => {
                if let Ok(cache) = self.proxy_clients.lock() {
                    if let Some(client) = cache.get(proxy_url) {
                        return client.clone();
                    }
                }
                match net::build_client(&self.app_version, Some(proxy_url)) {
                    Ok(client) => {
                        if let Ok(mut cache) = self.proxy_clients.lock() {
                            cache.insert(proxy_url.to_string(), client.clone());
                        }
                        client
                    }
                    Err(err) => {
                        crate::logger::warn(
                            "net",
                            &format!("cannot build proxy client for '{proxy_url}': {err}"),
                        );
                        self.http_client.clone()
                    }
                }
            }
            _ => self.http_client.clone(),
        }
    }

    /// The fallback route used when the configured one cannot reach Steam.
    pub fn fallback_network_mode(&self, mode: &str) -> (&'static str, String) {
        if mode.trim().eq_ignore_ascii_case(net::MODE_DIRECT) {
            (net::MODE_AUTO, String::new())
        } else {
            (net::MODE_DIRECT, String::new())
        }
    }

    /// Rebuilds the shared client from the persisted routing settings.
    pub fn refresh_active_client(&self) {
        match self.db.get_stored_settings() {
            Ok(settings) => {
                let client = self.client_for_network(&settings.network_mode, &settings.proxy_url);
                if let Ok(mut guard) = self.active_client.write() {
                    *guard = client.clone();
                }
                self.queue.set_http_client(client);

                // Downloads follow the same route, but skip the 45s request timeout.
                match net::build_download_client(
                    &self.app_version,
                    download_proxy_arg(&settings.network_mode, &settings.proxy_url),
                ) {
                    Ok(download_client) => {
                        if let Ok(mut guard) = self.download_client.write() {
                            *guard = download_client.clone();
                        }
                        self.queue.set_download_client(download_client);
                    }
                    Err(err) => {
                        crate::logger::warn(
                            "net",
                            &format!("cannot build download client: {err}"),
                        );
                    }
                }
            }
            Err(err) => {
                crate::logger::warn("net", &format!("cannot refresh network route: {err}"));
            }
        }
    }

    /// Shared client for every outbound request (browse, sources, translate).
    pub fn http(&self) -> reqwest::Client {
        self.active_client
            .read()
            .map(|client| client.clone())
            .unwrap_or_else(|_| self.http_client.clone())
    }

    /// Client for file transfers: same route as `http()`, no global request timeout.
    pub fn download_http(&self) -> reqwest::Client {
        self.download_client
            .read()
            .map(|client| client.clone())
            .unwrap_or_else(|_| self.http())
    }
}

/// Translates the routing settings into the `proxy_url` argument `net::build_download_client` expects.
fn download_proxy_arg<'a>(mode: &str, proxy_url: &'a str) -> Option<&'a str> {
    let proxy_url = proxy_url.trim();
    match mode.trim().to_ascii_lowercase().as_str() {
        net::MODE_DIRECT => Some(""),
        net::MODE_MANUAL if !proxy_url.is_empty() => Some(proxy_url),
        _ => None,
    }
}

struct DefaultModInstallHandler {
    db: Database,
}

impl ModInstallHandler for DefaultModInstallHandler {
    fn install_staged<'a>(
        &'a self,
        job: &'a DownloadJob,
    ) -> Pin<Box<dyn Future<Output = Result<InstalledMod, AppError>> + Send + 'a>> {
        Box::pin(async move {
            let staged_str = job
                .staged_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::NotFound(format!("Download job '{}' has no staged path", job.job_id))
                })?;

            let staged_path = PathBuf::from(staged_str);
            let db = self.db.clone();
            let app_id = job.app_id;
            let published_file_id = job.published_file_id.clone();
            let title = job.title.clone();
            let author = job.author.clone();
            let preview_url = job.preview_url.clone();
            let time_updated = job.time_updated;

            tokio::task::spawn_blocking(move || {
                installer::install_staged_mod(
                    &db,
                    &staged_path,
                    app_id,
                    &published_file_id,
                    &title,
                    &author,
                    &preview_url,
                    time_updated,
                    Vec::new(),
                )
            })
            .await?
        })
    }
}

pub fn run() {
    if let Err(err) = try_run() {
        eprintln!("Fatal SWorkshop Downloader startup error: {err}");
    }
}

fn try_run() -> Result<(), Box<dyn std::error::Error>> {
    let paths = paths::resolve_runtime_paths()?;
    paths::ensure_app_dirs(&paths)?;
    logger::init(&paths.data_dir);
    logger::info(
        "app",
        &format!(
            "starting v{} | mode={} | data={}",
            env!("CARGO_PKG_VERSION"),
            paths.data_location,
            paths.data_dir.display()
        ),
    );

    let db = Database::open(&paths.db_path)?;

    // Ensure configured custom staging/steamcmd directories exist; fall back gracefully if unavailable
    if let Ok(settings) = db.get_settings(&paths) {
        if !settings.staging_dir.trim().is_empty() {
            if let Err(err) = std::fs::create_dir_all(&settings.effective_staging_dir) {
                eprintln!(
                    "Warning: unable to initialize custom staging directory '{}': {err}",
                    settings.effective_staging_dir
                );
            }
        }
        if !settings.steamcmd_dir.trim().is_empty() {
            if let Err(err) = std::fs::create_dir_all(&settings.effective_steamcmd_dir) {
                eprintln!(
                    "Warning: unable to initialize custom SteamCMD directory '{}': {err}",
                    settings.effective_steamcmd_dir
                );
            }
        }
    }

    presets::ensure_presets_initialized(&db, &paths)?;

    // Keep the translation cache bounded (translations older than 90 days are dropped).
    match db.prune_translations(90) {
        Ok(0) => {}
        Ok(removed) => logger::info("translate", &format!("pruned {removed} stale translation(s)")),
        Err(err) => logger::warn("translate", &format!("translation cache prune failed: {err}")),
    }

    let app_version = env!("CARGO_PKG_VERSION").to_string();
    // Auto mode: honour environment variables *and* the Windows system proxy.
    let http_client = net::build_client(&app_version, None)?;
    // Used when the user picks "direct": no proxy at all, so Steam++'s hosts
    // override (127.0.0.1:443 reverse proxy) is actually reachable.
    let direct_client = net::build_client(&app_version, Some(""))?;
    // Only for file transfers: no global timeout, so big downloads cannot be cut off.
    let download_client = net::build_download_client(&app_version, None)?;

    let steamcmd = Arc::new(SteamCmdRunner::new());
    let install_handler: Arc<dyn ModInstallHandler> =
        Arc::new(DefaultModInstallHandler { db: db.clone() });
    let queue = QueueManager::new(
        db.clone(),
        paths.clone(),
        http_client.clone(),
        steamcmd.clone(),
        install_handler,
    );
    let clipboard = ClipboardWatcher::new(db.clone());

    let state = AppState {
        paths,
        db,
        http_client,
        direct_client,
        proxy_clients: std::sync::Mutex::new(std::collections::HashMap::new()),
        active_client: std::sync::RwLock::new(reqwest::Client::new()),
        download_client: std::sync::RwLock::new(download_client),
        generic_downloads: std::sync::Mutex::new(std::collections::HashMap::new()),
        steamcmd,
        queue,
        clipboard,
        app_version,
    };
    // Honour the saved routing mode from the very first request.
    state.refresh_active_client();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::update_settings,
            commands::get_app_info,
            commands::set_data_location,
            commands::import_theme_background,
            commands::parse_and_resolve_inputs,
            commands::resolve_collection,
            commands::workshop_item_details,
            commands::browse_workshop,
            commands::network_diagnostics,
            commands::network_autofix,
            commands::generic_download,
            commands::generic_download_cancel,
            commands::discover_steam_games,
            commands::loader_templates,
            commands::search_games,
            commands::translate_text,
            commands::get_app_logs,
            commands::clear_app_logs,
            commands::log_frontend_event,
            commands::get_app_log_path,
            commands::list_favorites,
            commands::add_favorite,
            commands::remove_favorite,
            commands::update_favorite_note,
            commands::thunderstore_communities,
            commands::thunderstore_search,
            commands::thunderstore_install,
            commands::github_search,
            commands::nexus_games,
            commands::nexus_feed,
            commands::moddb_search,
            commands::enqueue_workshop_items,
            commands::get_queue,
            commands::pause_job,
            commands::resume_job,
            commands::cancel_job,
            commands::retry_job,
            commands::clear_completed_jobs,
            commands::install_staged_job,
            commands::submit_steam_auth_response,
            commands::ensure_steamcmd_installed,
            commands::get_steamcmd_status,
            commands::list_installed_mods,
            commands::scan_installed_mods,
            commands::toggle_mod_enabled,
            commands::uninstall_mod,
            commands::check_mod_updates,
            commands::export_modlist_json,
            commands::import_modlist_json,
            commands::list_game_profiles,
            commands::upsert_game_profile,
            commands::delete_game_profile,
            commands::export_presets_json,
            commands::import_presets_json,
            commands::list_app_mappings,
            commands::save_app_mapping,
            commands::delete_app_mapping,
            commands::scan_cracked_games,
            commands::list_game_icon_files,
        ])
        .setup(|app| {
            let app_handle = app.handle().clone();
            let app_state = app.state::<AppState>();
            app_state.steamcmd.set_app_handle(app_handle.clone());
            app_state.queue.start(app_handle.clone());
            app_state.clipboard.start(app_handle);
            Ok(())
        })
        .build(tauri::generate_context!())?;

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            let app_state = app_handle.state::<AppState>();
            app_state.steamcmd.kill_active_process();
            app_state.clipboard.stop();
        }
    });

    Ok(())
}
