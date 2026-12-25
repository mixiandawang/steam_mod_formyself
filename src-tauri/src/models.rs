use crate::paths::AppPaths;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::str::FromStr;

pub fn now_unix_secs() -> i64 {
    Utc::now().timestamp()
}

pub fn now_unix_millis() -> i64 {
    Utc::now().timestamp_millis()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    En,
    Vi,
    Zh,
}

impl Language {
    pub fn as_str(&self) -> &'static str {
        match self {
            Language::En => "en",
            Language::Vi => "vi",
            Language::Zh => "zh",
        }
    }
}

impl Default for Language {
    fn default() -> Self {
        Language::En
    }
}

impl FromStr for Language {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "en" => Ok(Language::En),
            "vi" => Ok(Language::Vi),
            "zh" => Ok(Language::Zh),
            other => Err(format!("Unsupported language: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    Anonymous,
    Account,
}

impl AuthMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            AuthMode::Anonymous => "anonymous",
            AuthMode::Account => "account",
        }
    }
}

impl Default for AuthMode {
    fn default() -> Self {
        AuthMode::Anonymous
    }
}

impl FromStr for AuthMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "anonymous" => Ok(AuthMode::Anonymous),
            "account" => Ok(AuthMode::Account),
            other => Err(format!("Unsupported auth mode: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallMode {
    Copy,
    Move,
    Hardlink,
    Junction,
}

impl InstallMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            InstallMode::Copy => "copy",
            InstallMode::Move => "move",
            InstallMode::Hardlink => "hardlink",
            InstallMode::Junction => "junction",
        }
    }
}

impl Default for InstallMode {
    fn default() -> Self {
        InstallMode::Copy
    }
}

impl FromStr for InstallMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "copy" => Ok(InstallMode::Copy),
            "move" => Ok(InstallMode::Move),
            "hardlink" => Ok(InstallMode::Hardlink),
            "junction" => Ok(InstallMode::Junction),
            other => Err(format!("Unsupported install mode: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallStrategy {
    ExtractFolder,
    GmaExtract,
    VpkCopy,
    ParadoxMod,
    SingleFile,
    ArmaAtMod,
}

impl InstallStrategy {
    pub fn as_str(&self) -> &'static str {
        match self {
            InstallStrategy::ExtractFolder => "extract_folder",
            InstallStrategy::GmaExtract => "gma_extract",
            InstallStrategy::VpkCopy => "vpk_copy",
            InstallStrategy::ParadoxMod => "paradox_mod",
            InstallStrategy::SingleFile => "single_file",
            InstallStrategy::ArmaAtMod => "arma_at_mod",
        }
    }
}

impl Default for InstallStrategy {
    fn default() -> Self {
        InstallStrategy::ExtractFolder
    }
}

impl FromStr for InstallStrategy {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "extract_folder" => Ok(InstallStrategy::ExtractFolder),
            "gma_extract" => Ok(InstallStrategy::GmaExtract),
            "vpk_copy" => Ok(InstallStrategy::VpkCopy),
            "paradox_mod" => Ok(InstallStrategy::ParadoxMod),
            "single_file" => Ok(InstallStrategy::SingleFile),
            "arma_at_mod" => Ok(InstallStrategy::ArmaAtMod),
            other => Err(format!("Unsupported install strategy: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    Queued,
    Resolving,
    Downloading,
    Paused,
    Installing,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            DownloadStatus::Queued => "queued",
            DownloadStatus::Resolving => "resolving",
            DownloadStatus::Downloading => "downloading",
            DownloadStatus::Paused => "paused",
            DownloadStatus::Installing => "installing",
            DownloadStatus::Completed => "completed",
            DownloadStatus::Failed => "failed",
            DownloadStatus::Cancelled => "cancelled",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self,
            DownloadStatus::Resolving | DownloadStatus::Downloading | DownloadStatus::Installing
        )
    }
}

impl FromStr for DownloadStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "queued" => Ok(DownloadStatus::Queued),
            "resolving" => Ok(DownloadStatus::Resolving),
            "downloading" => Ok(DownloadStatus::Downloading),
            "paused" => Ok(DownloadStatus::Paused),
            "installing" => Ok(DownloadStatus::Installing),
            "completed" => Ok(DownloadStatus::Completed),
            "failed" => Ok(DownloadStatus::Failed),
            "cancelled" => Ok(DownloadStatus::Cancelled),
            other => Err(format!("Unsupported download status: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadPathKind {
    Pending,
    HttpFastPath,
    Steamcmd,
}

impl DownloadPathKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DownloadPathKind::Pending => "pending",
            DownloadPathKind::HttpFastPath => "http_fast_path",
            DownloadPathKind::Steamcmd => "steamcmd",
        }
    }
}

