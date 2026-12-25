use crate::error::AppError;
use crate::models::{
    AppInfo, AppMapping, AppSettings, DownloadJob, DownloadStatus, EnqueueItemRequest,
    GameProfile, GameSearchHit, ImportModlistResult, ImportPresetsResult, InstalledMod,
    ModLibraryUpdatedEvent, ModUpdateCheckResult, ResolvedWorkshopBatch, ScanCandidate,
    ScanInstalledModsResult, SteamCmdStatus, UpdateSettingsPayload, WorkshopBrowseQuery,
    WorkshopBrowseResult, WorkshopItemDetails,
};
use crate::models::{FavoriteEntry, NewFavoritePayload, SourceItem};
use crate::{installer, logger, paths, presets, scanner, steam_api, AppState};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, State};

// --- Settings & Paths ---

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, AppError> {
    state.db.get_settings(&state.paths)
}

#[tauri::command]
pub fn update_settings(
    state: State<'_, AppState>,
    payload: UpdateSettingsPayload,
) -> Result<AppSettings, AppError> {
    if !(1..=8).contains(&payload.concurrency) {
        return Err(AppError::InvalidInput(
            "Concurrency must be between 1 and 8".into(),
        ));
    }

    let current = state.db.get_stored_settings()?;
    let new_staging = payload.staging_dir.trim();
    let new_steamcmd = payload.steamcmd_dir.trim();

    let staging_changed = new_staging != current.staging_dir.trim();
    let steamcmd_changed = new_steamcmd != current.steamcmd_dir.trim();

    if (staging_changed || steamcmd_changed) && state.queue.is_busy()? {
        return Err(AppError::Busy(
            "Cannot change staging or SteamCMD directories while downloads or installs are active"
                .into(),
        ));
    }

    if !new_staging.is_empty() {
        paths::validate_writable_dir(Path::new(new_staging))?;
    }
    if !new_steamcmd.is_empty() {
        paths::validate_writable_dir(Path::new(new_steamcmd))?;
    }

    let updated = state.db.update_settings(&payload, &state.paths)?;
    // Routing changes take effect immediately for browsing, sources, translation and downloads.
    state.refresh_active_client();
    state.queue.notify_queue();
    Ok(updated)
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> Result<AppInfo, AppError> {
    Ok(AppInfo::from_paths(&state.app_version, &state.paths))
}

/// Switch where the app stores its data. Takes effect after a restart.
#[tauri::command]
pub fn set_data_location(
    state: State<'_, AppState>,
    mode: String,
    custom_path: Option<String>,
) -> Result<String, AppError> {
    if state.queue.is_busy()? {
        return Err(AppError::Busy(
            "Cannot change the data location while downloads or installs are active".into(),
        ));
    }

    let roaming = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);

    let target = paths::save_data_location(
        &state.paths.exe_dir,
        mode.trim(),
        custom_path.as_deref(),
        roaming.as_deref(),
    )?;

    // Carry the existing library/settings over so switching does not look like a fresh install.
    if target != state.paths.data_dir {
        let dest_db = target.join("sworkshop.db");
        if !dest_db.exists() {
            state.db.export_to(&dest_db)?;

            let src_presets = state.paths.presets_path.clone();
            if src_presets.is_file() {
                let _ = std::fs::copy(&src_presets, target.join("presets.json"));
            }

            let src_theme = state.paths.data_dir.join("theme");
            if src_theme.is_dir() {
                let dest_theme = target.join("theme");
                let _ = std::fs::create_dir_all(&dest_theme);
                if let Ok(entries) = std::fs::read_dir(&src_theme) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_file() {
                            let _ = std::fs::copy(&path, dest_theme.join(entry.file_name()));
                        }
                    }
                }
            }
        }
    }

    Ok(target.to_string_lossy().into_owned())
}

/// Copies a user-picked wallpaper into the app data directory and returns the stored path.
#[tauri::command]
pub fn import_theme_background(
    state: State<'_, AppState>,
    source_path: String,
) -> Result<String, AppError> {
    let raw = source_path.trim();
    if raw.is_empty() {
        return Err(AppError::InvalidInput("Image path cannot be empty".into()));
    }

    let source = PathBuf::from(raw);
    if !source.is_file() {
        return Err(AppError::InvalidInput(format!(
            "Image file not found: {}",
            source.display()
        )));
    }

    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp") {
        return Err(AppError::InvalidInput(
            "Unsupported image format (use png, jpg, webp, gif or bmp)".into(),
        ));
    }

    let theme_dir = state.paths.data_dir.join("theme");
    std::fs::create_dir_all(&theme_dir)?;
    let dest = theme_dir.join(format!("background.{ext}"));
    std::fs::copy(&source, &dest)?;

    Ok(dest.to_string_lossy().into_owned())
}

// --- Workshop API & Resolution ---

#[tauri::command]
pub async fn search_games(
    state: State<'_, AppState>,
    term: String,
) -> Result<Vec<GameSearchHit>, AppError> {
    logger::info("search", &format!("game search: {term}"));
    match steam_api::search_store_games(&state.http(), &term).await {
        Ok(hits) => {
            logger::info("search", &format!("game search '{term}' -> {} hit(s)", hits.len()));
            Ok(hits)
        }
        Err(err) => {
            logger::error("search", &format!("game search '{term}' failed: {err}"));
            Err(err)
        }
    }
}

