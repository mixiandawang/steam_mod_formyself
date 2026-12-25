use crate::error::AppError;
use crate::models::{GameProfile, ScanCandidate};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::{DirEntry, WalkDir};

const SKIP_DIR_NAMES: &[&str] = &[
    "windows",
    "$recycle.bin",
    "system volume information",
    "node_modules",
    ".git",
];

const INI_FILENAMES: &[&str] = &[
    "steam_emu.ini",
    "flt.ini",
    "tenoke.ini",
    "codex.ini",
    "rune.ini",
];

/// Executables that never represent a game folder. An unpacked game usually ships
/// without steam_appid.txt or a crack ini, so the exe itself is the only evidence —
/// but crash handlers and installers must not be reported as games.
const IGNORED_EXE_STEMS: &[&str] = &[
    "unitycrashhandler",
    "crashhandler",
    "crashreport",
    "createdump",
    "unins000",
    "uninstall",
    "unins",
    "vcredist",
    "dxsetup",
    "dxwebsetup",
    "ue4prereqsetup",
    "prereqsetup",
    "setup",
    "install",
];

#[derive(Debug, Clone)]
struct CandidateRecord {
    priority: u8,
    candidate: ScanCandidate,
}

fn should_skip_dir(entry: &DirEntry) -> bool {
    if !entry.file_type().is_dir() {
        return false;
    }
    if entry.depth() == 0 {
        return false;
    }
    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
    SKIP_DIR_NAMES.iter().any(|skip| name == *skip)
}

fn is_game_executable(file_name: &str) -> bool {
    let Some(stem) = file_name.strip_suffix(".exe") else {
        return false;
    };
    !IGNORED_EXE_STEMS.iter().any(|bad| stem.contains(bad))
}

pub fn scan_cracked_games(
    root_dir: &Path,
    max_depth: usize,
    profiles: &[GameProfile],
) -> Result<Vec<ScanCandidate>, AppError> {
    if !root_dir.exists() {
        return Err(AppError::NotFound(format!(
            "Scan directory does not exist: '{}'",
            root_dir.display()
        )));
    }
    if !root_dir.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "Scan path is not a directory: '{}'",
            root_dir.display()
        )));
    }

    let depth = max_depth.clamp(1, 16);
    let mut exe_map: HashMap<String, &GameProfile> = HashMap::new();
    for profile in profiles {
        for exe in &profile.exe_names {
            let key = exe.trim().to_ascii_lowercase();
            if !key.is_empty() {
                exe_map.entry(key).or_insert(profile);
            }
        }
    }

    let mut by_root: HashMap<String, CandidateRecord> = HashMap::new();

    let walker = WalkDir::new(root_dir)
        .max_depth(depth)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !should_skip_dir(e));

    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().to_ascii_lowercase();

        if file_name == "steam_appid.txt" {
            if let Some(app_id) = parse_steam_appid_txt(path) {
                let (game_root, detected_by) = resolve_root_and_tag_for_appid_txt(path);
                record_candidate(
                    &mut by_root,
                    3,
                    Some(app_id),
                    &game_root,
                    detected_by,
                    path,
                    profiles,
                );
            }
            continue;
        }

        if INI_FILENAMES.iter().any(|ini| file_name == *ini) {
            if let Some(app_id) = parse_crack_ini_appid(path) {
                let game_root = resolve_root_for_crack_file(path);
                let detected_by = entry.file_name().to_string_lossy().into_owned();
                record_candidate(
                    &mut by_root,
                    2,
                    Some(app_id),
                    &game_root,
                    &detected_by,
                    path,
                    profiles,
                );
            }
            continue;
        }

        if let Some(profile) = exe_map.get(&file_name) {
            if let Some(game_root) = path.parent() {
                let detected_by = format!("exe:{}", entry.file_name().to_string_lossy());
                record_candidate(
                    &mut by_root,
                    1,
                    Some(profile.app_id),
                    game_root,
                    &detected_by,
                    path,
                    profiles,
                );
            }
            continue;
        }

        // Fallback: unpacked games rarely carry a steam_appid.txt or a crack ini, so a
        // plausible main executable is enough to offer the folder. The user still has
        // to pick a profile before a mapping is saved.
        if is_game_executable(&file_name) {
            if let Some(game_root) = path.parent() {
                let detected_by = format!("exe:{}", entry.file_name().to_string_lossy());
                record_candidate(&mut by_root, 0, None, game_root, &detected_by, path, profiles);
            }
        }
    }

    let mut results: Vec<ScanCandidate> = by_root.into_values().map(|r| r.candidate).collect();
    results.sort_by(|a, b| a.game_root.cmp(&b.game_root));
    Ok(results)
}

fn resolve_root_and_tag_for_appid_txt(path: &Path) -> (PathBuf, &'static str) {
    if let Some(parent) = path.parent() {
        let is_steam_settings = parent
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("steam_settings"));
        if is_steam_settings {
            if let Some(grandparent) = parent.parent() {
                return (grandparent.to_path_buf(), "steam_settings/steam_appid.txt");
            }
        }
        return (parent.to_path_buf(), "steam_appid.txt");
    }
    (PathBuf::new(), "steam_appid.txt")
}

