//! Discovers local Steam libraries so users do not have to hunt for game folders.
//!
//! Steam stores every library in `libraryfolders.vdf` and marks Workshop usage with
//! `steamapps/workshop/appworkshop_<AppID>.acf` plus a `workshop/content/<AppID>` folder.

use crate::error::AppError;
use crate::models::SteamLibraryGame;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_LIBRARIES: usize = 12;

/// Steam stores `d:/recreation/Steam` in the VDF while the user's own mappings use
/// `D:\...`; unify the drive letter so the UI never shows both spellings.
pub fn normalize_drive_letter(path: &str) -> String {
    let mut chars: Vec<char> = path.chars().collect();
    if chars.len() >= 2 && chars[1] == ':' && chars[0].is_ascii_lowercase() {
        chars[0] = chars[0].to_ascii_uppercase();
    }
    chars.into_iter().collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamDiscovery {
    pub steam_root: String,
    pub libraries: Vec<String>,
    pub games: Vec<SteamLibraryGame>,
}

/// Reads `HKCU\Software\Valve\Steam\SteamPath`, then falls back to well-known folders.
fn detect_steam_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Valve\\Steam") {
            if let Ok(path) = key.get_value::<String, _>("SteamPath") {
                let candidate = PathBuf::from(path.replace('/', "\\"));
                if candidate.join("steamapps").is_dir() {
                    return Some(candidate);
                }
            }
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    for drive in ["C", "D", "E", "F"] {
        candidates.push(PathBuf::from(format!("{drive}:\\Program Files (x86)\\Steam")));
        candidates.push(PathBuf::from(format!("{drive}:\\Program Files\\Steam")));
        candidates.push(PathBuf::from(format!("{drive}:\\Steam")));
        candidates.push(PathBuf::from(format!("{drive}:\\SteamLibrary")));
    }
    candidates
        .into_iter()
        .find(|candidate| candidate.join("steamapps").is_dir())
}

/// Extracts every quoted string that looks like a Windows/Unix path from VDF text.
fn extract_paths(vdf: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in vdf.lines() {
        let quoted: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
        for value in quoted {
            let trimmed = value.trim();
            let looks_like_path = (trimmed.len() > 2
                && (trimmed.contains(":\\") || trimmed.starts_with('/')))
                || trimmed.ends_with("\\Steam")
                || trimmed.ends_with("/Steam");
            if looks_like_path && !paths.iter().any(|existing| existing == trimmed) {
                paths.push(trimmed.to_string());
            }
        }
    }
    paths
}

fn collect_libraries(steam_root: &Path) -> Vec<PathBuf> {
    let mut libraries = vec![steam_root.to_path_buf()];
    let vdf_path = steam_root.join("steamapps").join("libraryfolders.vdf");
    if let Ok(content) = std::fs::read_to_string(&vdf_path) {
        for raw in extract_paths(&content) {
            let candidate = PathBuf::from(raw.replace("\\\\", "\\"));
            if candidate.join("steamapps").is_dir()
                && !libraries.iter().any(|existing| existing == &candidate)
            {
                libraries.push(candidate);
            }
        }
    }
    libraries.truncate(MAX_LIBRARIES);
    libraries
}

/// Reads one quoted value (e.g. `"name"`, `"installdir"`) from an ACF manifest.
fn read_acf_value(acf_path: &Path, key: &str) -> Option<String> {
    let content = std::fs::read_to_string(acf_path).ok()?;
    for line in content.lines() {
        let parts: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
        if parts.len() >= 2 && parts[0].eq_ignore_ascii_case(key) {
            let value = parts[1].trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// `steamapps/appmanifest_<AppID>.acf` knows the real folder name under `steamapps/common`.
fn resolve_install_dir(steamapps: &Path, app_id: u32) -> Option<String> {
    let manifest = steamapps.join(format!("appmanifest_{app_id}.acf"));
    let install_dir = read_acf_value(&manifest, "installdir")?;
    let path = steamapps.join("common").join(install_dir);
    if path.is_dir() {
        Some(path.to_string_lossy().into_owned())
    } else {
        None
    }
}

fn game_name(steamapps: &Path, workshop_dir_app_id: u32, workshop_acf: &Path) -> Option<String> {
    let manifest = steamapps.join(format!("appmanifest_{workshop_dir_app_id}.acf"));
    read_acf_value(&manifest, "name").or_else(|| read_acf_value(workshop_acf, "name"))
}

fn count_subdirs(path: &Path) -> usize {
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.path().is_dir())
                .count()
        })
        .unwrap_or(0)
}