#[tauri::command]
pub async fn translate_text(
    state: State<'_, AppState>,
    text: String,
    target: Option<String>,
) -> Result<String, AppError> {
    use crate::translate::{cache_key, Engine};

    let target = target.unwrap_or_else(|| "zh-CN".to_string());
    if text.trim().is_empty() {
        return Ok(String::new());
    }

    let settings = state.db.get_stored_settings()?;
    let engine = Engine::from_setting(&settings.translate_engine);
    let key = cache_key(&target, &text);

    if let Some(cached) = state.db.get_translation(&key)? {
        logger::info(
            "translate",
            &format!("cache hit ({target}, {} chars)", text.chars().count()),
        );
        return Ok(cached);
    }

    match crate::translate::translate_text(&state.http(), &text, &target, engine).await {
        Ok(result) => {
            if !result.trim().is_empty() {
                let _ = state
                    .db
                    .put_translation(&key, &target, text.chars().count(), &result);
            }
            logger::info(
                "translate",
                &format!("translated {target} ({} chars, engine={:?})", text.chars().count(), engine),
            );
            Ok(result)
        }
        Err(err) => {
            logger::error("translate", &format!("translation to {target} failed: {err}"));
            Err(err)
        }
    }
}

#[tauri::command]
pub fn get_app_logs(limit: Option<usize>) -> Vec<logger::LogEntry> {
    logger::recent(limit.unwrap_or(300))
}

#[tauri::command]
pub fn clear_app_logs() {
    logger::clear();
    logger::info("app", "log buffer cleared");
}

#[tauri::command]
pub fn log_frontend_event(level: String, message: String) {
    logger::log(&level, "frontend", &message);
}

#[tauri::command]
pub fn get_app_log_path() -> String {
    logger::log_path()
}

// --- Favorites (cross-source bookmarks) ---

#[tauri::command]
pub fn list_favorites(state: State<'_, AppState>) -> Result<Vec<FavoriteEntry>, AppError> {
    state.db.list_favorites()
}

#[tauri::command]
pub fn add_favorite(
    state: State<'_, AppState>,
    payload: NewFavoritePayload,
) -> Result<FavoriteEntry, AppError> {
    let saved = state.db.upsert_favorite(&payload)?;
    logger::info(
        "favorites",
        &format!("saved {} ({})", saved.title, saved.id),
    );
    Ok(saved)
}

#[tauri::command]
pub fn remove_favorite(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.db.delete_favorite(&id)?;
    logger::info("favorites", &format!("removed {id}"));
    Ok(())
}

#[tauri::command]
pub fn update_favorite_note(
    state: State<'_, AppState>,
    id: String,
    note: String,
) -> Result<FavoriteEntry, AppError> {
    state.db.update_favorite_note(&id, &note)
}

// --- Third-party sources (Thunderstore / GitHub / Nexus) ---

#[tauri::command]
pub async fn thunderstore_communities(
    state: State<'_, AppState>,
) -> Result<Vec<crate::models::ThunderstoreCommunity>, AppError> {
    crate::sources::thunderstore_communities(&state.http()).await
}

#[tauri::command]
pub async fn thunderstore_search(
    state: State<'_, AppState>,
    community: String,
    query: Option<String>,
    limit: Option<usize>,
    refresh: Option<bool>,
) -> Result<Vec<SourceItem>, AppError> {
    let cache_dir = state.paths.data_dir.join("cache").join("thunderstore");
    let query = query.unwrap_or_default();
    match crate::sources::thunderstore_search(
        &state.http(),
        &community,
        &query,
        limit.unwrap_or(30),
        &cache_dir,
        refresh.unwrap_or(false),
    )
    .await
    {
        Ok(items) => Ok(items),
        Err(err) => {
            logger::error(
                "sources",
                &format!("thunderstore search '{query}' in {community} failed: {err}"),
            );
            Err(err)
        }
    }
}

/// Accepts only Thunderstore's own HTTPS download hosts.
///
/// The URL is parsed instead of prefix-matched: a bare `starts_with` check would also
/// accept look-alikes such as `https://gcdn.thunderstore.io.evil.com/payload.zip`.
fn is_allowed_thunderstore_download(raw: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(raw) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    let host_allowed = host == "thunderstore.io"
        || host == "cdn.thunderstore.io"
        || host == "gcdn.thunderstore.io"
        || host.ends_with(".gcdn.thunderstore.io");
    if !host_allowed {
        return false;
    }
    // The main site only serves packages below /package/download/.
    if host == "thunderstore.io" && !parsed.path().starts_with("/package/download/") {
        return false;
    }
    true
}