impl Default for DownloadPathKind {
    fn default() -> Self {
        DownloadPathKind::Pending
    }
}

impl FromStr for DownloadPathKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pending" => Ok(DownloadPathKind::Pending),
            "http_fast_path" => Ok(DownloadPathKind::HttpFastPath),
            "steamcmd" => Ok(DownloadPathKind::Steamcmd),
            other => Err(format!("Unsupported download path kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthPromptType {
    Password,
    SteamGuardEmail,
    SteamGuardTotp,
    SteamGuardMobileConfirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkshopSort {
    Trend,
    Mostrecent,
    Toprated,
    Mostsubscribed,
}

impl WorkshopSort {
    pub fn as_str(&self) -> &'static str {
        match self {
            WorkshopSort::Trend => "trend",
            WorkshopSort::Mostrecent => "mostrecent",
            WorkshopSort::Toprated => "toprated",
            WorkshopSort::Mostsubscribed => "mostsubscribed",
        }
    }
}

impl Default for WorkshopSort {
    fn default() -> Self {
        WorkshopSort::Trend
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
    Cmd,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteEntry {
    pub id: String,
    pub source: String,
    pub external_id: String,
    pub app_id: u32,
    pub game_name: String,
    pub title: String,
    pub author: String,
    pub preview_url: String,
    pub page_url: String,
    pub tags: Vec<String>,
    pub note: String,
    pub remote_time_updated: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewFavoritePayload {
    pub source: String,
    pub external_id: String,
    #[serde(default)]
    pub app_id: u32,
    #[serde(default)]
    pub game_name: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub preview_url: String,
    #[serde(default)]
    pub page_url: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub remote_time_updated: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub is_portable: bool,
    pub data_location: String,
    pub exe_dir: String,
    pub data_dir: String,
    pub db_path: String,
    pub presets_path: String,
}

impl AppInfo {
    pub fn from_paths(version: &str, paths: &AppPaths) -> Self {
        Self {
            version: version.to_string(),
            is_portable: paths.is_portable,
            data_location: paths.data_location.clone(),
            exe_dir: paths.exe_dir.to_string_lossy().into_owned(),
            data_dir: paths.data_dir.to_string_lossy().into_owned(),
            db_path: paths.db_path.to_string_lossy().into_owned(),
            presets_path: paths.presets_path.to_string_lossy().into_owned(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub staging_dir: String,
    pub steamcmd_dir: String,
    pub effective_staging_dir: String,
    pub effective_steamcmd_dir: String,
    pub is_portable: bool,
    pub data_dir: String,
    pub concurrency: u32,
    pub language: Language,
    pub clipboard_watch: bool,
    pub auth_mode: AuthMode,
    pub steam_username: String,
    pub steam_web_api_key: String,
    pub nexus_api_key: String,
    /// Request routing: "auto" (system proxy), "direct" (bypass proxy) or "manual".
    pub network_mode: String,
    pub proxy_url: String,
    /// Machine translation backend: auto | mymemory | google | off
    pub translate_engine: String,
    pub accent_color: String,
    pub custom_bg_enabled: bool,
    pub custom_bg_path: String,
    pub custom_bg_opacity: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettingsPayload {
    pub staging_dir: String,
    pub steamcmd_dir: String,
    pub concurrency: u32,
    pub language: Language,
    pub clipboard_watch: bool,
    pub auth_mode: AuthMode,
    pub steam_username: String,
    pub steam_web_api_key: String,
    #[serde(default)]
    pub nexus_api_key: String,
    #[serde(default)]
    pub network_mode: String,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub translate_engine: String,
    #[serde(default)]
    pub accent_color: String,
    #[serde(default)]
    pub custom_bg_enabled: bool,
    #[serde(default)]
    pub custom_bg_path: String,
    #[serde(default = "default_bg_opacity")]
    pub custom_bg_opacity: u32,
}

pub fn default_bg_opacity() -> u32 {
    56
}

impl Default for UpdateSettingsPayload {
    fn default() -> Self {
        Self {
            staging_dir: String::new(),
            steamcmd_dir: String::new(),
            concurrency: 3,
            language: Language::En,
            clipboard_watch: false,
            auth_mode: AuthMode::Anonymous,
            steam_username: String::new(),
            steam_web_api_key: String::new(),
            nexus_api_key: String::new(),
            network_mode: "auto".into(),
            proxy_url: String::new(),
            translate_engine: "auto".into(),
            accent_color: String::new(),
            custom_bg_enabled: false,
            custom_bg_path: String::new(),
            custom_bg_opacity: default_bg_opacity(),
        }
    }
}

impl UpdateSettingsPayload {
    pub fn to_app_settings(&self, paths: &AppPaths) -> AppSettings {
        let effective_staging = paths.effective_staging_dir(&self.staging_dir);
        let effective_steamcmd = paths.effective_steamcmd_dir(&self.steamcmd_dir);
        AppSettings {
            staging_dir: self.staging_dir.clone(),
            steamcmd_dir: self.steamcmd_dir.clone(),
            effective_staging_dir: effective_staging.to_string_lossy().into_owned(),
            effective_steamcmd_dir: effective_steamcmd.to_string_lossy().into_owned(),
            is_portable: paths.is_portable,
            data_dir: paths.data_dir.to_string_lossy().into_owned(),
            concurrency: self.concurrency,
            language: self.language,
            clipboard_watch: self.clipboard_watch,
            auth_mode: self.auth_mode,
            steam_username: self.steam_username.clone(),
            steam_web_api_key: self.steam_web_api_key.clone(),
            nexus_api_key: self.nexus_api_key.clone(),
            network_mode: if self.network_mode.trim().is_empty() {
                "auto".into()
            } else {
                self.network_mode.trim().to_ascii_lowercase()
            },
            proxy_url: self.proxy_url.trim().to_string(),
            translate_engine: if self.translate_engine.trim().is_empty() {
                "auto".into()
            } else {
                self.translate_engine.trim().to_ascii_lowercase()
            },
            accent_color: self.accent_color.clone(),
            custom_bg_enabled: self.custom_bg_enabled,
            custom_bg_path: self.custom_bg_path.clone(),
            custom_bg_opacity: self.custom_bg_opacity.min(100),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamCmdStatus {
    pub installed: bool,
    pub exe_path: String,
    pub bootstrapped: bool,
    pub active_process: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameProfile {
    pub id: String,
    pub app_id: u32,
    pub name: String,
    pub is_builtin: bool,
    pub install_strategy: InstallStrategy,
    pub mod_subpath: String,
    pub naming_template: String,
    pub install_mode: InstallMode,
    pub extract_archives: bool,
    pub extract_gma: bool,
    pub generate_paradox_mod: bool,
    pub exe_names: Vec<String>,
    pub file_extensions: Vec<String>,
    pub notes: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppMapping {
    pub app_id: u32,
    pub game_root: String,
    pub mod_dir: String,
    pub profile_id: String,
    pub detected_by: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopItemDetails {
    pub published_file_id: String,
    pub app_id: u32,
    pub title: String,
    pub author: String,
    pub description: String,
    pub preview_url: String,
    /// Extra screenshots from the Workshop page (QueryFiles `previews`).
    pub preview_urls: Vec<String>,
    pub file_url: Option<String>,
    pub file_size: u64,
    pub time_updated: i64,
    pub subscriptions: u64,
    pub tags: Vec<String>,
    pub children: Vec<String>,
    pub is_collection: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyNode {
    pub published_file_id: String,
    pub title: String,
    pub app_id: u32,
    pub file_size: u64,
    pub file_url: Option<String>,
    pub preview_url: String,
    pub already_installed: bool,
    pub children: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedWorkshopBatch {
    pub root_items: Vec<WorkshopItemDetails>,
    pub all_items: Vec<DependencyNode>,
    pub collection_title: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnqueueItemRequest {
    pub published_file_id: String,
    pub app_id: u32,
    pub title: String,
    pub author: String,
    pub preview_url: String,
    pub file_url: Option<String>,
    pub file_size: u64,
    pub time_updated: i64,
    pub dependency_of: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopBrowseQuery {
    pub app_id: u32,
    pub search_text: String,
    pub sort: WorkshopSort,
    pub page: u32,
    pub required_tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameSearchHit {
    pub app_id: u32,
    pub name: String,
}

/// A mod discovered on a third-party source (Thunderstore / GitHub / Nexus).
/// Favorites are stored cross-source, so every source normalises into this shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceItem {
    pub source: String,
    pub external_id: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub game_name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub preview_url: String,
    #[serde(default)]
    pub page_url: String,
    #[serde(default)]
    pub download_url: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub downloads: i64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThunderstoreCommunity {
    pub identifier: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NexusGame {
    pub domain: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThunderstoreInstallResult {
    pub target_dir: String,
    pub archive_path: String,
    pub files: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkAutofixEvent {
    pub attempt: u32,
    pub target_streak: u32,
    pub streak: u32,
    pub route: String,
    pub ok: bool,
    /// "stable" | "usable" | "down"
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkAutofixReport {
    pub success: bool,
    pub attempts: u32,
    pub streak: u32,
    pub route: String,
    /// True when the working route differs from the previously saved one.
    pub switched: bool,
    /// "stable" | "usable" | "down"; "usable" means core endpoints work but the
    /// Steam community site is unreachable.
    pub level: String,
    pub detail: String,
}

/// Built-in install template for a mod loader (BepInEx / MelonLoader / UE4SS).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoaderTemplate {
    pub id: String,
    pub name: String,
    pub mod_subpath: String,
    pub naming_template: String,
    pub extract_archives: bool,
    pub install_mode: String,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenericDownloadEvent {    pub task_id: String,
    pub bytes_downloaded: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub connections: u32,
    pub status: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenericDownloadResult {
    pub task_id: String,
    pub path: String,
    pub bytes: u64,
    pub total_bytes: u64,
    pub connections: u32,
    pub ranged: bool,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamLibraryGame {
    pub app_id: u32,
    pub name: String,
    pub library_path: String,
    pub install_dir: String,
    pub workshop_dir: String,
    pub mod_count: usize,
    pub has_acf: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkProbe {
    pub target: String,
    pub url: String,
    pub ok: bool,
    pub status: u16,
    pub elapsed_ms: u64,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDiagnostics {
    pub mode: String,
    pub proxy_url: String,
    pub system_proxy: String,
    /// Local proxy ports that are actually listening (Clash / v2rayN / Steam++).
    #[serde(default)]
    pub local_proxy_ports: Vec<u16>,
    /// True when the hosts file redirects Steam-related domains to localhost (Steam++).
    pub steam_hosts_override: bool,
    pub hosts_entries: Vec<String>,
    /// Machine-readable hint the UI localises: steampp_inactive | steampp_bypassed | steampp_active | ok | failing
    pub hint_code: String,
    pub probes: Vec<NetworkProbe>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopBrowseResult {
    pub items: Vec<WorkshopItemDetails>,
    pub page: u32,
    pub has_next_page: bool,
    pub used_api_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadJob {
    pub job_id: String,
    pub published_file_id: String,
    pub app_id: u32,
    pub title: String,
    pub author: String,
    pub preview_url: String,
    pub file_url: Option<String>,
    pub file_size: u64,
    pub bytes_downloaded: u64,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub status: DownloadStatus,
    pub path_used: DownloadPathKind,
    pub error_message: Option<String>,
    pub dependency_of: Option<String>,
    pub time_updated: i64,
    pub staged_path: Option<String>,
    pub awaiting_game_folder: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledMod {
    pub id: String,
    pub published_file_id: String,
    pub app_id: u32,
    pub title: String,
    pub author: String,
    pub preview_url: String,
    pub installed_version: i64,
    pub local_time_updated: i64,
    pub remote_time_updated: i64,
    pub update_available: bool,
    pub install_path: String,
    pub install_mode: InstallMode,
    pub enabled: bool,
    pub size_bytes: u64,
    pub dependencies: Vec<String>,
    pub descriptor_path: Option<String>,
    pub installed_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanCandidate {
    pub app_id: Option<u32>,
    pub game_root: String,
    pub suggested_mod_dir: String,
    pub matched_profile_id: Option<String>,
    pub matched_profile_name: Option<String>,
    pub detected_by: String,
    pub evidence_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModUpdateCheckResult {
    pub app_id: u32,
    pub checked_count: usize,
    pub updates_available: Vec<InstalledMod>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanInstalledModsResult {
    pub scanned_games: usize,
    pub discovered_count: usize,
    pub imported_count: usize,
    pub already_tracked_count: usize,
    pub imported_mods: Vec<InstalledMod>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModlistEntry {
    pub published_file_id: String,
    pub title: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModlistExport {
    pub schema_version: u32,
    pub app_id: u32,
    pub exported_at: i64,
    pub mods: Vec<ModlistEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportModlistResult {
    pub app_id: u32,
    pub total_in_list: usize,
    pub enqueued_jobs: Vec<DownloadJob>,
    pub synced_states: usize,
    pub skipped_already_installed: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPresetsResult {
    pub imported_count: usize,
    pub inserted_count: usize,
    pub updated_count: usize,
    pub total_profiles: usize,
}

// --- Frontend Event Payloads ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueUpdatedEvent {
    pub jobs: Vec<DownloadJob>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressEvent {
    pub job_id: String,
    pub bytes_downloaded: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub status: DownloadStatus,
    pub path_used: DownloadPathKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamCmdLogEvent {
    pub timestamp: i64,
    pub level: LogLevel,
    pub line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamAuthPromptEvent {
    pub request_id: String,
    pub prompt_type: AuthPromptType,
    pub username: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardWorkshopDetectedEvent {
    pub raw_url: String,
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModLibraryUpdatedEvent {
    pub app_id: u32,
}