fn scan_library(library: &Path, games: &mut BTreeMap<u32, SteamLibraryGame>) {
    let steamapps = library.join("steamapps");
    let workshop = steamapps.join("workshop");
    let content = workshop.join("content");

    // Workshop content folders tell us which games actually have downloaded mods.
    if let Ok(entries) = std::fs::read_dir(&content) {
        for entry in entries.filter_map(Result::ok) {
            let Ok(app_id) = entry.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            let mod_count = count_subdirs(&entry.path());
            let acf = workshop.join(format!("appworkshop_{app_id}.acf"));
            let has_acf = acf.is_file();
            let acf_name = game_name(&steamapps, app_id, &acf);
            let install_dir = resolve_install_dir(&steamapps, app_id).unwrap_or_default();

            games
                .entry(app_id)
                .and_modify(|existing| {
                    if mod_count > existing.mod_count {
                        existing.mod_count = mod_count;
                        existing.workshop_dir = entry.path().to_string_lossy().into_owned();
                    }
                    existing.has_acf = existing.has_acf || has_acf;
                    if existing.install_dir.is_empty() {
                        existing.install_dir = install_dir.clone();
                    }
                })
                .or_insert(SteamLibraryGame {
                    app_id,
                    name: acf_name.clone().unwrap_or_default(),
                    library_path: library.to_string_lossy().into_owned(),
                    install_dir,
                    workshop_dir: entry.path().to_string_lossy().into_owned(),
                    mod_count,
                    has_acf,
                });
        }
    }

    // appworkshop_*.acf may exist without content folders (subscribed but not downloaded).
    if let Ok(entries) = std::fs::read_dir(&workshop) {
        for entry in entries.filter_map(Result::ok) {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let Some(rest) = file_name.strip_prefix("appworkshop_") else {
                continue;
            };
            let Some(id_part) = rest.strip_suffix(".acf") else {
                continue;
            };
            let Ok(app_id) = id_part.parse::<u32>() else {
                continue;
            };
            let acf_name = game_name(&steamapps, app_id, &entry.path());
            let install_dir = resolve_install_dir(&steamapps, app_id).unwrap_or_default();
            games
                .entry(app_id)
                .and_modify(|existing| {
                    existing.has_acf = true;
                    if existing.name.is_empty() {
                        if let Some(name) = acf_name.clone() {
                            existing.name = name;
                        }
                    }
                    if existing.install_dir.is_empty() {
                        existing.install_dir = install_dir.clone();
                    }
                })
                .or_insert(SteamLibraryGame {
                    app_id,
                    name: acf_name.unwrap_or_default(),
                    library_path: library.to_string_lossy().into_owned(),
                    install_dir,
                    workshop_dir: content.join(app_id.to_string()).to_string_lossy().into_owned(),
                    mod_count: 0,
                    has_acf: true,
                });
        }
    }

    // Installed games that never used the Workshop (or have no subscription yet only
    // exist as appmanifest_<AppID>.acf), so they must be collected separately or they
    // never show up in the discovery list.
    if let Ok(entries) = std::fs::read_dir(&steamapps) {
        for entry in entries.filter_map(Result::ok) {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let Some(rest) = file_name.strip_prefix("appmanifest_") else {
                continue;
            };
            let Some(id_part) = rest.strip_suffix(".acf") else {
                continue;
            };
            let Ok(app_id) = id_part.parse::<u32>() else {
                continue;
            };
            // 228980 is the shared Steamworks redistributable, not a game.
            if app_id == 228980 {
                continue;
            }
            let Some(install_dir) = resolve_install_dir(&steamapps, app_id) else {
                continue;
            };
            let name = read_acf_value(&entry.path(), "name").unwrap_or_default();
            games
                .entry(app_id)
                .and_modify(|existing| {
                    if existing.name.is_empty() {
                        existing.name = name.clone();
                    }
                    if existing.install_dir.is_empty() {
                        existing.install_dir = install_dir.clone();
                    }
                })
                .or_insert(SteamLibraryGame {
                    app_id,
                    name,
                    library_path: library.to_string_lossy().into_owned(),
                    install_dir,
                    workshop_dir: content.join(app_id.to_string()).to_string_lossy().into_owned(),
                    mod_count: 0,
                    has_acf: false,
                });
        }
    }

    // Game install folders (steamapps/common/<Game Name>) help us prefill the game root.
    if let Ok(entries) = std::fs::read_dir(steamapps.join("common")) {
        for entry in entries.filter_map(Result::ok) {
            if !entry.path().is_dir() {
                continue;
            }
            let dir_name = entry.file_name().to_string_lossy().into_owned();
            for game in games.values_mut() {
                if game.install_dir.is_empty() && !game.name.is_empty() && game.name == dir_name {
                    game.install_dir = entry.path().to_string_lossy().into_owned();
                }
            }
        }
    }
}

pub fn discover() -> Result<SteamDiscovery, AppError> {
    let Some(steam_root) = detect_steam_root() else {
        return Ok(SteamDiscovery {
            steam_root: String::new(),
            libraries: Vec::new(),
            games: Vec::new(),
        });
    };

    let libraries = collect_libraries(&steam_root);
    let mut games: BTreeMap<u32, SteamLibraryGame> = BTreeMap::new();
    for library in &libraries {
        scan_library(library, &mut games);
    }

    let mut ordered: Vec<SteamLibraryGame> = games.into_values().collect();
    for game in ordered.iter_mut() {
        game.library_path = normalize_drive_letter(&game.library_path);
        game.install_dir = normalize_drive_letter(&game.install_dir);
        game.workshop_dir = normalize_drive_letter(&game.workshop_dir);
    }
    ordered.sort_by(|a, b| {
        b.mod_count
            .cmp(&a.mod_count)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    crate::logger::info(
        "steam-lib",
        &format!(
            "discovered {} library path(s), {} workshop game(s) via {}",
            libraries.len(),
            ordered.len(),
            steam_root.display()
        ),
    );

    Ok(SteamDiscovery {
        steam_root: steam_root.to_string_lossy().into_owned(),
        libraries: libraries
            .into_iter()
            .map(|path| normalize_drive_letter(&path.to_string_lossy()))
            .collect(),
        games: ordered,
    })
}