#[tauri::command]
pub async fn thunderstore_install(
    state: State<'_, AppState>,
    package_name: String,
    download_url: String,
    target_dir: String,
) -> Result<crate::models::ThunderstoreInstallResult, AppError> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;

    let url = download_url.trim();
    if !is_allowed_thunderstore_download(url) {
        return Err(AppError::InvalidInput(
            "Refusing to download from an unexpected host".into(),
        ));
    }

    let target = target_dir.trim();
    if target.is_empty() {
        return Err(AppError::InvalidInput("Target directory is empty".into()));
    }
    let target_path = PathBuf::from(target);
    paths::validate_writable_dir(&target_path)?;

    let settings = state.db.get_stored_settings()?;
    let staging = state.paths.effective_staging_dir(&settings.staging_dir);
    let safe_name: String = package_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    let archive_path = staging
        .join("thunderstore")
        .join(format!("{}.zip", if safe_name.is_empty() { "package" } else { &safe_name }));
    if let Some(parent) = archive_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    logger::info(
        "sources",
        &format!("thunderstore install {} -> {}", package_name, target),
    );

    let client = state.download_http();
    let resp = client
        .get(url)
        .header(reqwest::header::USER_AGENT, "SWorkshopDownloader")
        .send()
        .await?
        .error_for_status()?;

    let mut stream = resp.bytes_stream();
    let mut file = tokio::fs::File::create(&archive_path).await?;
    let mut bytes: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        bytes += chunk.len() as u64;
        if bytes > 512 * 1024 * 1024 {
            drop(file);
            let _ = tokio::fs::remove_file(&archive_path).await;
            return Err(AppError::InvalidInput("Package is larger than 512 MB".into()));
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;

    let verified = crate::verify::ensure_staged_ok(&archive_path, Some(bytes))?;
    logger::info(
        "sources",
        &format!(
            "thunderstore package verified: {} bytes, {}, sha256={}",
            verified.bytes,
            verified.kind.as_str(),
            verified.sha256
        ),
    );

    let files = crate::archive::extract_zip(&archive_path, &target_path)?;
    logger::info(
        "sources",
        &format!("thunderstore installed {} file(s), {} bytes", files, bytes),
    );

    Ok(crate::models::ThunderstoreInstallResult {
        target_dir: target.to_string(),
        archive_path: archive_path.to_string_lossy().into_owned(),
        files,
        bytes,
    })
}

#[tauri::command]
pub async fn github_search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SourceItem>, AppError> {
    match crate::sources::github_search(&state.http(), &query, limit.unwrap_or(24)).await {
        Ok(items) => Ok(items),
        Err(err) => {
            logger::error("sources", &format!("github search '{query}' failed: {err}"));
            Err(err)
        }
    }
}

#[tauri::command]
pub async fn nexus_games(
    state: State<'_, AppState>,
) -> Result<Vec<crate::models::NexusGame>, AppError> {
    let settings = state.db.get_settings(&state.paths)?;
    crate::sources::nexus_games(&state.http(), &settings.nexus_api_key).await
}

#[tauri::command]
pub async fn nexus_feed(
    state: State<'_, AppState>,
    game: String,
    mode: Option<String>,
) -> Result<Vec<SourceItem>, AppError> {
    let settings = state.db.get_settings(&state.paths)?;
    let mode = mode.unwrap_or_else(|| "latest".to_string());
    match crate::sources::nexus_feed(&state.http(), &settings.nexus_api_key, &game, &mode).await
    {
        Ok(items) => Ok(items),
        Err(err) => {
            logger::error("sources", &format!("nexus feed {game}/{mode} failed: {err}"));
            Err(err)
        }
    }
}

#[tauri::command]
pub async fn moddb_search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SourceItem>, AppError> {
    match crate::sources::moddb_search(&state.http(), &query, limit.unwrap_or(24)).await {
        Ok(items) => Ok(items),
        Err(err) => {
            logger::error("sources", &format!("moddb search '{query}' failed: {err}"));
            Err(err)
        }
    }
}

