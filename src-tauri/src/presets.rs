use crate::db::Database;
use crate::error::AppError;
use crate::models::{now_unix_secs, GameProfile, ImportPresetsResult, LoaderTemplate};
use crate::paths::AppPaths;
use serde::Deserialize;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

pub const DEFAULT_PRESETS_JSON: &str = include_str!("../assets/default_presets.json");

/// Install templates for the common mod loaders. Picking one in the profile
/// editor fills `modSubpath` / archive handling instead of making the user
/// guess the directory layout.
pub fn loader_templates() -> Vec<LoaderTemplate> {
    vec![
        LoaderTemplate {
            id: "bepinex".into(),
            name: "BepInEx".into(),
            mod_subpath: "BepInEx/plugins".into(),
            naming_template: "{sanitized_title}_{id}".into(),
            extract_archives: true,
            install_mode: "copy".into(),
            notes: "插件装到 <游戏>/BepInEx/plugins/<模组名>/；压缩包内多余的 BepInEx/plugins 外层目录会自动拆掉。".into(),
        },
        LoaderTemplate {
            id: "melonloader".into(),
            name: "MelonLoader".into(),
            mod_subpath: "Mods".into(),
            naming_template: "{sanitized_title}_{id}".into(),
            extract_archives: true,
            install_mode: "copy".into(),
            notes: "MelonLoader 0.6+ 把模组装到 <游戏>/Mods/<模组名>/；0.5 及更早版本请把子路径改成 Mods 上一级。".into(),
        },
        LoaderTemplate {
            id: "ue4ss".into(),
            name: "UE4SS".into(),
            mod_subpath: "ue4ss/Mods".into(),
            naming_template: "{sanitized_title}_{id}".into(),
            extract_archives: true,
            install_mode: "copy".into(),
            notes: "UE4SS 的 Lua/C++ 模组装到 <游戏>/ue4ss/Mods/<模组名>/。".into(),
        },
        LoaderTemplate {
            id: "generic_folder".into(),
            name: "通用目录（每模组一个文件夹）".into(),
            mod_subpath: "mods".into(),
            naming_template: "{sanitized_title}_{id}".into(),
            extract_archives: true,
            install_mode: "copy".into(),
            notes: "适用于直接把每个模组解成一个同名文件夹的游戏。".into(),
        },
    ]
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum PresetsPayload {
    List(Vec<GameProfile>),
    Wrapped { profiles: Vec<GameProfile> },
}

pub fn parse_default_presets() -> Result<Vec<GameProfile>, AppError> {
    parse_presets_payload(DEFAULT_PRESETS_JSON)
}

fn parse_presets_payload_allow_empty(
    json_str: &str,
    allow_empty: bool,
) -> Result<Vec<GameProfile>, AppError> {
    let cleaned = json_str.trim_start_matches('\u{FEFF}');
    let payload: PresetsPayload = serde_json::from_str(cleaned)?;
    let profiles = match payload {
        PresetsPayload::List(list) => list,
        PresetsPayload::Wrapped { profiles } => profiles,
    };
    if profiles.is_empty() && !allow_empty {
        return Err(AppError::InvalidInput(
            "Presets JSON must contain at least one game profile".into(),
        ));
    }
    let mut validated = Vec::with_capacity(profiles.len());
    for mut p in profiles {
        validate_and_normalize_profile(&mut p)?;
        validated.push(p);
    }
    Ok(validated)
}

fn parse_presets_payload(json_str: &str) -> Result<Vec<GameProfile>, AppError> {
    parse_presets_payload_allow_empty(json_str, false)
}

fn validate_and_normalize_profile(profile: &mut GameProfile) -> Result<(), AppError> {
    profile.id = profile.id.trim().to_string();
    profile.name = profile.name.trim().to_string();
    profile.mod_subpath = profile.mod_subpath.trim().to_string();
    profile.naming_template = profile.naming_template.trim().to_string();

    if profile.id.is_empty() {
        return Err(AppError::InvalidInput(
            "Game profile 'id' cannot be empty".into(),
        ));
    }
    if profile.name.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "Game profile '{}' must have a non-empty name",
            profile.id
        )));
    }
    if profile.app_id == 0 {
        return Err(AppError::InvalidInput(format!(
            "Game profile '{}' must have a non-zero Steam AppID",
            profile.id
        )));
    }
    if profile.naming_template.is_empty() {
        profile.naming_template = "{sanitized_title}_{id}".to_string();
    }
    if profile.updated_at <= 0 {
        profile.updated_at = now_unix_secs();
    }
    Ok(())
}

