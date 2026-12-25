use crate::error::AppError;
use crate::models::{
    now_unix_secs, AppMapping, AppSettings, AuthMode, DownloadJob, DownloadPathKind,
    DownloadStatus, FavoriteEntry, GameProfile, InstallMode, InstallStrategy, InstalledMod,
    Language, NewFavoritePayload, UpdateSettingsPayload,
};
use crate::paths::AppPaths;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(db_path: &Path) -> Result<Self, AppError> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        Self::from_connection(conn)
    }

    pub fn open_in_memory() -> Result<Self, AppError> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self, AppError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        init_schema(&conn)?;
        migrate_settings_columns(&conn)?;
        seed_default_settings(&conn)?;
        recover_interrupted_jobs(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, AppError> {
        self.conn
            .lock()
            .map_err(|e| AppError::Internal(format!("Database mutex poisoned: {e}")))
    }

    // --- Settings CRUD ---

    pub fn get_stored_settings(&self) -> Result<UpdateSettingsPayload, AppError> {
        let conn = self.lock_conn()?;
        let row = conn
            .query_row(
                "SELECT staging_dir, steamcmd_dir, concurrency, language, clipboard_watch, auth_mode, steam_username, steam_web_api_key,
                        accent_color, custom_bg_enabled, custom_bg_path, custom_bg_opacity, nexus_api_key,
                        network_mode, proxy_url, translate_engine
                 FROM settings WHERE id = 1",
                [],
                |r| {
                    let lang_str: String = r.get(3)?;
                    let auth_str: String = r.get(5)?;
                    let concurrency_raw: i64 = r.get(2)?;
                    let clipboard_int: i64 = r.get(4)?;
                    let custom_bg_int: i64 = r.get(9)?;
                    let bg_opacity_raw: i64 = r.get(11)?;
                    Ok(UpdateSettingsPayload {
                        staging_dir: r.get(0)?,
                        steamcmd_dir: r.get(1)?,
                        concurrency: concurrency_raw.clamp(1, 8) as u32,
                        language: Language::from_str(&lang_str).unwrap_or(Language::En),
                        clipboard_watch: clipboard_int != 0,
                        auth_mode: AuthMode::from_str(&auth_str).unwrap_or(AuthMode::Anonymous),
                        steam_username: r.get(6)?,
                        steam_web_api_key: r.get(7)?,
                        accent_color: r.get(8)?,
                        custom_bg_enabled: custom_bg_int != 0,
                        custom_bg_path: r.get(10)?,
                        custom_bg_opacity: bg_opacity_raw.clamp(0, 100) as u32,
                        nexus_api_key: r.get(12)?,
                        network_mode: r.get(13)?,
                        proxy_url: r.get(14)?,
                        translate_engine: r.get(15)?,
                    })
                },
            )
            .optional()?;

        Ok(row.unwrap_or_default())
    }

    pub fn get_settings(&self, paths: &AppPaths) -> Result<AppSettings, AppError> {
        let stored = self.get_stored_settings()?;
        Ok(stored.to_app_settings(paths))
    }

    /// Writes a consistent snapshot of the current database to `dest`
    /// (used when the user moves the data directory).
    pub fn export_to(&self, dest: &Path) -> Result<(), AppError> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = self.lock_conn()?;
        conn.execute("VACUUM INTO ?1", params![dest.to_string_lossy().into_owned()])?;
        Ok(())
    }

    // --- Favorites (cross-source bookmarks) ---

    pub fn list_favorites(&self) -> Result<Vec<FavoriteEntry>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, source, external_id, app_id, game_name, title, author, preview_url,
                    page_url, tags_json, note, remote_time_updated, created_at, updated_at
             FROM favorites ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], map_favorite_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_favorite(&self, payload: &NewFavoritePayload) -> Result<FavoriteEntry, AppError> {
        let source = payload.source.trim().to_ascii_lowercase();
        let external_id = payload.external_id.trim();
        if source.is_empty() || external_id.is_empty() {
            return Err(AppError::InvalidInput(
                "Favorite requires both a source and an external id".into(),
            ));
        }

        let id = format!("{source}:{external_id}");
        let now = now_unix_secs();
        let tags_json = serde_json::to_string(&payload.tags)?;

        {
            let conn = self.lock_conn()?;
            conn.execute(
                "INSERT INTO favorites (id, source, external_id, app_id, game_name, title, author,
                                        preview_url, page_url, tags_json, note, remote_time_updated,
                                        created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)
                 ON CONFLICT(id) DO UPDATE SET
                    app_id = excluded.app_id,
                    game_name = excluded.game_name,
                    title = excluded.title,
                    author = excluded.author,
                    preview_url = excluded.preview_url,
                    page_url = excluded.page_url,
                    tags_json = excluded.tags_json,
                    note = CASE WHEN excluded.note = '' THEN favorites.note ELSE excluded.note END,
                    remote_time_updated = excluded.remote_time_updated,
                    updated_at = excluded.updated_at",
                params![
                    id,
                    source,
                    external_id,
                    payload.app_id as i64,
                    payload.game_name.trim(),
                    payload.title.trim(),
                    payload.author.trim(),
                    payload.preview_url.trim(),
                    payload.page_url.trim(),
                    tags_json,
                    payload.note.trim(),
                    payload.remote_time_updated,
                    now,
                ],
            )?;
        }

        self.get_favorite(&id)?
            .ok_or_else(|| AppError::NotFound(format!("Favorite '{id}' not found")))
    }

    pub fn get_favorite(&self, id: &str) -> Result<Option<FavoriteEntry>, AppError> {
        let conn = self.lock_conn()?;
        let row = conn
            .query_row(
                "SELECT id, source, external_id, app_id, game_name, title, author, preview_url,
                        page_url, tags_json, note, remote_time_updated, created_at, updated_at
                 FROM favorites WHERE id = ?1",
                params![id],
                map_favorite_row,
            )
            .optional()?;
        Ok(row)
    }

    pub fn delete_favorite(&self, id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM favorites WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn update_favorite_note(&self, id: &str, note: &str) -> Result<FavoriteEntry, AppError> {
        {
            let conn = self.lock_conn()?;
            conn.execute(
                "UPDATE favorites SET note = ?1, updated_at = ?2 WHERE id = ?3",
                params![note.trim(), now_unix_secs(), id],
            )?;
        }
        self.get_favorite(id)?
            .ok_or_else(|| AppError::NotFound(format!("Favorite '{id}' not found")))
    }

    pub fn update_settings(
        &self,
        payload: &UpdateSettingsPayload,
        paths: &AppPaths,
    ) -> Result<AppSettings, AppError> {
        let conn = self.lock_conn()?;
        let now = now_unix_secs();
        conn.execute(
            "INSERT INTO settings (id, staging_dir, steamcmd_dir, concurrency, language, clipboard_watch, auth_mode, steam_username, steam_web_api_key,
                                   accent_color, custom_bg_enabled, custom_bg_path, custom_bg_opacity, nexus_api_key,
                                   network_mode, proxy_url, translate_engine, updated_at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT(id) DO UPDATE SET
                staging_dir = excluded.staging_dir,
                steamcmd_dir = excluded.steamcmd_dir,
                concurrency = excluded.concurrency,
                language = excluded.language,
                clipboard_watch = excluded.clipboard_watch,
                auth_mode = excluded.auth_mode,
                steam_username = excluded.steam_username,
                steam_web_api_key = excluded.steam_web_api_key,
                accent_color = excluded.accent_color,
                custom_bg_enabled = excluded.custom_bg_enabled,
                custom_bg_path = excluded.custom_bg_path,
                custom_bg_opacity = excluded.custom_bg_opacity,
                nexus_api_key = excluded.nexus_api_key,
                network_mode = excluded.network_mode,
                proxy_url = excluded.proxy_url,
                translate_engine = excluded.translate_engine,
                updated_at = excluded.updated_at",
            params![
                payload.staging_dir.trim(),
                payload.steamcmd_dir.trim(),
                payload.concurrency as i64,
                payload.language.as_str(),
                if payload.clipboard_watch { 1i64 } else { 0i64 },
                payload.auth_mode.as_str(),
                payload.steam_username.trim(),
                payload.steam_web_api_key.trim(),
                payload.accent_color.trim(),
                if payload.custom_bg_enabled { 1i64 } else { 0i64 },
                payload.custom_bg_path.trim(),
                payload.custom_bg_opacity.min(100) as i64,
                payload.nexus_api_key.trim(),
                if payload.network_mode.trim().is_empty() {
                    "auto"
                } else {
                    payload.network_mode.trim()
                },
                payload.proxy_url.trim(),
                if payload.translate_engine.trim().is_empty() {
                    "auto"
                } else {
                    payload.translate_engine.trim()
                },
                now,
            ],
        )?;
        drop(conn);
        self.get_settings(paths)
    }

    // --- Game Profiles CRUD ---

    pub fn list_game_profiles(&self) -> Result<Vec<GameProfile>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, app_id, name, is_builtin, install_strategy, mod_subpath, naming_template,
                    install_mode, extract_archives, extract_gma, generate_paradox_mod,
                    exe_names_json, file_extensions_json, notes, updated_at
             FROM game_profiles
             ORDER BY is_builtin DESC, name ASC",
        )?;
        let rows = stmt.query_map([], map_game_profile_row)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn get_game_profile(&self, profile_id: &str) -> Result<Option<GameProfile>, AppError> {
        let conn = self.lock_conn()?;
        let res = conn
            .query_row(
                "SELECT id, app_id, name, is_builtin, install_strategy, mod_subpath, naming_template,
                        install_mode, extract_archives, extract_gma, generate_paradox_mod,
                        exe_names_json, file_extensions_json, notes, updated_at
                 FROM game_profiles WHERE id = ?1",
                params![profile_id],
                map_game_profile_row,
            )
            .optional()?;
        Ok(res)
    }

    pub fn find_game_profile_by_app_id(&self, app_id: u32) -> Result<Option<GameProfile>, AppError> {
        let conn = self.lock_conn()?;
        let res = conn
            .query_row(
                "SELECT id, app_id, name, is_builtin, install_strategy, mod_subpath, naming_template,
                        install_mode, extract_archives, extract_gma, generate_paradox_mod,
                        exe_names_json, file_extensions_json, notes, updated_at
                 FROM game_profiles WHERE app_id = ?1
                 ORDER BY is_builtin DESC, updated_at DESC LIMIT 1",
                params![app_id as i64],
                map_game_profile_row,
            )
            .optional()?;
        Ok(res)
    }

    pub fn count_game_profiles(&self) -> Result<usize, AppError> {
        let conn = self.lock_conn()?;
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM game_profiles", [], |r| r.get(0))?;
        Ok(count.max(0) as usize)
    }

    pub fn upsert_game_profile(&self, profile: &GameProfile) -> Result<GameProfile, AppError> {
        let conn = self.lock_conn()?;
        let updated_at = if profile.updated_at > 0 {
            profile.updated_at
        } else {
            now_unix_secs()
        };
        let exe_names_json = serde_json::to_string(&profile.exe_names)?;
        let file_extensions_json = serde_json::to_string(&profile.file_extensions)?;
        conn.execute(
            "INSERT INTO game_profiles (
                id, app_id, name, is_builtin, install_strategy, mod_subpath, naming_template,
                install_mode, extract_archives, extract_gma, generate_paradox_mod,
                exe_names_json, file_extensions_json, notes, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(id) DO UPDATE SET
                app_id = excluded.app_id,
                name = excluded.name,
                is_builtin = excluded.is_builtin,
                install_strategy = excluded.install_strategy,
                mod_subpath = excluded.mod_subpath,
                naming_template = excluded.naming_template,
                install_mode = excluded.install_mode,
                extract_archives = excluded.extract_archives,
                extract_gma = excluded.extract_gma,
                generate_paradox_mod = excluded.generate_paradox_mod,
                exe_names_json = excluded.exe_names_json,
                file_extensions_json = excluded.file_extensions_json,
                notes = excluded.notes,
                updated_at = excluded.updated_at",
            params![
                profile.id,
                profile.app_id as i64,
                profile.name,
                if profile.is_builtin { 1i64 } else { 0i64 },
                profile.install_strategy.as_str(),
                profile.mod_subpath,
                profile.naming_template,
                profile.install_mode.as_str(),
                if profile.extract_archives { 1i64 } else { 0i64 },
                if profile.extract_gma { 1i64 } else { 0i64 },
                if profile.generate_paradox_mod { 1i64 } else { 0i64 },
                exe_names_json,
                file_extensions_json,
                profile.notes,
                updated_at,
            ],
        )?;
        drop(conn);
        let mut out = profile.clone();
        out.updated_at = updated_at;
        Ok(out)
    }

    pub fn upsert_game_profiles_batch(
        &self,
        profiles: &[GameProfile],
    ) -> Result<(usize, usize), AppError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let mut inserted = 0usize;
        let mut updated = 0usize;

        for profile in profiles {
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM game_profiles WHERE id = ?1)",
                    params![profile.id],
                    |r| r.get::<_, i64>(0),
                )
                .map(|v| v != 0)?;

            let updated_at = if profile.updated_at > 0 {
                profile.updated_at
            } else {
                now_unix_secs()
            };
            let exe_names_json = serde_json::to_string(&profile.exe_names)?;
            let file_extensions_json = serde_json::to_string(&profile.file_extensions)?;

            tx.execute(
                "INSERT INTO game_profiles (
                    id, app_id, name, is_builtin, install_strategy, mod_subpath, naming_template,
                    install_mode, extract_archives, extract_gma, generate_paradox_mod,
                    exe_names_json, file_extensions_json, notes, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT(id) DO UPDATE SET
                    app_id = excluded.app_id,
                    name = excluded.name,
                    is_builtin = excluded.is_builtin,
                    install_strategy = excluded.install_strategy,
                    mod_subpath = excluded.mod_subpath,
                    naming_template = excluded.naming_template,
                    install_mode = excluded.install_mode,
                    extract_archives = excluded.extract_archives,
                    extract_gma = excluded.extract_gma,
                    generate_paradox_mod = excluded.generate_paradox_mod,
                    exe_names_json = excluded.exe_names_json,
                    file_extensions_json = excluded.file_extensions_json,
                    notes = excluded.notes,
                    updated_at = excluded.updated_at",
                params![
                    profile.id,
                    profile.app_id as i64,
                    profile.name,
                    if profile.is_builtin { 1i64 } else { 0i64 },
                    profile.install_strategy.as_str(),
                    profile.mod_subpath,
                    profile.naming_template,
                    profile.install_mode.as_str(),
                    if profile.extract_archives { 1i64 } else { 0i64 },
                    if profile.extract_gma { 1i64 } else { 0i64 },
                    if profile.generate_paradox_mod { 1i64 } else { 0i64 },
                    exe_names_json,
                    file_extensions_json,
                    profile.notes,
                    updated_at,
                ],
            )?;

            if exists {
                updated += 1;
            } else {
                inserted += 1;
            }
        }

        tx.commit()?;
        Ok((inserted, updated))
    }

    pub fn delete_game_profile(&self, profile_id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM game_profiles WHERE id = ?1",
            params![profile_id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!(
                "Game profile '{profile_id}' not found"
            )));
        }
        Ok(())
    }

    // --- App Mappings CRUD ---

    pub fn list_app_mappings(&self) -> Result<Vec<AppMapping>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT app_id, game_root, mod_dir, profile_id, detected_by, updated_at
             FROM app_mappings ORDER BY app_id ASC",
        )?;
        let rows = stmt.query_map([], map_app_mapping_row)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn get_app_mapping(&self, app_id: u32) -> Result<Option<AppMapping>, AppError> {
        let conn = self.lock_conn()?;
        let res = conn
            .query_row(
                "SELECT app_id, game_root, mod_dir, profile_id, detected_by, updated_at
                 FROM app_mappings WHERE app_id = ?1",
                params![app_id as i64],
                map_app_mapping_row,
            )
            .optional()?;
        Ok(res)
    }

    pub fn save_app_mapping(&self, mapping: &AppMapping) -> Result<AppMapping, AppError> {
        let conn = self.lock_conn()?;
        let updated_at = if mapping.updated_at > 0 {
            mapping.updated_at
        } else {
            now_unix_secs()
        };
        conn.execute(
            "INSERT INTO app_mappings (app_id, game_root, mod_dir, profile_id, detected_by, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(app_id) DO UPDATE SET
                game_root = excluded.game_root,
                mod_dir = excluded.mod_dir,
                profile_id = excluded.profile_id,
                detected_by = excluded.detected_by,
                updated_at = excluded.updated_at",
            params![
                mapping.app_id as i64,
                mapping.game_root,
                mapping.mod_dir,
                mapping.profile_id,
                mapping.detected_by,
                updated_at,
            ],
        )?;
        let mut out = mapping.clone();
        out.updated_at = updated_at;
        Ok(out)
    }

    pub fn delete_app_mapping(&self, app_id: u32) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM app_mappings WHERE app_id = ?1",
            params![app_id as i64],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!(
                "App mapping for AppID {app_id} not found"
            )));
        }
        Ok(())
    }

    // --- Installed Mods CRUD ---

    pub fn list_installed_mods(&self, app_id: Option<u32>) -> Result<Vec<InstalledMod>, AppError> {
        let conn = self.lock_conn()?;
        let mut out = Vec::new();
        if let Some(id) = app_id {
            let mut stmt = conn.prepare(
                "SELECT id, published_file_id, app_id, title, author, preview_url,
                        installed_version, local_time_updated, remote_time_updated,
                        install_path, install_mode, enabled, size_bytes,
                        dependencies_json, descriptor_path, installed_at
                 FROM installed_mods WHERE app_id = ?1
                 ORDER BY installed_at DESC",
            )?;
            let rows = stmt.query_map(params![id as i64], map_installed_mod_row)?;
            for item in rows {
                out.push(item?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, published_file_id, app_id, title, author, preview_url,
                        installed_version, local_time_updated, remote_time_updated,
                        install_path, install_mode, enabled, size_bytes,
                        dependencies_json, descriptor_path, installed_at
                 FROM installed_mods
                 ORDER BY installed_at DESC",
            )?;
            let rows = stmt.query_map([], map_installed_mod_row)?;
            for item in rows {
                out.push(item?);
            }
        }
        Ok(out)
    }

    pub fn get_installed_mod(&self, mod_id: &str) -> Result<Option<InstalledMod>, AppError> {
        let conn = self.lock_conn()?;
        let res = conn
            .query_row(
                "SELECT id, published_file_id, app_id, title, author, preview_url,
                        installed_version, local_time_updated, remote_time_updated,
                        install_path, install_mode, enabled, size_bytes,
                        dependencies_json, descriptor_path, installed_at
                 FROM installed_mods WHERE id = ?1",
                params![mod_id],
                map_installed_mod_row,
            )
            .optional()?;
        Ok(res)
    }

    pub fn get_installed_mod_by_workshop_id(
        &self,
        app_id: u32,
        published_file_id: &str,
    ) -> Result<Option<InstalledMod>, AppError> {
        let conn = self.lock_conn()?;
        let res = conn
            .query_row(
                "SELECT id, published_file_id, app_id, title, author, preview_url,
                        installed_version, local_time_updated, remote_time_updated,
                        install_path, install_mode, enabled, size_bytes,
                        dependencies_json, descriptor_path, installed_at
                 FROM installed_mods WHERE app_id = ?1 AND published_file_id = ?2",
                params![app_id as i64, published_file_id],
                map_installed_mod_row,
            )
            .optional()?;
        Ok(res)
    }

    pub fn is_workshop_item_installed(
        &self,
        app_id: u32,
        published_file_id: &str,
    ) -> Result<bool, AppError> {
        let conn = self.lock_conn()?;
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM installed_mods WHERE app_id = ?1 AND published_file_id = ?2)",
            params![app_id as i64, published_file_id],
            |r| r.get(0),
        )?;
        Ok(exists != 0)
    }

    pub fn upsert_installed_mod(&self, m: &InstalledMod) -> Result<InstalledMod, AppError> {
        let conn = self.lock_conn()?;
        let deps_json = serde_json::to_string(&m.dependencies)?;
        let installed_at = if m.installed_at > 0 {
            m.installed_at
        } else {
            now_unix_secs()
        };
        conn.execute(
            "INSERT INTO installed_mods (
                id, published_file_id, app_id, title, author, preview_url,
                installed_version, local_time_updated, remote_time_updated,
                install_path, install_mode, enabled, size_bytes,
                dependencies_json, descriptor_path, installed_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT(app_id, published_file_id) DO UPDATE SET
                title = excluded.title,
                author = excluded.author,
                preview_url = excluded.preview_url,
                installed_version = excluded.installed_version,
                local_time_updated = excluded.local_time_updated,
                remote_time_updated = excluded.remote_time_updated,
                install_path = excluded.install_path,
                install_mode = excluded.install_mode,
                enabled = excluded.enabled,
                size_bytes = excluded.size_bytes,
                dependencies_json = excluded.dependencies_json,
                descriptor_path = excluded.descriptor_path,
                installed_at = excluded.installed_at",
            params![
                m.id,
                m.published_file_id,
                m.app_id as i64,
                m.title,
                m.author,
                m.preview_url,
                m.installed_version,
                m.local_time_updated,
                m.remote_time_updated,
                m.install_path,
                m.install_mode.as_str(),
                if m.enabled { 1i64 } else { 0i64 },
                m.size_bytes as i64,
                deps_json,
                m.descriptor_path,
                installed_at,
            ],
        )?;
        drop(conn);
        self.get_installed_mod_by_workshop_id(m.app_id, &m.published_file_id)?
            .ok_or_else(|| AppError::Internal("Failed to read back upserted installed_mod".into()))
    }

    pub fn update_mod_enabled_state(
        &self,
        mod_id: &str,
        enabled: bool,
        install_path: &str,
        descriptor_path: Option<&str>,
    ) -> Result<InstalledMod, AppError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "UPDATE installed_mods
             SET enabled = ?2, install_path = ?3, descriptor_path = ?4
             WHERE id = ?1",
            params![
                mod_id,
                if enabled { 1i64 } else { 0i64 },
                install_path,
                descriptor_path,
            ],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!(
                "Installed mod '{mod_id}' not found"
            )));
        }
        drop(conn);
        self.get_installed_mod(mod_id)?
            .ok_or_else(|| AppError::NotFound(format!("Installed mod '{mod_id}' not found")))
    }

    pub fn update_installed_mod_remote_time(
        &self,
        mod_id: &str,
        remote_time_updated: i64,
    ) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE installed_mods SET remote_time_updated = ?2 WHERE id = ?1",
            params![mod_id, remote_time_updated],
        )?;
        Ok(())
    }

    pub fn delete_installed_mod(&self, mod_id: &str) -> Result<Option<InstalledMod>, AppError> {
        let existing = self.get_installed_mod(mod_id)?;
        if existing.is_some() {
            let conn = self.lock_conn()?;
            conn.execute("DELETE FROM installed_mods WHERE id = ?1", params![mod_id])?;
        }
        Ok(existing)
    }

    pub fn has_active_link_references_to_staged(&self, app_id: u32, published_file_id: &str) -> Result<bool, AppError> {
        let conn = self.lock_conn()?;
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM installed_mods
                WHERE app_id = ?1 AND published_file_id = ?2
                  AND install_mode IN ('junction', 'hardlink')
            )",
            params![app_id as i64, published_file_id],
            |r| r.get(0),
        )?;
        Ok(exists != 0)
    }

    // --- Download Queue CRUD ---

    pub fn insert_download_job(&self, job: &DownloadJob) -> Result<DownloadJob, AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO download_queue (
                job_id, published_file_id, app_id, title, author, preview_url, file_url,
                file_size, bytes_downloaded, status, path_used, error_message,
                dependency_of, time_updated, staged_path, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                job.job_id,
                job.published_file_id,
                job.app_id as i64,
                job.title,
                job.author,
                job.preview_url,
                job.file_url,
                job.file_size as i64,
                job.bytes_downloaded as i64,
                job.status.as_str(),
                job.path_used.as_str(),
                job.error_message,
                job.dependency_of,
                job.time_updated,
                job.staged_path,
                job.created_at,
                job.updated_at,
            ],
        )?;
        drop(conn);
        self.get_download_job(&job.job_id)?
            .ok_or_else(|| AppError::Internal("Failed to read back inserted download job".into()))
    }

    pub fn get_download_job(&self, job_id: &str) -> Result<Option<DownloadJob>, AppError> {
        let conn = self.lock_conn()?;
        let res = conn
            .query_row(
                "SELECT q.job_id, q.published_file_id, q.app_id, q.title, q.author, q.preview_url,
                        q.file_url, q.file_size, q.bytes_downloaded, q.status, q.path_used,
                        q.error_message, q.dependency_of, q.time_updated, q.staged_path,
                        q.created_at, q.updated_at,
                        (m.app_id IS NOT NULL) AS has_mapping
                 FROM download_queue q
                 LEFT JOIN app_mappings m ON q.app_id = m.app_id
                 WHERE q.job_id = ?1",
                params![job_id],
                map_download_job_row,
            )
            .optional()?;
        Ok(res)
    }

    pub fn list_download_jobs(&self) -> Result<Vec<DownloadJob>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT q.job_id, q.published_file_id, q.app_id, q.title, q.author, q.preview_url,
                    q.file_url, q.file_size, q.bytes_downloaded, q.status, q.path_used,
                    q.error_message, q.dependency_of, q.time_updated, q.staged_path,
                    q.created_at, q.updated_at,
                    (m.app_id IS NOT NULL) AS has_mapping
             FROM download_queue q
             LEFT JOIN app_mappings m ON q.app_id = m.app_id
             ORDER BY q.created_at DESC",
        )?;
        let rows = stmt.query_map([], map_download_job_row)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn list_queued_jobs(&self, limit: usize) -> Result<Vec<DownloadJob>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT q.job_id, q.published_file_id, q.app_id, q.title, q.author, q.preview_url,
                    q.file_url, q.file_size, q.bytes_downloaded, q.status, q.path_used,
                    q.error_message, q.dependency_of, q.time_updated, q.staged_path,
                    q.created_at, q.updated_at,
                    (m.app_id IS NOT NULL) AS has_mapping
             FROM download_queue q
             LEFT JOIN app_mappings m ON q.app_id = m.app_id
             WHERE q.status = 'queued'
             ORDER BY q.created_at ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], map_download_job_row)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn count_active_jobs(&self) -> Result<usize, AppError> {
        let conn = self.lock_conn()?;
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM download_queue WHERE status IN ('resolving', 'downloading', 'installing')",
            [],
            |r| r.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    pub fn update_download_job_status(
        &self,
        job_id: &str,
        status: DownloadStatus,
        path_used: Option<DownloadPathKind>,
        error_message: Option<&str>,
    ) -> Result<DownloadJob, AppError> {
        let conn = self.lock_conn()?;
        let now = now_unix_secs();
        let affected = if let Some(path) = path_used {
            conn.execute(
                "UPDATE download_queue
                 SET status = ?2, path_used = ?3, error_message = ?4, updated_at = ?5
                 WHERE job_id = ?1",
                params![job_id, status.as_str(), path.as_str(), error_message, now],
            )?
        } else {
            conn.execute(
                "UPDATE download_queue
                 SET status = ?2, error_message = ?3, updated_at = ?4
                 WHERE job_id = ?1",
                params![job_id, status.as_str(), error_message, now],
            )?
        };
        if affected == 0 {
            return Err(AppError::NotFound(format!(
                "Download job '{job_id}' not found"
            )));
        }
        drop(conn);
        self.get_download_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("Download job '{job_id}' not found")))
    }

    pub fn update_download_job_progress(
        &self,
        job_id: &str,
        bytes_downloaded: u64,
        file_size: Option<u64>,
    ) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        let now = now_unix_secs();
        if let Some(total) = file_size {
            conn.execute(
                "UPDATE download_queue SET bytes_downloaded = ?2, file_size = ?3, updated_at = ?4 WHERE job_id = ?1",
                params![job_id, bytes_downloaded as i64, total as i64, now],
            )?;
        } else {
            conn.execute(
                "UPDATE download_queue SET bytes_downloaded = ?2, updated_at = ?3 WHERE job_id = ?1",
                params![job_id, bytes_downloaded as i64, now],
            )?;
        }
        Ok(())
    }

    pub fn update_download_job_completed(
        &self,
        job_id: &str,
        bytes_downloaded: u64,
        file_size: u64,
        path_used: DownloadPathKind,
        staged_path: Option<&str>,
    ) -> Result<DownloadJob, AppError> {
        let conn = self.lock_conn()?;
        let now = now_unix_secs();
        let affected = conn.execute(
            "UPDATE download_queue
             SET status = 'completed',
                 bytes_downloaded = ?2,
                 file_size = ?3,
                 path_used = ?4,
                 staged_path = ?5,
                 error_message = NULL,
                 updated_at = ?6
             WHERE job_id = ?1",
            params![
                job_id,
                bytes_downloaded as i64,
                file_size as i64,
                path_used.as_str(),
                staged_path,
                now
            ],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!(
                "Download job '{job_id}' not found"
            )));
        }
        drop(conn);
        self.get_download_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("Download job '{job_id}' not found")))
    }

    pub fn update_download_job_staged_path(
        &self,
        job_id: &str,
        staged_path: Option<&str>,
    ) -> Result<DownloadJob, AppError> {
        let conn = self.lock_conn()?;
        let now = now_unix_secs();
        let affected = conn.execute(
            "UPDATE download_queue SET staged_path = ?2, updated_at = ?3 WHERE job_id = ?1",
            params![job_id, staged_path, now],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!(
                "Download job '{job_id}' not found"
            )));
        }
        drop(conn);
        self.get_download_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("Download job '{job_id}' not found")))
    }

    pub fn update_download_job_metadata(
        &self,
        job_id: &str,
        app_id: u32,
        title: &str,
        author: &str,
        preview_url: &str,
        file_url: Option<&str>,
        file_size: u64,
        time_updated: i64,
    ) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        let now = now_unix_secs();
        conn.execute(
            "UPDATE download_queue
             SET app_id = ?2, title = ?3, author = ?4, preview_url = ?5, file_url = ?6,
                 file_size = ?7, time_updated = ?8, updated_at = ?9
             WHERE job_id = ?1",
            params![
                job_id,
                app_id as i64,
                title,
                author,
                preview_url,
                file_url,
                file_size as i64,
                time_updated,
                now
            ],
        )?;
        Ok(())
    }

    pub fn clear_completed_jobs(&self) -> Result<u64, AppError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM download_queue
             WHERE status IN ('cancelled', 'failed')
                OR (
                    status = 'completed'
                    AND (
                        staged_path IS NULL
                        OR staged_path = ''
                        OR app_id IN (SELECT app_id FROM app_mappings)
                    )
                )",
            [],
        )?;
        Ok(affected as u64)
    }
}