/// Automatic network self-check loop.
///
/// `streak` counts consecutive healthy checks; a failure resets it and flips the route
/// (auto ⇄ direct). When `streak` reaches `target_streak` the loop stops and — if the
/// working route differs from the saved one — persists it.
#[tauri::command]
pub async fn network_autofix(
    app: AppHandle,
    state: State<'_, AppState>,
    target_streak: Option<u32>,
    max_attempts: Option<u32>,
) -> Result<crate::models::NetworkAutofixReport, AppError> {
    use crate::models::NetworkAutofixEvent;

    let target = target_streak.unwrap_or(3).clamp(1, 10);
    let max_attempts = max_attempts.unwrap_or(12).clamp(1, 60);
    let settings = state.db.get_stored_settings()?;
    let saved_route = if settings.network_mode.trim().is_empty() {
        "auto".to_string()
    } else {
        settings.network_mode.trim().to_ascii_lowercase()
    };
    let mut route = saved_route.clone();
    let mut streak: u32 = 0;
    let mut attempt: u32 = 0;
    let mut last_detail = String::new();
    let mut last_level = String::new();

    logger::info(
        "net",
        &format!("autofix start: target_streak={target} max_attempts={max_attempts} route={route}"),
    );

    while attempt < max_attempts {
        attempt += 1;
        let client = state.client_for_network(&route, &settings.proxy_url);
        let (health, detail) = crate::net::network_check(&client).await;
        last_detail = detail.clone();
        last_level = health.as_str().to_string();

        if health.is_healthy() {
            streak += 1;
        } else {
            streak = 0;
            // Flip the route so the next attempt uses the other path.
            route = if route == crate::net::MODE_AUTO {
                crate::net::MODE_DIRECT.to_string()
            } else {
                crate::net::MODE_AUTO.to_string()
            };
        }

        let event = NetworkAutofixEvent {
            attempt,
            target_streak: target,
            streak,
            route: route.clone(),
            ok: health.is_healthy(),
            level: health.as_str().to_string(),
            message: detail,
        };
        logger::info(
            "net",
            &format!(
                "autofix #{attempt}: level={} streak={streak}/{target} route={route}",
                health.as_str()
            ),
        );
        let _ = app.emit("network-autofix", event);

        if streak >= target {
            let switched = route != saved_route;
            if switched {
                let mut payload = settings.clone();
                payload.network_mode = route.clone();
                if let Err(err) = state.db.update_settings(&payload, &state.paths) {
                    logger::warn("net", &format!("cannot persist route {route}: {err}"));
                } else {
                    state.refresh_active_client();
                    logger::info("net", &format!("autofix saved working route={route}"));
                }
            }
            return Ok(crate::models::NetworkAutofixReport {
                success: true,
                attempts: attempt,
                streak,
                route,
                switched,
                level: last_level,
                detail: last_detail,
            });
        }

        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    }

    logger::warn(
        "net",
        &format!("autofix gave up after {max_attempts} attempt(s): {last_detail}"),
    );
    Ok(crate::models::NetworkAutofixReport {
        success: false,
        attempts: attempt,
        streak,
        route,
        switched: false,
        level: last_level,
        detail: last_detail,
    })
}

#[tauri::command]
pub fn discover_steam_games() -> Result<crate::steam_lib::SteamDiscovery, AppError> {
    crate::steam_lib::discover()
}

#[tauri::command]
pub fn loader_templates() -> Result<Vec<crate::models::LoaderTemplate>, AppError> {
    Ok(crate::presets::loader_templates())
}

/// Downloads any http(s) link into a user-chosen folder, using parallel Range
/// requests when the server supports them.
#[tauri::command]
pub async fn generic_download(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
    url: String,
    target_dir: String,
    filename: Option<String>,
    connections: Option<u32>,
) -> Result<crate::models::GenericDownloadResult, AppError> {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    let url = url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(AppError::InvalidInput(
            "只支持 http/https 链接。".into(),
        ));
    }
    let dir = target_dir.trim();
    if dir.is_empty() {
        return Err(AppError::InvalidInput("请先选择保存目录。".into()));
    }
    let connections = connections.unwrap_or(6).clamp(1, 8);
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut map) = state.generic_downloads.lock() {
        map.insert(task_id.clone(), cancel.clone());
    }

    crate::logger::info(
        "download",
        &format!("generic download request: {url} -> {dir} (conns={connections})"),
    );

    let result = crate::range_dl::download(
        state.download_http(),
        Some(app),
        &task_id,
        &url,
        std::path::Path::new(dir),
        filename.as_deref(),
        connections,
        cancel.clone(),
    )
    .await;

    if let Ok(mut map) = state.generic_downloads.lock() {
        map.remove(&task_id);
    }
    result
}