pub fn ensure_presets_initialized(db: &Database, paths: &AppPaths) -> Result<(), AppError> {
    let defaults = parse_default_presets()?;
    let default_ids: std::collections::HashSet<&str> =
        defaults.iter().map(|p| p.id.as_str()).collect();

    if paths.presets_path.exists() {
        let raw = fs::read_to_string(&paths.presets_path)?;
        let profiles = parse_presets_payload_allow_empty(&raw, true).map_err(|e| {
            AppError::Parse(format!(
                "Invalid presets file '{}': {}",
                paths.presets_path.display(),
                e
            ))
        })?;
        if !profiles.is_empty() {
            db.upsert_game_profiles_batch(&profiles)?;
        }
    } else {
        db.upsert_game_profiles_batch(&defaults)?;
        write_presets_atomic(db, &paths.presets_path)?;
        return Ok(());
    }

    // Prune retired built-in presets that are no longer in default_presets.json
    // (preserving any custom profiles and any profile referenced by an existing app mapping).
    let mapped_profile_ids: std::collections::HashSet<String> = db
        .list_app_mappings()?
        .into_iter()
        .map(|m| m.profile_id)
        .collect();
    let existing = db.list_game_profiles()?;
    let mut pruned = false;
    for profile in &existing {
        if profile.is_builtin
            && !default_ids.contains(profile.id.as_str())
            && !mapped_profile_ids.contains(&profile.id)
        {
            db.delete_game_profile(&profile.id)?;
            pruned = true;
        }
    }

    // Ship newly added built-in presets to existing installations without touching
    // profiles the user already has (including their edits to older built-ins).
    let known_ids: std::collections::HashSet<&str> =
        existing.iter().map(|p| p.id.as_str()).collect();
    let missing: Vec<_> = defaults
        .iter()
        .filter(|p| !known_ids.contains(p.id.as_str()))
        .cloned()
        .collect();
    if !missing.is_empty() {
        db.upsert_game_profiles_batch(&missing)?;
        pruned = true;
    }

    if db.count_game_profiles()? == 0 {
        db.upsert_game_profiles_batch(&defaults)?;
        pruned = true;
    }

    if pruned {
        write_presets_atomic(db, &paths.presets_path)?;
    }

    Ok(())
}

pub fn write_presets_atomic(db: &Database, presets_path: &Path) -> Result<(), AppError> {
    if let Some(parent) = presets_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let profiles = db.list_game_profiles()?;
    let json = serde_json::to_string_pretty(&profiles)?;

    let file_name = presets_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("presets.json");
    let tmp_path = presets_path.with_file_name(format!("{file_name}.tmp"));

    {
        let mut f = File::create(&tmp_path)?;
        f.write_all(json.as_bytes())?;
        f.write_all(b"\n")?;
        f.sync_all()?;
    }

    if let Err(err) = fs::rename(&tmp_path, presets_path) {
        if presets_path.exists() {
            fs::remove_file(presets_path)?;
            fs::rename(&tmp_path, presets_path)?;
        } else {
            let _ = fs::remove_file(&tmp_path);
            return Err(AppError::Io(err));
        }
    }

    Ok(())
}

pub fn upsert_profile_and_sync(
    db: &Database,
    paths: &AppPaths,
    mut profile: GameProfile,
) -> Result<GameProfile, AppError> {
    validate_and_normalize_profile(&mut profile)?;
    profile.updated_at = now_unix_secs();
    let saved = db.upsert_game_profile(&profile)?;
    write_presets_atomic(db, &paths.presets_path)?;
    Ok(saved)
}

pub fn delete_profile_and_sync(
    db: &Database,
    paths: &AppPaths,
    profile_id: &str,
) -> Result<(), AppError> {
    let trimmed = profile_id.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "Profile ID cannot be empty".into(),
        ));
    }
    db.delete_game_profile(trimmed)?;
    write_presets_atomic(db, &paths.presets_path)?;
    Ok(())
}

pub fn export_presets_json(db: &Database) -> Result<String, AppError> {
    let profiles = db.list_game_profiles()?;
    Ok(serde_json::to_string_pretty(&profiles)?)
}

pub fn import_presets_json(
    db: &Database,
    paths: &AppPaths,
    json_str: &str,
) -> Result<ImportPresetsResult, AppError> {
    let profiles = parse_presets_payload(json_str)?;
    let imported_count = profiles.len();
    let (inserted_count, updated_count) = db.upsert_game_profiles_batch(&profiles)?;
    write_presets_atomic(db, &paths.presets_path)?;
    let total_profiles = db.count_game_profiles()?;

    Ok(ImportPresetsResult {
        imported_count,
        inserted_count,
        updated_count,
        total_profiles,
    })
}

pub fn sanitize_mod_name(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    let mut last_was_space_or_underscore = false;

    for ch in raw.trim().chars() {
        let is_forbidden = matches!(
            ch,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\0'
        ) || ch.is_control();

        if is_forbidden {
            if !last_was_space_or_underscore && !cleaned.is_empty() {
                cleaned.push('_');
                last_was_space_or_underscore = true;
            }
        } else if ch.is_whitespace() {
            if !last_was_space_or_underscore && !cleaned.is_empty() {
                cleaned.push('_');
                last_was_space_or_underscore = true;
            }
        } else {
            cleaned.push(ch);
            last_was_space_or_underscore = ch == '_';
        }
    }

    let trimmed = cleaned.trim_matches(|c: char| c == ' ' || c == '.' || c == '_');
    let mut truncated: String = trimmed.chars().take(96).collect();
    truncated = truncated
        .trim_matches(|c: char| c == ' ' || c == '.' || c == '_')
        .to_string();

    if truncated.is_empty() || is_windows_reserved_name(&truncated) {
        return "mod".to_string();
    }

    truncated
}

fn is_windows_reserved_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    matches!(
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
    )
}

pub fn render_naming_template(template: &str, workshop_id: &str, title: &str) -> String {
    let clean_id = sanitize_mod_name(workshop_id);
    let clean_title = sanitize_mod_name(title);

    let tpl = if template.trim().is_empty() {
        "{sanitized_title}_{id}"
    } else {
        template.trim()
    };

    let has_leading_at = tpl.starts_with('@');
    let rendered = tpl
        .replace("{id}", &clean_id)
        .replace("{sanitized_title}", &clean_title)
        .replace("{title}", &clean_title);

    if has_leading_at {
        let rest = sanitize_mod_name(rendered.trim_start_matches('@'));
        format!("@{rest}")
    } else {
        sanitize_mod_name(&rendered)
    }
}