fn resolve_root_for_crack_file(path: &Path) -> PathBuf {
    if let Some(parent) = path.parent() {
        let is_steam_settings = parent
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("steam_settings"));
        if is_steam_settings {
            if let Some(grandparent) = parent.parent() {
                return grandparent.to_path_buf();
            }
        }
        return parent.to_path_buf();
    }
    PathBuf::new()
}

fn record_candidate(
    by_root: &mut HashMap<String, CandidateRecord>,
    priority: u8,
    app_id: Option<u32>,
    game_root: &Path,
    detected_by: &str,
    evidence_path: &Path,
    profiles: &[GameProfile],
) {
    if game_root.as_os_str().is_empty() {
        return;
    }

    let root_key = game_root.to_string_lossy().to_ascii_lowercase();
    if let Some(existing) = by_root.get(&root_key) {
        if existing.priority >= priority {
            return;
        }
    }

    let matched_profile = app_id.and_then(|id| {
        profiles
            .iter()
            .find(|p| p.app_id == id && p.is_builtin)
            .or_else(|| profiles.iter().find(|p| p.app_id == id))
    });

    let suggested_mod_dir = match (app_id, matched_profile) {
        (Some(id), Some(profile)) if profile.generate_paradox_mod || is_paradox_app_id(id) => {
            resolve_paradox_documents_mod_dir(id, game_root)
        }
        (Some(id), None) if is_paradox_app_id(id) => {
            resolve_paradox_documents_mod_dir(id, game_root)
        }
        (_, Some(profile)) => {
            if profile.mod_subpath.trim().is_empty() {
                game_root.to_path_buf()
            } else {
                game_root.join(profile.mod_subpath.trim())
            }
        }
        (_, None) => game_root.join("mods"),
    };

    let candidate = ScanCandidate {
        app_id,
        game_root: game_root.to_string_lossy().into_owned(),
        suggested_mod_dir: suggested_mod_dir.to_string_lossy().into_owned(),
        matched_profile_id: matched_profile.map(|p| p.id.clone()),
        matched_profile_name: matched_profile.map(|p| p.name.clone()),
        detected_by: detected_by.to_string(),
        evidence_path: evidence_path.to_string_lossy().into_owned(),
    };

    by_root.insert(
        root_key,
        CandidateRecord {
            priority,
            candidate,
        },
    );
}

fn is_paradox_app_id(app_id: u32) -> bool {
    matches!(app_id, 281990 | 394360 | 1158310 | 236850)
}

fn paradox_documents_folder_name(app_id: u32) -> Option<&'static str> {
    match app_id {
        281990 => Some("Stellaris"),
        394360 => Some("Hearts of Iron IV"),
        1158310 => Some("Crusader Kings III"),
        236850 => Some("Europa Universalis IV"),
        _ => None,
    }
}

pub fn resolve_paradox_documents_mod_dir(app_id: u32, game_root: &Path) -> PathBuf {
    let user_profile = std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    resolve_paradox_documents_mod_dir_with_home(app_id, game_root, user_profile.as_deref())
}

pub fn resolve_paradox_documents_mod_dir_with_home(
    app_id: u32,
    game_root: &Path,
    user_profile: Option<&Path>,
) -> PathBuf {
    if let (Some(game_title), Some(home)) = (paradox_documents_folder_name(app_id), user_profile) {
        let paradox_base = home.join("Documents").join("Paradox Interactive");
        let game_docs = paradox_base.join(game_title);
        if game_docs.exists() || paradox_base.exists() {
            return game_docs.join("mod");
        }
    }
    game_root.join("mod")
}

fn parse_steam_appid_txt(path: &Path) -> Option<u32> {
    let content = fs::read_to_string(path).ok()?;
    let clean = content.strip_prefix('\u{FEFF}').unwrap_or(&content);
    for line in clean.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(id) = digits.parse::<u32>() {
            if id > 0 {
                return Some(id);
            }
        }
        break;
    }
    None
}

fn parse_crack_ini_appid(path: &Path) -> Option<u32> {
    let content = fs::read_to_string(path).ok()?;
    let clean = content.strip_prefix('\u{FEFF}').unwrap_or(&content);

    for raw_line in clean.lines() {
        let no_comment = raw_line
            .split(&[';', '#'][..])
            .next()
            .unwrap_or("")
            .trim();
        if no_comment.is_empty() || no_comment.starts_with('[') {
            continue;
        }
        let Some((key, val)) = no_comment.split_once('=') else {
            continue;
        };
        let key_clean = key.trim().to_ascii_lowercase();
        if matches!(
            key_clean.as_str(),
            "appid" | "gameappid" | "app_id" | "steamappid"
        ) {
            let val_clean = val.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if let Ok(id) = val_clean.parse::<u32>() {
                if id > 0 {
                    return Some(id);
                }
            }
        }
    }
    None
}