#[tauri::command]
pub fn generic_download_cancel(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<bool, AppError> {
    use std::sync::atomic::Ordering;

    if let Ok(map) = state.generic_downloads.lock() {
        if let Some(flag) = map.get(&task_id) {
            flag.store(true, Ordering::SeqCst);
            return Ok(true);
        }
    }
    Ok(false)
}

#[tauri::command]
pub async fn parse_and_resolve_inputs(
    state: State<'_, AppState>,
    raw_input: String,
) -> Result<ResolvedWorkshopBatch, AppError> {
    steam_api::resolve_workshop_inputs(&state.http(), &state.db, &raw_input).await
}

#[tauri::command]
pub async fn resolve_collection(
    state: State<'_, AppState>,
    collection_id: String,
) -> Result<ResolvedWorkshopBatch, AppError> {
    steam_api::resolve_collection(&state.http(), &state.db, &collection_id).await
}

/// Full details for one item. Browse results only carry the one-line blurb from
/// QueryFiles, while this endpoint exposes the long `description` shown on the
/// Workshop page — that is what the detail panel is supposed to display.
#[tauri::command]
pub async fn workshop_item_details(
    state: State<'_, AppState>,
    published_file_id: String,
) -> Result<WorkshopItemDetails, AppError> {
    let mut items =
        steam_api::fetch_published_file_details(&state.http(), &[published_file_id]).await?;
    items
        .pop()
        .ok_or_else(|| AppError::NotFound("Workshop item details unavailable".into()))
}

#[tauri::command]
pub async fn browse_workshop(
    state: State<'_, AppState>,
    query: WorkshopBrowseQuery,
) -> Result<WorkshopBrowseResult, AppError> {
    let settings = state.db.get_stored_settings()?;
    logger::info(
        "browse",
        &format!(
            "appid={} page={} keyword='{}' apiKey={} route={}",
            query.app_id,
            query.page,
            query.search_text,
            if settings.steam_web_api_key.trim().is_empty() { "no" } else { "yes" },
            settings.network_mode
        ),
    );

    let primary = state.client_for_network(&settings.network_mode, &settings.proxy_url);
    let (fallback_mode, fallback_proxy) = state.fallback_network_mode(&settings.network_mode);

    match steam_api::browse_workshop(
        &primary,
        &settings.steam_web_api_key,
        &query,
        2,
    )
    .await
    {
        Ok(result) => {
            logger::info(
                "browse",
                &format!(
                    "appid={} -> {} item(s) (apiKey={}, route={})",
                    query.app_id,
                    result.items.len(),
                    result.used_api_key,
                    settings.network_mode
                ),
            );
            Ok(result)
        }
        Err(primary_error) => {
            logger::warn(
                "browse",
                &format!(
                    "appid={} failed on route={}: {primary_error}; retrying via {fallback_mode}",
                    query.app_id, settings.network_mode
                ),
            );
            // With no proxy configured at all, "auto" and "direct" end up as the same
            // route, so a second pass would just double the wait for the same failure.
            let no_proxy_anywhere = settings.proxy_url.trim().is_empty()
                && crate::net::system_proxy_summary().is_empty();
            if no_proxy_anywhere {
                logger::warn(
                    "browse",
                    &format!(
                        "appid={} skipped fallback route: auto/direct are equivalent here",
                        query.app_id
                    ),
                );
                return Err(primary_error);
            }
            let fallback = state.client_for_network(fallback_mode, &fallback_proxy);
            match steam_api::browse_workshop(
                &fallback,
                &settings.steam_web_api_key,
                &query,
                2,
            )
            .await
            {
                Ok(result) => {
                    logger::info(
                        "browse",
                        &format!(
                            "appid={} -> {} item(s) via fallback route={fallback_mode}",
                            query.app_id,
                            result.items.len()
                        ),
                    );
                    Ok(result)
                }
                Err(err) => {
                    logger::error(
                        "browse",
                        &format!("appid={} failed on every route: {err}", query.app_id),
                    );
                    // Network-level failures (proxy/VPN hiccups, connection resets) read as a
                    // cryptic "HTTP request error", so surface an actionable hint instead.
                    if matches!(err, AppError::Http(_)) {
                        return Err(AppError::Internal(
                            "无法连接 Steam 工坊（已自动重试并切换线路）。请在设置 → 网络里试试「直连」或「手动代理」，或填入 Steam Web API Key。 / Cannot reach steamcommunity.com on any route. Try another routing mode under Settings → Network, or add a Steam Web API Key."
                                .into(),
                        ));
                    }
                    Err(primary_error)
                }
            }
        }
    }
}

#[tauri::command]
pub async fn network_diagnostics(
    state: State<'_, AppState>,
) -> Result<crate::models::NetworkDiagnostics, AppError> {
    let settings = state.db.get_stored_settings()?;
    let client = state.client_for_network(&settings.network_mode, &settings.proxy_url);
    crate::net::run_diagnostics(&client, &settings.network_mode, &settings.proxy_url).await
}

// --- Queue, Downloads & Staged Install ---

#[tauri::command]
pub async fn enqueue_workshop_items(
    state: State<'_, AppState>,
    items: Vec<EnqueueItemRequest>,
) -> Result<Vec<DownloadJob>, AppError> {
    state.queue.enqueue_items(items).await
}

#[tauri::command]
pub fn get_queue(state: State<'_, AppState>) -> Result<Vec<DownloadJob>, AppError> {
    state.queue.get_queue()
}

#[tauri::command]
pub fn pause_job(state: State<'_, AppState>, job_id: String) -> Result<DownloadJob, AppError> {
    state.queue.pause_job(&job_id)
}

#[tauri::command]
pub fn resume_job(state: State<'_, AppState>, job_id: String) -> Result<DownloadJob, AppError> {
    state.queue.resume_job(&job_id)
}

#[tauri::command]
pub fn cancel_job(state: State<'_, AppState>, job_id: String) -> Result<DownloadJob, AppError> {
    state.queue.cancel_job(&job_id)
}

#[tauri::command]
pub fn retry_job(state: State<'_, AppState>, job_id: String) -> Result<DownloadJob, AppError> {
    state.queue.retry_job(&job_id)
}

#[tauri::command]
pub fn clear_completed_jobs(state: State<'_, AppState>) -> Result<u64, AppError> {
    state.queue.clear_completed_jobs()
}

#[tauri::command]
pub async fn install_staged_job(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> Result<InstalledMod, AppError> {
    let job = state
        .db
        .get_download_job(&job_id)?
        .ok_or_else(|| AppError::NotFound(format!("Download job '{job_id}' not found")))?;

    if job.status != DownloadStatus::Completed {
        return Err(AppError::InvalidInput(format!(
            "Job '{job_id}' is not completed (status: {})",
            job.status.as_str()
        )));
    }

    let staged_str = job
        .staged_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::NotFound(format!("Download job '{job_id}' has no staged payload"))
        })?;

    let staged_path = PathBuf::from(staged_str);
    if !staged_path.exists() {
        return Err(AppError::NotFound(format!(
            "Staged payload does not exist at '{}'",
            staged_path.display()
        )));
    }

    let db = state.db.clone();
    let staged_clone = staged_path.clone();
    let app_id = job.app_id;
    let pfid = job.published_file_id.clone();
    let title = job.title.clone();
    let author = job.author.clone();
    let preview_url = job.preview_url.clone();
    let time_updated = job.time_updated;

    let installed = tokio::task::spawn_blocking(move || {
        installer::install_staged_mod(
            &db,
            &staged_clone,
            app_id,
            &pfid,
            &title,
            &author,
            &preview_url,
            time_updated,
            Vec::new(),
        )
    })
    .await??;

    let has_links = state
        .db
        .has_active_link_references_to_staged(job.app_id, &job.published_file_id)
        .unwrap_or(true);
    if !has_links {
        let db_cleanup = state.db.clone();
        let pfid_cleanup = job.published_file_id.clone();
        let staged_cleanup = staged_path.clone();
        let app_id_cleanup = job.app_id;
        let _ = tokio::task::spawn_blocking(move || {
            installer::cleanup_staged_path_if_unreferenced(
                &db_cleanup,
                app_id_cleanup,
                &pfid_cleanup,
                &staged_cleanup,
            )
        })
        .await;
        let _ = state.db.update_download_job_staged_path(&job.job_id, None);
    }

    let _ = app_handle.emit(
        "mod-library-updated",
        ModLibraryUpdatedEvent {
            app_id: installed.app_id,
        },
    );
    state.queue.emit_queue_updated();

    Ok(installed)
}

