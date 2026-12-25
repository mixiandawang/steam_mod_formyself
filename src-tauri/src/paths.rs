use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const PORTABLE_FLAG_NAME: &str = "portable.flag";
pub const PATHS_CONFIG_NAME: &str = "paths.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub is_portable: bool,
    pub data_location: String,
    pub exe_dir: PathBuf,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub presets_path: PathBuf,
    pub default_staging_dir: PathBuf,
    pub default_steamcmd_dir: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PathsConfig {
    data_dir: Option<String>,
}

fn read_paths_config(exe_dir: &Path) -> Option<PathBuf> {
    let raw = fs::read_to_string(exe_dir.join(PATHS_CONFIG_NAME)).ok()?;
    let parsed: PathsConfig = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let dir = parsed.data_dir?.trim().to_string();
    if dir.is_empty() {
        return None;
    }
    Some(PathBuf::from(dir))
}

pub fn default_roaming_data_dir(exe_dir: &Path, roaming_appdata: Option<&Path>) -> PathBuf {
    roaming_appdata
        .unwrap_or(exe_dir)
        .join("SWorkshopDownloader")
}

impl AppPaths {
    pub fn effective_staging_dir(&self, custom_staging_dir: &str) -> PathBuf {
        let trimmed = custom_staging_dir.trim();
        if trimmed.is_empty() {
            self.default_staging_dir.clone()
        } else {
            PathBuf::from(trimmed)
        }
    }

    pub fn effective_steamcmd_dir(&self, custom_steamcmd_dir: &str) -> PathBuf {
        let trimmed = custom_steamcmd_dir.trim();
        if trimmed.is_empty() {
            self.default_steamcmd_dir.clone()
        } else {
            PathBuf::from(trimmed)
        }
    }
}

pub fn resolve_app_paths(exe_dir: &Path, roaming_appdata: Option<&Path>) -> AppPaths {
    let portable_flag = exe_dir.join(PORTABLE_FLAG_NAME).exists();
    let custom_dir = read_paths_config(exe_dir);

    let (data_dir, data_location) = if let Some(dir) = custom_dir {
        (dir, "custom".to_string())
    } else if portable_flag {
        (exe_dir.join("data"), "portable".to_string())
    } else {
        (
            default_roaming_data_dir(exe_dir, roaming_appdata),
            "roaming".to_string(),
        )
    };

    AppPaths {
        is_portable: data_location == "portable",
        data_location,
        exe_dir: exe_dir.to_path_buf(),
        db_path: data_dir.join("sworkshop.db"),
        presets_path: data_dir.join("presets.json"),
        default_staging_dir: data_dir.join("staging"),
        default_steamcmd_dir: data_dir.join("steamcmd"),
        data_dir,
    }
}

/// Switch where the app keeps its data (database, presets, default staging and SteamCMD).
/// `mode` accepts "portable" (next to the exe), "roaming" (default %APPDATA% location) or "custom".
/// The change only takes effect after the app restarts.
pub fn save_data_location(
    exe_dir: &Path,
    mode: &str,
    custom_path: Option<&str>,
    roaming_appdata: Option<&Path>,
) -> Result<PathBuf, AppError> {
    let flag_path = exe_dir.join(PORTABLE_FLAG_NAME);
    let config_path = exe_dir.join(PATHS_CONFIG_NAME);

    match mode {
        "portable" => {
            let target = exe_dir.join("data");
            validate_writable_dir(&target)?;
            fs::write(&flag_path, b"portable")?;
            remove_if_exists(&config_path)?;
            Ok(target)
        }
        "roaming" => {
            remove_if_exists(&flag_path)?;
            remove_if_exists(&config_path)?;
            Ok(default_roaming_data_dir(exe_dir, roaming_appdata))
        }
        "custom" => {
            let raw = custom_path.unwrap_or("").trim();
            if raw.is_empty() {
                return Err(AppError::InvalidInput(
                    "Custom data directory path cannot be empty".into(),
                ));
            }
            let target = PathBuf::from(raw);
            validate_writable_dir(&target)?;
            let payload = PathsConfig {
                data_dir: Some(target.to_string_lossy().into_owned()),
            };
            fs::write(&config_path, serde_json::to_vec_pretty(&payload)?)?;
            remove_if_exists(&flag_path)?;
            Ok(target)
        }
        other => Err(AppError::InvalidInput(format!(
            "Unsupported data location mode: {other}"
        ))),
    }
}

fn remove_if_exists(path: &Path) -> Result<(), AppError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(AppError::Io(e)),
    }
}

pub fn resolve_runtime_paths() -> Result<AppPaths, AppError> {
    let exe_path = std::env::current_exe()?;
    let exe_dir = exe_path
        .parent()
        .ok_or_else(|| AppError::Internal("Unable to resolve executable directory".into()))?;

    let roaming_appdata = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|v| !v.is_empty())
                .map(|p| PathBuf::from(p).join("AppData").join("Roaming"))
        });

    Ok(resolve_app_paths(exe_dir, roaming_appdata.as_deref()))
}

pub fn ensure_app_dirs(paths: &AppPaths) -> Result<(), AppError> {
    fs::create_dir_all(&paths.data_dir)?;
    fs::create_dir_all(&paths.default_staging_dir)?;
    fs::create_dir_all(&paths.default_steamcmd_dir)?;
    Ok(())
}

pub fn validate_writable_dir(dir: &Path) -> Result<(), AppError> {
    if dir.as_os_str().is_empty() {
        return Err(AppError::InvalidInput("Directory path cannot be empty".into()));
    }

    fs::create_dir_all(dir).map_err(|e| {
        AppError::InvalidInput(format!(
            "Cannot create directory '{}': {}",
            dir.display(),
            e
        ))
    })?;

    if !dir.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "Path '{}' is not a directory",
            dir.display()
        )));
    }

    let probe_path = dir.join(format!(".sworkshop_write_probe_{}.tmp", uuid::Uuid::new_v4()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe_path)
        .map_err(|e| {
            AppError::InvalidInput(format!(
                "Directory '{}' is not writable: {}",
                dir.display(),
                e
            ))
        })?;
    file.write_all(b"probe").map_err(|e| {
        let _ = fs::remove_file(&probe_path);
        AppError::InvalidInput(format!(
            "Failed writing probe in '{}': {}",
            dir.display(),
            e
        ))
    })?;
    drop(file);
    let _ = fs::remove_file(&probe_path);

    Ok(())
}