fn init_schema(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS settings (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            staging_dir TEXT NOT NULL DEFAULT '',
            steamcmd_dir TEXT NOT NULL DEFAULT '',
            concurrency INTEGER NOT NULL DEFAULT 3,
            language TEXT NOT NULL DEFAULT 'en',
            clipboard_watch INTEGER NOT NULL DEFAULT 0,
            auth_mode TEXT NOT NULL DEFAULT 'anonymous',
            steam_username TEXT NOT NULL DEFAULT '',
            steam_web_api_key TEXT NOT NULL DEFAULT '',
            accent_color TEXT NOT NULL DEFAULT '',
            custom_bg_enabled INTEGER NOT NULL DEFAULT 0,
            custom_bg_path TEXT NOT NULL DEFAULT '',
            custom_bg_opacity INTEGER NOT NULL DEFAULT 56,
            nexus_api_key TEXT NOT NULL DEFAULT '',
            network_mode TEXT NOT NULL DEFAULT 'auto',
            proxy_url TEXT NOT NULL DEFAULT '',
            translate_engine TEXT NOT NULL DEFAULT 'auto',
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS game_profiles (
            id TEXT PRIMARY KEY,
            app_id INTEGER NOT NULL,
            name TEXT NOT NULL,
            is_builtin INTEGER NOT NULL DEFAULT 0,
            install_strategy TEXT NOT NULL,
            mod_subpath TEXT NOT NULL,
            naming_template TEXT NOT NULL,
            install_mode TEXT NOT NULL,
            extract_archives INTEGER NOT NULL DEFAULT 1,
            extract_gma INTEGER NOT NULL DEFAULT 0,
            generate_paradox_mod INTEGER NOT NULL DEFAULT 0,
            exe_names_json TEXT NOT NULL DEFAULT '[]',
            file_extensions_json TEXT NOT NULL DEFAULT '[]',
            notes TEXT NOT NULL DEFAULT '',
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS app_mappings (
            app_id INTEGER PRIMARY KEY,
            game_root TEXT NOT NULL,
            mod_dir TEXT NOT NULL,
            profile_id TEXT NOT NULL,
            detected_by TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS installed_mods (
            id TEXT PRIMARY KEY,
            published_file_id TEXT NOT NULL,
            app_id INTEGER NOT NULL,
            title TEXT NOT NULL,
            author TEXT NOT NULL DEFAULT '',
            preview_url TEXT NOT NULL DEFAULT '',
            installed_version INTEGER NOT NULL DEFAULT 0,
            local_time_updated INTEGER NOT NULL DEFAULT 0,
            remote_time_updated INTEGER NOT NULL DEFAULT 0,
            install_path TEXT NOT NULL,
            install_mode TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1,
            size_bytes INTEGER NOT NULL DEFAULT 0,
            dependencies_json TEXT NOT NULL DEFAULT '[]',
            descriptor_path TEXT,
            installed_at INTEGER NOT NULL,
            UNIQUE(app_id, published_file_id)
        );

        CREATE TABLE IF NOT EXISTS download_queue (
            job_id TEXT PRIMARY KEY,
            published_file_id TEXT NOT NULL,
            app_id INTEGER NOT NULL,
            title TEXT NOT NULL,
            author TEXT NOT NULL DEFAULT '',
            preview_url TEXT NOT NULL DEFAULT '',
            file_url TEXT,
            file_size INTEGER NOT NULL DEFAULT 0,
            bytes_downloaded INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL,
            path_used TEXT NOT NULL DEFAULT 'pending',
            error_message TEXT,
            dependency_of TEXT,
            time_updated INTEGER NOT NULL DEFAULT 0,
            staged_path TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS favorites (
            id TEXT PRIMARY KEY,
            source TEXT NOT NULL,
            external_id TEXT NOT NULL,
            app_id INTEGER NOT NULL DEFAULT 0,
            game_name TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL,
            author TEXT NOT NULL DEFAULT '',
            preview_url TEXT NOT NULL DEFAULT '',
            page_url TEXT NOT NULL DEFAULT '',
            tags_json TEXT NOT NULL DEFAULT '[]',
            note TEXT NOT NULL DEFAULT '',
            remote_time_updated INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            UNIQUE(source, external_id)
        );

        CREATE TABLE IF NOT EXISTS translation_cache (
            cache_key TEXT PRIMARY KEY,
            target TEXT NOT NULL,
            source_len INTEGER NOT NULL DEFAULT 0,
            translated TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_translation_created ON translation_cache(created_at);",
    )
}

impl Database {
    /// Returns a cached translation for the given key.
    pub fn get_translation(&self, cache_key: &str) -> Result<Option<String>, AppError> {
        let conn = self.lock_conn()?;
        let value = conn
            .query_row(
                "SELECT translated FROM translation_cache WHERE cache_key = ?1",
                params![cache_key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(value)
    }

    /// Stores a translation so repeated views never hit the network again.
    pub fn put_translation(
        &self,
        cache_key: &str,
        target: &str,
        source_len: usize,
        translated: &str,
    ) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO translation_cache (cache_key, target, source_len, translated, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(cache_key) DO UPDATE SET
                translated = excluded.translated,
                created_at = excluded.created_at",
            params![cache_key, target, source_len as i64, translated, now_unix_secs()],
        )?;
        Ok(())
    }

    /// Drops cached translations older than `days` (keeps the table small).
    pub fn prune_translations(&self, days: i64) -> Result<usize, AppError> {
        let cutoff = now_unix_secs() - days.max(1) * 86_400;
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM translation_cache WHERE created_at < ?1",
            params![cutoff],
        )?;
        Ok(affected)
    }
}

fn seed_default_settings(conn: &Connection) -> Result<(), rusqlite::Error> {
    let now = now_unix_secs();
    conn.execute(
        "INSERT OR IGNORE INTO settings (
            id, staging_dir, steamcmd_dir, concurrency, language,
            clipboard_watch, auth_mode, steam_username, steam_web_api_key, updated_at
         ) VALUES (1, '', '', 3, 'en', 0, 'anonymous', '', '', ?1)",
        params![now],
    )?;
    Ok(())
}

fn recover_interrupted_jobs(conn: &Connection) -> Result<(), rusqlite::Error> {
    let now = now_unix_secs();
    conn.execute(
        "UPDATE download_queue
         SET status = 'paused', updated_at = ?1
         WHERE status IN ('resolving', 'downloading', 'installing')",
        params![now],
    )?;
    Ok(())
}

/// Adds appearance-related columns to databases created by older builds.
fn migrate_settings_columns(conn: &Connection) -> Result<(), rusqlite::Error> {
    let mut existing = std::collections::HashSet::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(settings)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        for name in rows {
            existing.insert(name?);
        }
    }

    let wanted: [(&str, &str); 8] = [
        ("accent_color", "TEXT NOT NULL DEFAULT ''"),
        ("custom_bg_enabled", "INTEGER NOT NULL DEFAULT 0"),
        ("custom_bg_path", "TEXT NOT NULL DEFAULT ''"),
        ("custom_bg_opacity", "INTEGER NOT NULL DEFAULT 56"),
        ("nexus_api_key", "TEXT NOT NULL DEFAULT ''"),
        ("network_mode", "TEXT NOT NULL DEFAULT 'auto'"),
        ("proxy_url", "TEXT NOT NULL DEFAULT ''"),
        ("translate_engine", "TEXT NOT NULL DEFAULT 'auto'"),
    ];

    for (name, decl) in wanted {
        if !existing.contains(name) {
            conn.execute(&format!("ALTER TABLE settings ADD COLUMN {name} {decl}"), [])?;
        }
    }
    Ok(())
}

fn map_favorite_row(r: &Row<'_>) -> Result<FavoriteEntry, rusqlite::Error> {
    let app_id_raw: i64 = r.get(3)?;
    let tags_json: String = r.get(9)?;
    Ok(FavoriteEntry {
        id: r.get(0)?,
        source: r.get(1)?,
        external_id: r.get(2)?,
        app_id: app_id_raw.max(0) as u32,
        game_name: r.get(4)?,
        title: r.get(5)?,
        author: r.get(6)?,
        preview_url: r.get(7)?,
        page_url: r.get(8)?,
        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
        note: r.get(10)?,
        remote_time_updated: r.get(11)?,
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
    })
}

fn map_game_profile_row(r: &Row<'_>) -> Result<GameProfile, rusqlite::Error> {    let app_id_raw: i64 = r.get(1)?;
    let is_builtin_raw: i64 = r.get(3)?;
    let strategy_str: String = r.get(4)?;
    let mode_str: String = r.get(7)?;
    let extract_archives_raw: i64 = r.get(8)?;
    let extract_gma_raw: i64 = r.get(9)?;
    let generate_paradox_raw: i64 = r.get(10)?;
    let exe_names_json: String = r.get(11)?;
    let file_ext_json: String = r.get(12)?;

    let exe_names: Vec<String> = serde_json::from_str(&exe_names_json).unwrap_or_default();
    let file_extensions: Vec<String> = serde_json::from_str(&file_ext_json).unwrap_or_default();

    Ok(GameProfile {
        id: r.get(0)?,
        app_id: app_id_raw.max(0) as u32,
        name: r.get(2)?,
        is_builtin: is_builtin_raw != 0,
        install_strategy: InstallStrategy::from_str(&strategy_str)
            .unwrap_or(InstallStrategy::ExtractFolder),
        mod_subpath: r.get(5)?,
        naming_template: r.get(6)?,
        install_mode: InstallMode::from_str(&mode_str).unwrap_or(InstallMode::Copy),
        extract_archives: extract_archives_raw != 0,
        extract_gma: extract_gma_raw != 0,
        generate_paradox_mod: generate_paradox_raw != 0,
        exe_names,
        file_extensions,
        notes: r.get(13)?,
        updated_at: r.get(14)?,
    })
}

fn map_app_mapping_row(r: &Row<'_>) -> Result<AppMapping, rusqlite::Error> {
    let app_id_raw: i64 = r.get(0)?;
    Ok(AppMapping {
        app_id: app_id_raw.max(0) as u32,
        game_root: r.get(1)?,
        mod_dir: r.get(2)?,
        profile_id: r.get(3)?,
        detected_by: r.get(4)?,
        updated_at: r.get(5)?,
    })
}

fn map_installed_mod_row(r: &Row<'_>) -> Result<InstalledMod, rusqlite::Error> {
    let app_id_raw: i64 = r.get(2)?;
    let local_time_updated: i64 = r.get(7)?;
    let remote_time_updated: i64 = r.get(8)?;
    let mode_str: String = r.get(10)?;
    let enabled_raw: i64 = r.get(11)?;
    let size_raw: i64 = r.get(12)?;
    let deps_json: String = r.get(13)?;
    let dependencies: Vec<String> = serde_json::from_str(&deps_json).unwrap_or_default();

    Ok(InstalledMod {
        id: r.get(0)?,
        published_file_id: r.get(1)?,
        app_id: app_id_raw.max(0) as u32,
        title: r.get(3)?,
        author: r.get(4)?,
        preview_url: r.get(5)?,
        installed_version: r.get(6)?,
        local_time_updated,
        remote_time_updated,
        update_available: remote_time_updated > local_time_updated && local_time_updated > 0,
        install_path: r.get(9)?,
        install_mode: InstallMode::from_str(&mode_str).unwrap_or(InstallMode::Copy),
        enabled: enabled_raw != 0,
        size_bytes: size_raw.max(0) as u64,
        dependencies,
        descriptor_path: r.get(14)?,
        installed_at: r.get(15)?,
    })
}

fn map_download_job_row(r: &Row<'_>) -> Result<DownloadJob, rusqlite::Error> {
    let app_id_raw: i64 = r.get(2)?;
    let file_size_raw: i64 = r.get(7)?;
    let bytes_dl_raw: i64 = r.get(8)?;
    let status_str: String = r.get(9)?;
    let path_str: String = r.get(10)?;
    let staged_path: Option<String> = r.get(14)?;
    let has_mapping_raw: i64 = r.get(17)?;

    let status = DownloadStatus::from_str(&status_str).unwrap_or(DownloadStatus::Paused);
    let awaiting_game_folder = status == DownloadStatus::Completed
        && staged_path.as_ref().is_some_and(|p| !p.trim().is_empty())
        && has_mapping_raw == 0;

    Ok(DownloadJob {
        job_id: r.get(0)?,
        published_file_id: r.get(1)?,
        app_id: app_id_raw.max(0) as u32,
        title: r.get(3)?,
        author: r.get(4)?,
        preview_url: r.get(5)?,
        file_url: r.get(6)?,
        file_size: file_size_raw.max(0) as u64,
        bytes_downloaded: bytes_dl_raw.max(0) as u64,
        speed_bps: 0,
        eta_seconds: None,
        status,
        path_used: DownloadPathKind::from_str(&path_str).unwrap_or(DownloadPathKind::Pending),
        error_message: r.get(11)?,
        dependency_of: r.get(12)?,
        time_updated: r.get(13)?,
        staged_path,
        awaiting_game_folder,
        created_at: r.get(15)?,
        updated_at: r.get(16)?,
    })
}