#[tauri::command]
pub fn submit_steam_auth_response(
    state: State<'_, AppState>,
    request_id: String,
    secret: Option<String>,
) -> Result<(), AppError> {
    state.steamcmd.submit_auth_response(&request_id, secret)
}

// --- SteamCMD ---

#[tauri::command]
pub async fn ensure_steamcmd_installed(
    state: State<'_, AppState>,
) -> Result<SteamCmdStatus, AppError> {
    let settings = state.db.get_settings(&state.paths)?;
    let steamcmd_dir = PathBuf::from(&settings.effective_steamcmd_dir);
    state
        .steamcmd
        .ensure_installed(&steamcmd_dir, &state.http())
        .await
}

#[tauri::command]
pub fn get_steamcmd_status(state: State<'_, AppState>) -> Result<SteamCmdStatus, AppError> {
    let settings = state.db.get_settings(&state.paths)?;
    Ok(state
        .steamcmd
        .get_status(Path::new(&settings.effective_steamcmd_dir)))
}

// --- Installed Library & Updates ---

#[tauri::command]
pub fn list_installed_mods(
    state: State<'_, AppState>,
    app_id: Option<u32>,
) -> Result<Vec<InstalledMod>, AppError> {
    state.db.list_installed_mods(app_id)
}

#[tauri::command]
pub async fn toggle_mod_enabled(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    mod_id: String,
    enabled: bool,
) -> Result<InstalledMod, AppError> {
    let db = state.db.clone();
    let updated =
        tokio::task::spawn_blocking(move || installer::toggle_mod_enabled(&db, &mod_id, enabled))
            .await??;

    let _ = app_handle.emit(
        "mod-library-updated",
        ModLibraryUpdatedEvent {
            app_id: updated.app_id,
        },
    );

    Ok(updated)
}

#[tauri::command]
pub async fn uninstall_mod(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    mod_id: String,
) -> Result<u64, AppError> {
    let existing = state.db.get_installed_mod(&mod_id)?;
    let db = state.db.clone();
    let freed =
        tokio::task::spawn_blocking(move || installer::uninstall_mod(&db, &mod_id)).await??;

    if let Some(m) = existing {
        let _ = app_handle.emit(
            "mod-library-updated",
            ModLibraryUpdatedEvent { app_id: m.app_id },
        );
    }

    Ok(freed)
}

#[tauri::command]
pub async fn scan_installed_mods(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    app_id: Option<u32>,
) -> Result<ScanInstalledModsResult, AppError> {
    let db = state.db.clone();
    let mut report =
        tokio::task::spawn_blocking(move || installer::discover_untracked_disk_mods(&db, app_id))
            .await??;

    let mut seen_ids = HashSet::new();
    let numeric_ids: Vec<String> = report
        .pending_imports
        .iter()
        .filter(|cand| cand.is_workshop_id)
        .filter_map(|cand| {
            if seen_ids.insert(cand.published_file_id.clone()) {
                Some(cand.published_file_id.clone())
            } else {
                None
            }
        })
        .collect();

    let remote_items = if numeric_ids.is_empty() {
        Vec::new()
    } else {
        match steam_api::fetch_published_file_details(&state.http(), &numeric_ids).await {
            Ok(items) => items,
            Err(err) => {
                report.warnings.push(format!(
                    "Imported mods using local metadata (Steam Workshop lookup unavailable: {err})"
                ));
                Vec::new()
            }
        }
    };

    let db_commit = state.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        installer::commit_discovered_mods(&db_commit, report, &remote_items)
    })
    .await??;

    if !result.imported_mods.is_empty() {
        let mut affected_apps = HashSet::new();
        for m in &result.imported_mods {
            if affected_apps.insert(m.app_id) {
                let _ = app_handle.emit(
                    "mod-library-updated",
                    ModLibraryUpdatedEvent { app_id: m.app_id },
                );
            }
        }
    }

    Ok(result)
}

