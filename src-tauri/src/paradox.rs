use crate::error::AppError;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

fn escape_paradox_string(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\r', "")
        .replace('\n', " ")
}

fn line_key_eq(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let eq_idx = trimmed.find('=')?;
    Some(trimmed[..eq_idx].trim())
}

pub fn rewrite_descriptor_mod(
    content: &str,
    title: &str,
    folder_name: &str,
    published_file_id: &str,
) -> String {
    let clean_content = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let normalized_folder = folder_name.trim().replace('\\', "/");
    let normalized_folder = normalized_folder.trim_start_matches('/');
    let escaped_title = escape_paradox_string(title.trim());
    let clean_id = published_file_id.trim();

    let mut preserved_lines: Vec<String> = Vec::new();
    let mut has_supported_version = false;

    for raw_line in clean_content.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(key) = line_key_eq(line) {
            if key.eq_ignore_ascii_case("path")
                || key.eq_ignore_ascii_case("archive")
                || key.eq_ignore_ascii_case("name")
                || key.eq_ignore_ascii_case("remote_file_id")
            {
                continue;
            }
            if key.eq_ignore_ascii_case("supported_version") {
                has_supported_version = true;
            }
        }
        preserved_lines.push(line.to_string());
    }

    while preserved_lines.last().is_some_and(|l| l.trim().is_empty()) {
        preserved_lines.pop();
    }

    let mut out = String::new();
    out.push_str(&format!("name=\"{escaped_title}\"\n"));
    out.push_str(&format!("path=\"mod/{normalized_folder}\"\n"));

    if !preserved_lines.is_empty() {
        for line in &preserved_lines {
            out.push_str(line);
            out.push('\n');
        }
    }

    if !has_supported_version {
        out.push_str("supported_version=\"*\"\n");
    }

    if !clean_id.is_empty() {
        out.push_str(&format!(
            "remote_file_id=\"{}\"\n",
            escape_paradox_string(clean_id)
        ));
    }

    out
}

pub fn write_paradox_descriptor(
    mod_root: &Path,
    mod_dir: &Path,
    folder_name: &str,
    title: &str,
    published_file_id: &str,
) -> Result<PathBuf, AppError> {
    fs::create_dir_all(mod_dir)?;

    let inner_descriptor = mod_root.join("descriptor.mod");
    let raw = if inner_descriptor.is_file() {
        fs::read_to_string(&inner_descriptor)?
    } else {
        String::new()
    };

    let rewritten = rewrite_descriptor_mod(&raw, title, folder_name, published_file_id);
    let out_path = mod_dir.join(format!("{folder_name}.mod"));

    let mut file = File::create(&out_path)?;
    file.write_all(rewritten.as_bytes())?;
    file.sync_all()?;

    Ok(out_path)
}

pub fn toggle_paradox_descriptor(
    descriptor_path: &Path,
    enabled: bool,
) -> Result<PathBuf, AppError> {
    let raw = descriptor_path.to_string_lossy();
    let (enabled_path, disabled_path) = if let Some(stripped) = raw.strip_suffix(".disabled") {
        (PathBuf::from(stripped), descriptor_path.to_path_buf())
    } else {
        (
            descriptor_path.to_path_buf(),
            PathBuf::from(format!("{raw}.disabled")),
        )
    };

    if enabled {
        if enabled_path.exists() {
            return Ok(enabled_path);
        }
        if disabled_path.exists() {
            fs::rename(&disabled_path, &enabled_path)?;
            return Ok(enabled_path);
        }
        Err(AppError::NotFound(format!(
            "Paradox descriptor not found at '{}' or '{}'",
            enabled_path.display(),
            disabled_path.display()
        )))
    } else {
        if disabled_path.exists() {
            return Ok(disabled_path);
        }
        if enabled_path.exists() {
            fs::rename(&enabled_path, &disabled_path)?;
            return Ok(disabled_path);
        }
        Err(AppError::NotFound(format!(
            "Paradox descriptor not found at '{}' or '{}'",
            enabled_path.display(),
            disabled_path.display()
        )))
    }
}