#[tauri::command]
pub async fn check_mod_updates(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    app_id: Option<u32>,
) -> Result<Vec<ModUpdateCheckResult>, AppError> {
    let installed = state.db.list_installed_mods(app_id)?;
    if installed.is_empty() {
        return Ok(Vec::new());
    }

    let ids: Vec<String> = installed
        .iter()
        .filter(|m| installer::is_numeric_workshop_id(&m.published_file_id))
        .map(|m| m.published_file_id.clone())
        .collect();

    let remote_items = if ids.is_empty() {
        Vec::new()
    } else {
        steam_api::fetch_published_file_details(&state.http(), &ids).await?
    };
    let results = installer::build_update_check_results(&state.db, app_id, &remote_items)?;

    if let Some(id) = app_id {
        let _ = app_handle.emit("mod-library-updated", ModLibraryUpdatedEvent { app_id: id });
    } else {
        for res in &results {
            let _ = app_handle.emit(
                "mod-library-updated",
                ModLibraryUpdatedEvent { app_id: res.app_id },
            );
        }
    }

    Ok(results)
}

#[tauri::command]
pub fn export_modlist_json(state: State<'_, AppState>, app_id: u32) -> Result<String, AppError> {
    installer::export_modlist_json(&state.db, app_id)
}

#[tauri::command]
pub async fn import_modlist_json(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    json_str: String,
) -> Result<ImportModlistResult, AppError> {
    let parsed = installer::parse_modlist_json(&json_str)?;
    let app_id = parsed.app_id;

    let mut seen = HashSet::new();
    let mut unique_entries = Vec::new();
    for entry in parsed.mods {
        let pfid = entry.published_file_id.trim().to_string();
        if !pfid.is_empty() && seen.insert(pfid) {
            unique_entries.push(entry);
        }
    }

    let total_in_list = unique_entries.len();
    let mut synced_states = 0usize;
    let mut skipped_already_installed = 0usize;
    let mut warnings = Vec::new();
    let mut missing_entries = Vec::new();

    for entry in unique_entries {
        let pfid = entry.published_file_id.trim();
        if let Some(existing) = state.db.get_installed_mod_by_workshop_id(app_id, pfid)? {
            skipped_already_installed += 1;
            if existing.enabled != entry.enabled {
                let db = state.db.clone();
                let mod_id = existing.id.clone();
                let target_enabled = entry.enabled;
                match tokio::task::spawn_blocking(move || {
                    installer::toggle_mod_enabled(&db, &mod_id, target_enabled)
                })
                .await?
                {
                    Ok(_) => synced_states += 1,
                    Err(err) => warnings.push(format!(
                        "Failed to sync enabled state for '{}' ({pfid}): {err}",
                        existing.title
                    )),
                }
            }
        } else if !installer::is_numeric_workshop_id(pfid) {
            warnings.push(format!(
                "Skipped non-Workshop local mod entry '{}' ({pfid}) because it cannot be downloaded from Steam.",
                entry.title
            ));
        } else {
            missing_entries.push(entry);
        }
    }

    let enqueued_jobs = if missing_entries.is_empty() {
        Vec::new()
    } else {
        let missing_ids: Vec<String> = missing_entries
            .iter()
            .map(|e| e.published_file_id.trim().to_string())
            .collect();

        let details_map: HashMap<String, WorkshopItemDetails> =
            match steam_api::fetch_published_file_details(&state.http(), &missing_ids).await {
                Ok(items) => items
                    .into_iter()
                    .map(|item| (item.published_file_id.clone(), item))
                    .collect(),
                Err(err) => {
                    warnings.push(format!(
                        "Failed to fetch live Workshop metadata during modlist import: {err}"
                    ));
                    HashMap::new()
                }
            };

        let mut enqueue_requests = Vec::with_capacity(missing_entries.len());
        for entry in missing_entries {
            let pfid = entry.published_file_id.trim().to_string();
            if let Some(detail) = details_map.get(&pfid) {
                let resolved_app_id = if detail.app_id != 0 {
                    detail.app_id
                } else {
                    app_id
                };
                let title = if detail.title.trim().is_empty() {
                    if entry.title.trim().is_empty() {
                        pfid.clone()
                    } else {
                        entry.title
                    }
                } else {
                    detail.title.clone()
                };
                enqueue_requests.push(EnqueueItemRequest {
                    published_file_id: pfid,
                    app_id: resolved_app_id,
                    title,
                    author: detail.author.clone(),
                    preview_url: detail.preview_url.clone(),
                    file_url: detail.file_url.clone(),
                    file_size: detail.file_size,
                    time_updated: detail.time_updated,
                    dependency_of: None,
                });
            } else {
                let title = if entry.title.trim().is_empty() {
                    pfid.clone()
                } else {
                    entry.title
                };
                enqueue_requests.push(EnqueueItemRequest {
                    published_file_id: pfid,
                    app_id,
                    title,
                    author: String::new(),
                    preview_url: String::new(),
                    file_url: None,
                    file_size: 0,
                    time_updated: 0,
                    dependency_of: None,
                });
            }
        }

        state.queue.enqueue_items(enqueue_requests).await?
    };

    if synced_states > 0 {
        let _ = app_handle.emit("mod-library-updated", ModLibraryUpdatedEvent { app_id });
    }

    Ok(ImportModlistResult {
        app_id,
        total_in_list,
        enqueued_jobs,
        synced_states,
        skipped_already_installed,
        warnings,
    })
}

// --- Profiles, Presets & Cracked Scanner ---

#[tauri::command]
pub fn list_game_profiles(state: State<'_, AppState>) -> Result<Vec<GameProfile>, AppError> {
    state.db.list_game_profiles()
}

#[tauri::command]
pub fn upsert_game_profile(
    state: State<'_, AppState>,
    profile: GameProfile,
) -> Result<GameProfile, AppError> {
    presets::upsert_profile_and_sync(&state.db, &state.paths, profile)
}

#[tauri::command]
pub fn delete_game_profile(
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<(), AppError> {
    presets::delete_profile_and_sync(&state.db, &state.paths, &profile_id)
}

#[tauri::command]
pub fn export_presets_json(state: State<'_, AppState>) -> Result<String, AppError> {
    presets::export_presets_json(&state.db)
}

#[tauri::command]
pub fn import_presets_json(
    state: State<'_, AppState>,
    json_str: String,
) -> Result<ImportPresetsResult, AppError> {
    presets::import_presets_json(&state.db, &state.paths, &json_str)
}

#[tauri::command]
pub fn list_app_mappings(state: State<'_, AppState>) -> Result<Vec<AppMapping>, AppError> {
    state.db.list_app_mappings()
}

#[tauri::command]
pub fn save_app_mapping(
    state: State<'_, AppState>,
    mapping: AppMapping,
) -> Result<AppMapping, AppError> {
    if mapping.app_id == 0 {
        return Err(AppError::InvalidInput(
            "App mapping must have a non-zero Steam AppID".into(),
        ));
    }
    if mapping.mod_dir.trim().is_empty() {
        return Err(AppError::InvalidInput(
            "App mapping mod directory cannot be empty".into(),
        ));
    }

    let saved = state.db.save_app_mapping(&mapping)?;
    state.queue.emit_queue_updated();
    Ok(saved)
}

#[tauri::command]
pub fn delete_app_mapping(state: State<'_, AppState>, app_id: u32) -> Result<(), AppError> {
    state.db.delete_app_mapping(app_id)?;
    state.queue.emit_queue_updated();
    Ok(())
}

#[tauri::command]
pub async fn scan_cracked_games(
    state: State<'_, AppState>,
    root_dir: String,
    max_depth: Option<u32>,
) -> Result<Vec<ScanCandidate>, AppError> {
    let trimmed = root_dir.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "Scan root directory cannot be empty".into(),
        ));
    }

    let root_path = PathBuf::from(trimmed);
    if !root_path.exists() {
        return Err(AppError::NotFound(format!(
            "Scan directory does not exist: '{}'",
            root_path.display()
        )));
    }
    if !root_path.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "Scan path is not a directory: '{}'",
            root_path.display()
        )));
    }

    let profiles = state.db.list_game_profiles()?;
    let depth = max_depth.unwrap_or(4).clamp(1, 16) as usize;

    tokio::task::spawn_blocking(move || scanner::scan_cracked_games(&root_path, depth, &profiles))
        .await?
}

/// Icon files inside a game folder, used when every Steam CDN image misses.
/// Looks at most two levels deep for `*.ico`, `logo.png`, `icon.png` and `app.ico`.
#[tauri::command]
pub fn list_game_icon_files(game_root: String) -> Vec<String> {
    let trimmed = game_root.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let root = PathBuf::from(trimmed);
    if !root.is_dir() {
        return Vec::new();
    }

    let mut found = Vec::new();
    collect_icon_files(&root, 0, &mut found);
    // Prefer PNG art over .ico files: a 32px favicon upscaled looks terrible.
    found.sort_by_key(|path| {
        let lower = path.to_string_lossy().to_ascii_lowercase();
        let rank = if lower.ends_with(".png") { 0 } else { 1 };
        (rank, lower)
    });
    found
        .into_iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect()
}

fn collect_icon_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if depth < 2 {
                collect_icon_files(&path, depth + 1, out);
            }
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let is_icon = lower.ends_with(".ico")
            || lower == "logo.png"
            || lower == "icon.png"
            || lower == "app.ico";
        if is_icon {
            out.push(path);
        }
    }
}
