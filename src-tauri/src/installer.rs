use crate::archive;
use crate::db::Database;
use crate::error::AppError;
use crate::gma;
use crate::models::{
    now_unix_secs, AppMapping, GameProfile, InstallMode, InstallStrategy, InstalledMod,
    ModUpdateCheckResult, ModlistEntry, ModlistExport, ScanInstalledModsResult,
    WorkshopItemDetails,
};
use crate::paradox;
use crate::presets;
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

struct TempExtractDir {
    path: PathBuf,
}

impl TempExtractDir {
    fn new() -> Result<Self, AppError> {
        let path = std::env::temp_dir().join(format!("sworkshop_extract_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempExtractDir {
    fn drop(&mut self) {
        let _ = remove_path_safely(&self.path);
    }
}

pub fn remove_path_safely(path: &Path) -> Result<(), AppError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(AppError::Io(e)),
    };

    if junction::exists(path).unwrap_or(false) {
        junction::delete(path)?;
        if fs::symlink_metadata(path).is_ok() {
            // Junction delete removes the reparse point; only remove an empty stub if one remains.
            let _ = fs::remove_dir(path);
        }
        return Ok(());
    }

    if meta.file_type().is_symlink() {
        if meta.is_dir() {
            fs::remove_dir(path)?;
        } else {
            fs::remove_file(path)?;
        }
        return Ok(());
    }

    if meta.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn compute_path_size_bytes(path: &Path) -> u64 {
    if junction::exists(path).unwrap_or(false) {
        if let Ok(target) = junction::get_target(path) {
            return walk_dir_size(&target);
        }
        return 0;
    }

    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => return 0,
    };

    if meta.is_file() {
        return meta.len();
    }
    if meta.is_dir() {
        return walk_dir_size(path);
    }
    0
}

fn walk_dir_size(root: &Path) -> u64 {
    let mut total = 0u64;
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if entry.file_type().is_file() {
            if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

pub fn cleanup_staged_path_if_unreferenced(
    db: &Database,
    app_id: u32,
    published_file_id: &str,
    staged_path: &Path,
) -> Result<(), AppError> {
    if !db.has_active_link_references_to_staged(app_id, published_file_id)? {
        remove_path_safely(staged_path)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn install_staged_mod(
    db: &Database,
    staged_path: &Path,
    app_id: u32,
    published_file_id: &str,
    title: &str,
    author: &str,
    preview_url: &str,
    time_updated: i64,
    dependencies: Vec<String>,
) -> Result<InstalledMod, AppError> {
    if !staged_path.exists() {
        return Err(AppError::NotFound(format!(
            "Staged mod path does not exist: '{}'",
            staged_path.display()
        )));
    }

    // Integrity gate: a truncated archive fails here with a clear message instead
    // of blowing up halfway through extraction.
    if staged_path.is_file() {
        let report = crate::verify::ensure_staged_ok(staged_path, None)?;
        crate::logger::info(
            "install",
            &format!(
                "staged payload verified: {} ({}, {} bytes, sha256={})",
                staged_path.display(),
                report.kind.as_str(),
                report.bytes,
                report.sha256
            ),
        );
    }

    let mapping = db.get_app_mapping(app_id)?.ok_or_else(|| {
        AppError::NotFound(format!(
            "No game folder mapping configured for Steam AppID {app_id}"
        ))
    })?;

    let profile: GameProfile = db
        .get_game_profile(&mapping.profile_id)?
        .or(db.find_game_profile_by_app_id(app_id)?)
        .ok_or_else(|| {
            AppError::NotFound(format!(
                "No game profile '{}' found for Steam AppID {app_id}",
                mapping.profile_id
            ))
        })?;

    let existing = db.get_installed_mod_by_workshop_id(app_id, published_file_id)?;
    let mod_id = if let Some(old) = &existing {
        remove_path_safely(Path::new(&old.install_path))?;
        if let Some(desc) = &old.descriptor_path {
            remove_path_safely(Path::new(desc))?;
        }
        old.id.clone()
    } else {
        uuid::Uuid::new_v4().to_string()
    };

    let mod_dir = PathBuf::from(&mapping.mod_dir);
    fs::create_dir_all(&mod_dir)?;

    let rendered_name =
        presets::render_naming_template(&profile.naming_template, published_file_id, title);

    let (install_path, effective_mode, descriptor_path) = match profile.install_strategy {
        InstallStrategy::GmaExtract => {
            let target_dir = mod_dir.join(&rendered_name);
            remove_path_safely(&target_dir)?;
            install_gma_strategy(staged_path, &target_dir)?;
            (target_dir, InstallMode::Copy, None)
        }
        InstallStrategy::VpkCopy => {
            let target_file = mod_dir.join(format!("{rendered_name}.vpk"));
            remove_path_safely(&target_file)?;
            let actual_mode = install_vpk_strategy(staged_path, &target_file, profile.install_mode)?;
            (target_file, actual_mode, None)
        }
        InstallStrategy::SingleFile => {
            let (target_file, actual_mode) =
                install_single_file_strategy(staged_path, &mod_dir, &rendered_name, &profile)?;
            (target_file, actual_mode, None)
        }
        InstallStrategy::ArmaAtMod => {
            let at_name = if rendered_name.starts_with('@') {
                rendered_name.clone()
            } else {
                format!("@{rendered_name}")
            };
            let target_dir = mod_dir.join(&at_name);
            remove_path_safely(&target_dir)?;
            let actual_mode =
                install_arma_at_mod_strategy(staged_path, &target_dir, profile.install_mode)?;
            (target_dir, actual_mode, None)
        }
        InstallStrategy::ParadoxMod => {
            let target_dir = mod_dir.join(&rendered_name);
            remove_path_safely(&target_dir)?;
            let actual_mode = install_folder_strategy(
                staged_path,
                &target_dir,
                profile.install_mode,
                profile.extract_archives,
            )?;
            if actual_mode == InstallMode::Copy {
                unwrap_single_paradox_subdir(&target_dir)?;
            }
            let desc_path = paradox::write_paradox_descriptor(
                &target_dir,
                &mod_dir,
                &rendered_name,
                title,
                published_file_id,
            )?;
            (
                target_dir,
                actual_mode,
                Some(desc_path.to_string_lossy().into_owned()),
            )
        }
        InstallStrategy::ExtractFolder => {
            let target_dir = mod_dir.join(&rendered_name);
            remove_path_safely(&target_dir)?;
            let actual_mode = install_folder_strategy(
                staged_path,
                &target_dir,
                profile.install_mode,
                profile.extract_archives,
            )?;
            (target_dir, actual_mode, None)
        }
    };

    let size_bytes = compute_path_size_bytes(&install_path);
    let now = now_unix_secs();

    let installed = InstalledMod {
        id: mod_id,
        published_file_id: published_file_id.to_string(),
        app_id,
        title: title.to_string(),
        author: author.to_string(),
        preview_url: preview_url.to_string(),
        installed_version: time_updated,
        local_time_updated: time_updated,
        remote_time_updated: time_updated,
        update_available: false,
        install_path: install_path.to_string_lossy().into_owned(),
        install_mode: effective_mode,
        enabled: true,
        size_bytes,
        dependencies,
        descriptor_path,
        installed_at: now,
    };

    db.upsert_installed_mod(&installed)
}

fn install_gma_strategy(staged_path: &Path, target_dir: &Path) -> Result<(), AppError> {
    if staged_path.is_file() {
        if let Some(kind) = archive::detect_archive_kind(staged_path) {
            if matches!(
                kind,
                archive::ArchiveKind::Zip | archive::ArchiveKind::SevenZ | archive::ArchiveKind::TarGz
            ) {
                let tmp = TempExtractDir::new()?;
                archive::extract_archive_if_supported(staged_path, tmp.path())?;
                let gma_file = find_gma_payload(tmp.path())?;
                gma::extract_gma_file(&gma_file, target_dir)?;
                return Ok(());
            }
        }
        gma::extract_gma_file(staged_path, target_dir)?;
        return Ok(());
    }

    if let Ok(gma_file) = find_gma_payload(staged_path) {
        gma::extract_gma_file(&gma_file, target_dir)?;
        return Ok(());
    }

    if let Some(arch) = find_single_root_archive(staged_path) {
        let tmp = TempExtractDir::new()?;
        archive::extract_archive_if_supported(&arch, tmp.path())?;
        let gma_file = find_gma_payload(tmp.path())?;
        gma::extract_gma_file(&gma_file, target_dir)?;
        return Ok(());
    }

    Err(AppError::Gma(format!(
        "No .gma or .bin addon payload found in '{}'",
        staged_path.display()
    )))
}

fn find_gma_payload(root: &Path) -> Result<PathBuf, AppError> {
    let mut bin_candidate: Option<PathBuf> = None;
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "gma" {
            return Ok(path.to_path_buf());
        }
        if ext == "bin" && bin_candidate.is_none() {
            bin_candidate = Some(path.to_path_buf());
        }
    }
    bin_candidate.ok_or_else(|| {
        AppError::Gma(format!(
            "No .gma or .bin file found inside '{}'",
            root.display()
        ))
    })
}

fn install_vpk_strategy(
    staged_path: &Path,
    target_file: &Path,
    mode: InstallMode,
) -> Result<InstallMode, AppError> {
    if staged_path.is_file() {
        let ext = staged_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "vpk" {
            return install_single_file(staged_path, target_file, mode);
        }
        if archive::detect_archive_kind(staged_path).is_some() {
            let tmp = TempExtractDir::new()?;
            archive::extract_archive_if_supported(staged_path, tmp.path())?;
            let vpk_src = find_file_with_ext(tmp.path(), &["vpk"])?;
            let effective_mode = match mode {
                InstallMode::Move => InstallMode::Copy,
                other => other,
            };
            return install_single_file(&vpk_src, target_file, effective_mode);
        }
        // Fallback: treat direct downloaded binary as .vpk
        return install_single_file(staged_path, target_file, mode);
    }

    if let Ok(vpk_src) = find_file_with_ext(staged_path, &["vpk"]) {
        return install_single_file(&vpk_src, target_file, mode);
    }

    if let Some(arch) = find_single_root_archive(staged_path) {
        let tmp = TempExtractDir::new()?;
        archive::extract_archive_if_supported(&arch, tmp.path())?;
        let vpk_src = find_file_with_ext(tmp.path(), &["vpk"])?;
        return install_single_file(&vpk_src, target_file, InstallMode::Copy);
    }

    Err(AppError::NotFound(format!(
        "No .vpk file found inside '{}'",
        staged_path.display()
    )))
}

fn install_single_file_strategy(
    staged_path: &Path,
    mod_dir: &Path,
    rendered_name: &str,
    profile: &GameProfile,
) -> Result<(PathBuf, InstallMode), AppError> {
    let preferred_exts: Vec<String> = profile
        .file_extensions
        .iter()
        .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();

    let src_file = if staged_path.is_file() {
        staged_path.to_path_buf()
    } else if !preferred_exts.is_empty() {
        let ext_refs: Vec<&str> = preferred_exts.iter().map(String::as_str).collect();
        find_file_with_ext(staged_path, &ext_refs)
            .or_else(|_| find_largest_file(staged_path))?
    } else {
        find_largest_file(staged_path)?
    };

    let ext = src_file
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.trim_start_matches('.'))
        .filter(|e| !e.is_empty())
        .or_else(|| preferred_exts.first().map(String::as_str))
        .unwrap_or("bin");

    let target_file = mod_dir.join(format!("{rendered_name}.{ext}"));
    remove_path_safely(&target_file)?;
    let actual_mode = install_single_file(&src_file, &target_file, profile.install_mode)?;
    Ok((target_file, actual_mode))
}

fn install_arma_at_mod_strategy(
    staged_path: &Path,
    target_dir: &Path,
    mode: InstallMode,
) -> Result<InstallMode, AppError> {
    if staged_path.is_file() {
        if archive::detect_archive_kind(staged_path).is_some() {
            let tmp = TempExtractDir::new()?;
            archive::extract_archive_if_supported(staged_path, tmp.path())?;
            let normalized_src = resolve_arma_root(tmp.path());
            return copy_or_normalize_arma_dir(&normalized_src, target_dir);
        }
        // Single .pbo file
        let addons_dir = target_dir.join("addons");
        fs::create_dir_all(&addons_dir)?;
        let fname = staged_path
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("mod.pbo"));
        return install_single_file(staged_path, &addons_dir.join(fname), mode);
    }

    let resolved_src = resolve_arma_root(staged_path);
    if has_addons_dir(&resolved_src) {
        return install_dir_with_mode(&resolved_src, target_dir, mode);
    }

    // No addons/ subfolder yet; copy files into <target_dir>/addons/ (keeping meta files at root)
    let addons_dir = target_dir.join("addons");
    fs::create_dir_all(&addons_dir)?;
    for entry in fs::read_dir(&resolved_src)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        if path.is_file()
            && (lower == "meta.cpp"
                || lower == "mod.cpp"
                || lower.ends_with(".paa")
                || lower.ends_with(".jpg")
                || lower.ends_with(".png"))
        {
            fs::copy(&path, target_dir.join(&name))?;
        } else if path.is_file() {
            fs::copy(&path, addons_dir.join(&name))?;
        } else if path.is_dir() {
            copy_dir_recursive(&path, &addons_dir.join(&name))?;
        }
    }
    Ok(InstallMode::Copy)
}

fn copy_or_normalize_arma_dir(src: &Path, target_dir: &Path) -> Result<InstallMode, AppError> {
    if has_addons_dir(src) {
        copy_dir_recursive(src, target_dir)?;
        return Ok(InstallMode::Copy);
    }
    let addons_dir = target_dir.join("addons");
    fs::create_dir_all(&addons_dir)?;
    copy_dir_recursive(src, &addons_dir)?;
    Ok(InstallMode::Copy)
}

fn has_addons_dir(dir: &Path) -> bool {
    fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            e.file_type().map(|t| t.is_dir()).unwrap_or(false)
                && e.file_name().to_string_lossy().eq_ignore_ascii_case("addons")
        })
}

fn resolve_arma_root(dir: &Path) -> PathBuf {
    if has_addons_dir(dir) {
        return dir.to_path_buf();
    }
    let subdirs: Vec<PathBuf> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .collect();
    if subdirs.len() == 1 && has_addons_dir(&subdirs[0]) {
        return subdirs[0].clone();
    }
    dir.to_path_buf()
}

fn install_folder_strategy(
    staged_path: &Path,
    target_dir: &Path,
    mode: InstallMode,
    extract_archives: bool,
) -> Result<InstallMode, AppError> {
    let result = if staged_path.is_file() {
        if extract_archives && archive::extract_archive_if_supported(staged_path, target_dir)? {
            Ok(InstallMode::Copy)
        } else {
            fs::create_dir_all(target_dir)?;
            let fname = staged_path
                .file_name()
                .unwrap_or_else(|| std::ffi::OsStr::new("mod.bin"));
            install_single_file(staged_path, &target_dir.join(fname), mode)
        }
    } else if extract_archives {
        match find_single_root_archive(staged_path) {
            Some(arch) => {
                archive::extract_archive_if_supported(&arch, target_dir)?;
                Ok(InstallMode::Copy)
            }
            None => install_dir_with_mode(staged_path, target_dir, mode),
        }
    } else {
        install_dir_with_mode(staged_path, target_dir, mode)
    };

    if result.is_ok() {
        // BepInEx / MelonLoader / UE4SS archives usually wrap everything in the
        // loader's own folder (`BepInEx/plugins/…`); drop that redundant level.
        strip_loader_wrapper(target_dir)?;
    }
    result
}

/// Loader directories whose archives commonly nest one redundant top folder.
fn loader_wrapper_chain(target_parent_name: &str) -> &'static [&'static str] {
    match target_parent_name.to_ascii_lowercase().as_str() {
        "plugins" => &["bepinex", "plugins"],
        "mods" => &["mods"],
        "ue4ss" => &["ue4ss", "mods"],
        _ => &[],
    }
}

fn strip_loader_wrapper(target_dir: &Path) -> Result<(), AppError> {
    let Some(parent_name) = target_dir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    else {
        return Ok(());
    };
    let chain = loader_wrapper_chain(parent_name);
    if chain.is_empty() {
        return Ok(());
    }

    for expected in chain {
        let entries: Vec<PathBuf> = fs::read_dir(target_dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        if entries.len() != 1 || !entries[0].is_dir() {
            return Ok(());
        }
        let only = &entries[0];
        let name_matches = only
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case(expected))
            .unwrap_or(false);
        if !name_matches {
            return Ok(());
        }

        for item in fs::read_dir(only).into_iter().flatten().flatten() {
            let dst = target_dir.join(item.file_name());
            if dst.exists() {
                // Never merge over existing payload; leave the layout untouched.
                return Ok(());
            }
        }
        for item in fs::read_dir(only).into_iter().flatten().flatten() {
            fs::rename(item.path(), target_dir.join(item.file_name()))?;
        }
        let _ = fs::remove_dir(only);
    }
    Ok(())
}

fn unwrap_single_paradox_subdir(target_dir: &Path) -> Result<(), AppError> {
    if target_dir.join("descriptor.mod").is_file() {
        return Ok(());
    }
    let entries: Vec<PathBuf> = fs::read_dir(target_dir)?
        .flatten()
        .map(|e| e.path())
        .collect();
    if entries.len() == 1 && entries[0].is_dir() && entries[0].join("descriptor.mod").is_file() {
        let nested = &entries[0];
        for item in fs::read_dir(nested)?.flatten() {
            let src = item.path();
            let dst = target_dir.join(item.file_name());
            fs::rename(src, dst)?;
        }
        let _ = fs::remove_dir(nested);
    }
    Ok(())
}

fn find_single_root_archive(dir: &Path) -> Option<PathBuf> {
    let entries: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            !name.starts_with('.')
        })
        .collect();

    if entries.len() == 1 && entries[0].is_file() && archive::detect_archive_kind(&entries[0]).is_some()
    {
        return Some(entries[0].clone());
    }
    None
}

fn find_file_with_ext(root: &Path, exts: &[&str]) -> Result<PathBuf, AppError> {
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if exts.iter().any(|wanted| ext == wanted.to_ascii_lowercase()) {
            return Ok(path.to_path_buf());
        }
    }
    Err(AppError::NotFound(format!(
        "No matching file ({}) found in '{}'",
        exts.join(", "),
        root.display()
    )))
}

fn find_largest_file(root: &Path) -> Result<PathBuf, AppError> {
    let mut best: Option<(u64, PathBuf)> = None;
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
        if best.as_ref().is_none_or(|(best_len, _)| len > *best_len) {
            best = Some((len, entry.path().to_path_buf()));
        }
    }
    best.map(|(_, p)| p).ok_or_else(|| {
        AppError::NotFound(format!("No files found inside '{}'", root.display()))
    })
}

fn install_single_file(
    src: &Path,
    dst: &Path,
    mode: InstallMode,
) -> Result<InstallMode, AppError> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }

    match mode {
        InstallMode::Copy | InstallMode::Junction => {
            // NTFS junctions apply only to directories; single files copy cleanly.
            fs::copy(src, dst)?;
            Ok(InstallMode::Copy)
        }
        InstallMode::Move => {
            if fs::rename(src, dst).is_err() {
                fs::copy(src, dst)?;
                let _ = fs::remove_file(src);
            }
            Ok(InstallMode::Move)
        }
        InstallMode::Hardlink => match fs::hard_link(src, dst) {
            Ok(()) => Ok(InstallMode::Hardlink),
            Err(_) => {
                fs::copy(src, dst)?;
                Ok(InstallMode::Copy)
            }
        },
    }
}

fn install_dir_with_mode(
    src_dir: &Path,
    dst_dir: &Path,
    mode: InstallMode,
) -> Result<InstallMode, AppError> {
    match mode {
        InstallMode::Junction => {
            if let Some(parent) = dst_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            junction::create(src_dir, dst_dir)?;
            Ok(InstallMode::Junction)
        }
        InstallMode::Copy => {
            copy_dir_recursive(src_dir, dst_dir)?;
            Ok(InstallMode::Copy)
        }
        InstallMode::Move => {
            if let Some(parent) = dst_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::rename(src_dir, dst_dir).is_err() {
                copy_dir_recursive(src_dir, dst_dir)?;
                remove_path_safely(src_dir)?;
            }
            Ok(InstallMode::Move)
        }
        InstallMode::Hardlink => {
            let used_fallback = hardlink_dir_recursive(src_dir, dst_dir)?;
            if used_fallback {
                Ok(InstallMode::Copy)
            } else {
                Ok(InstallMode::Hardlink)
            }
        }
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), AppError> {
    fs::create_dir_all(dst)?;
    for entry in WalkDir::new(src).follow_links(false) {
        let entry = entry.map_err(|e| {
            AppError::Io(std::io::Error::new(
                std::io::ErrorKind::Other,
                e.to_string(),
            ))
        })?;
        let rel = entry
            .path()
            .strip_prefix(src)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dst.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else if entry.file_type().is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn hardlink_dir_recursive(src: &Path, dst: &Path) -> Result<bool, AppError> {
    fs::create_dir_all(dst)?;
    let mut used_fallback = false;
    for entry in WalkDir::new(src).follow_links(false) {
        let entry = entry.map_err(|e| {
            AppError::Io(std::io::Error::new(
                std::io::ErrorKind::Other,
                e.to_string(),
            ))
        })?;
        let rel = entry
            .path()
            .strip_prefix(src)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dst.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else if entry.file_type().is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::hard_link(entry.path(), &target).is_err() {
                fs::copy(entry.path(), &target)?;
                used_fallback = true;
            }
        }
    }
    Ok(used_fallback)
}

pub fn toggle_mod_enabled(
    db: &Database,
    mod_id: &str,
    enabled: bool,
) -> Result<InstalledMod, AppError> {
    let existing = db
        .get_installed_mod(mod_id)?
        .ok_or_else(|| AppError::NotFound(format!("Installed mod '{mod_id}' not found")))?;

    if let Some(desc_str) = &existing.descriptor_path {
        let new_desc = paradox::toggle_paradox_descriptor(Path::new(desc_str), enabled)?;
        let new_desc_str = new_desc.to_string_lossy().into_owned();
        return db.update_mod_enabled_state(
            mod_id,
            enabled,
            &existing.install_path,
            Some(&new_desc_str),
        );
    }

    let current_path = Path::new(&existing.install_path);
    let raw = existing.install_path.as_str();
    let (enabled_path, disabled_path) = if let Some(stripped) = raw.strip_suffix(".disabled") {
        (PathBuf::from(stripped), current_path.to_path_buf())
    } else {
        (
            current_path.to_path_buf(),
            PathBuf::from(format!("{raw}.disabled")),
        )
    };

    let enabled_exists = fs::symlink_metadata(&enabled_path).is_ok();
    let disabled_exists = fs::symlink_metadata(&disabled_path).is_ok();

    let target_path = if enabled {
        if !enabled_exists && disabled_exists {
            fs::rename(&disabled_path, &enabled_path)?;
        } else if !enabled_exists {
            return Err(AppError::NotFound(format!(
                "Mod payload not found at '{}'",
                disabled_path.display()
            )));
        }
        enabled_path
    } else {
        if !disabled_exists && enabled_exists {
            fs::rename(&enabled_path, &disabled_path)?;
        } else if !disabled_exists {
            return Err(AppError::NotFound(format!(
                "Mod payload not found at '{}'",
                enabled_path.display()
            )));
        }
        disabled_path
    };

    let target_str = target_path.to_string_lossy().into_owned();
    db.update_mod_enabled_state(mod_id, enabled, &target_str, None)
}

pub fn uninstall_mod(db: &Database, mod_id: &str) -> Result<u64, AppError> {
    let existing = db
        .get_installed_mod(mod_id)?
        .ok_or_else(|| AppError::NotFound(format!("Installed mod '{mod_id}' not found")))?;

    let install_path = Path::new(&existing.install_path);
    let freed_bytes = compute_path_size_bytes(install_path);

    remove_path_safely(install_path)?;

    if let Some(desc_str) = &existing.descriptor_path {
        remove_path_safely(Path::new(desc_str))?;
    }

    db.delete_installed_mod(mod_id)?;
    Ok(freed_bytes)
}

pub fn build_update_check_results(
    db: &Database,
    app_id_filter: Option<u32>,
    remote_items: &[WorkshopItemDetails],
) -> Result<Vec<ModUpdateCheckResult>, AppError> {
    let remote_map: HashMap<&str, &WorkshopItemDetails> = remote_items
        .iter()
        .map(|item| (item.published_file_id.as_str(), item))
        .collect();

    let installed = db.list_installed_mods(app_id_filter)?;
    for m in &installed {
        if let Some(remote) = remote_map.get(m.published_file_id.as_str()) {
            if remote.time_updated > 0 {
                db.update_installed_mod_remote_time(&m.id, remote.time_updated)?;
            }
        }
    }

    let refreshed = db.list_installed_mods(app_id_filter)?;
    let mut grouped: BTreeMap<u32, (usize, Vec<InstalledMod>)> = BTreeMap::new();
    for m in refreshed {
        let entry = grouped.entry(m.app_id).or_insert_with(|| (0, Vec::new()));
        entry.0 += 1;
        if m.update_available {
            entry.1.push(m);
        }
    }

    Ok(grouped
        .into_iter()
        .map(
            |(app_id, (checked_count, updates_available))| ModUpdateCheckResult {
                app_id,
                checked_count,
                updates_available,
            },
        )
        .collect())
}

pub fn is_numeric_workshop_id(id: &str) -> bool {
    let trimmed = id.trim();
    (5..=15).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_digit())
}

pub fn export_modlist_json(db: &Database, app_id: u32) -> Result<String, AppError> {
    let mods = db.list_installed_mods(Some(app_id))?;
    let export = ModlistExport {
        schema_version: 1,
        app_id,
        exported_at: now_unix_secs(),
        mods: mods
            .into_iter()
            .filter(|m| !m.published_file_id.starts_with("local:"))
            .map(|m| ModlistEntry {
                published_file_id: m.published_file_id,
                title: m.title,
                enabled: m.enabled,
            })
            .collect(),
    };
    Ok(serde_json::to_string_pretty(&export)?)
}

pub fn parse_modlist_json(json_str: &str) -> Result<ModlistExport, AppError> {
    let cleaned = json_str.trim_start_matches('\u{FEFF}');
    let mut parsed: ModlistExport = serde_json::from_str(cleaned)?;
    if parsed.app_id == 0 {
        return Err(AppError::InvalidInput(
            "Modlist JSON must specify a valid non-zero appId".into(),
        ));
    }
    parsed.mods.retain(|m| !m.published_file_id.trim().is_empty());
    Ok(parsed)
}

// --- Existing Installed Mods Disk Scanner & Importer ---

#[derive(Debug, Clone)]
pub struct DiscoveredDiskMod {
    pub app_id: u32,
    pub published_file_id: String,
    pub is_workshop_id: bool,
    pub title: String,
    pub title_from_manifest: bool,
    pub author: String,
    pub install_path: PathBuf,
    pub install_mode: InstallMode,
    pub enabled: bool,
    pub size_bytes: u64,
    pub local_time_updated: i64,
    pub descriptor_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct DiskScanReport {
    pub scanned_games: usize,
    pub discovered_count: usize,
    pub already_tracked_count: usize,
    pub pending_imports: Vec<DiscoveredDiskMod>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
struct ParadoxModMeta {
    descriptor_path: PathBuf,
    enabled: bool,
    name: Option<String>,
    remote_file_id: Option<String>,
    target_folder_lower: Option<String>,
}

pub fn discover_untracked_disk_mods(
    db: &Database,
    app_id_filter: Option<u32>,
) -> Result<DiskScanReport, AppError> {
    let mappings: Vec<AppMapping> = if let Some(app_id) = app_id_filter {
        match db.get_app_mapping(app_id)? {
            Some(m) => vec![m],
            None => Vec::new(),
        }
    } else {
        db.list_app_mappings()?
    };

    let mut report = DiskScanReport {
        scanned_games: 0,
        discovered_count: 0,
        already_tracked_count: 0,
        pending_imports: Vec::new(),
        warnings: Vec::new(),
    };

    for mapping in mappings {
        let mod_dir = PathBuf::from(mapping.mod_dir.trim());
        if mapping.mod_dir.trim().is_empty() || !mod_dir.is_dir() {
            report.warnings.push(format!(
                "Mod directory for AppID {} does not exist on disk: '{}'",
                mapping.app_id,
                mod_dir.display()
            ));
            continue;
        }

        report.scanned_games += 1;

        let profile = db
            .get_game_profile(&mapping.profile_id)?
            .or(db.find_game_profile_by_app_id(mapping.app_id)?);
        let strategy = profile
            .as_ref()
            .map(|p| p.install_strategy)
            .unwrap_or(InstallStrategy::ExtractFolder);
        let allowed_exts: Vec<String> = profile
            .as_ref()
            .map(|p| {
                p.file_extensions
                    .iter()
                    .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
                    .filter(|e| !e.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let existing_mods = db.list_installed_mods(Some(mapping.app_id))?;
        let mut tracked_paths: HashSet<String> = HashSet::new();
        let mut active_tracked_ids: HashSet<String> = HashSet::new();
        let mut all_used_ids: HashSet<String> = HashSet::new();

        for m in &existing_mods {
            tracked_paths.insert(normalize_compare_path(&m.install_path));
            if let Some(desc) = &m.descriptor_path {
                tracked_paths.insert(normalize_compare_path(desc));
            }
            all_used_ids.insert(m.published_file_id.clone());
            // Keep active protection for IDs whose installed payload still exists on disk
            // (checking both enabled and .disabled path variants).
            if path_or_disabled_exists(Path::new(&m.install_path)) {
                active_tracked_ids.insert(m.published_file_id.clone());
            }
        }

        // Pre-scan Paradox top-level *.mod / *.mod.disabled files so we pair them with folders
        // instead of treating descriptor files as standalone mods.
        let is_paradox = strategy == InstallStrategy::ParadoxMod
            || profile
                .as_ref()
                .is_some_and(|p| p.generate_paradox_mod);
        let paradox_index = if is_paradox {
            index_paradox_descriptors(&mod_dir)
        } else {
            HashMap::new()
        };

        let read_dir = match fs::read_dir(&mod_dir) {
            Ok(rd) => rd,
            Err(err) => {
                report.warnings.push(format!(
                    "Unable to read mod directory '{}': {err}",
                    mod_dir.display()
                ));
                continue;
            }
        };

        let mut entries: Vec<PathBuf> = Vec::new();
        for item in read_dir.flatten() {
            entries.push(item.path());
        }
        entries.sort();

        for entry_path in entries {
            let Some(raw_name_os) = entry_path.file_name() else {
                continue;
            };
            let raw_name = raw_name_os.to_string_lossy().into_owned();
            if is_ignored_os_entry(&raw_name) {
                continue;
            }

            let is_junction = junction::exists(&entry_path).unwrap_or(false);
            let is_dir = is_junction || entry_path.is_dir();
            let is_file = !is_dir && entry_path.is_file();
            if !is_dir && !is_file {
                continue;
            }

            let (enabled_name, enabled_from_name) = strip_disabled_suffix(&raw_name);
            let lower_enabled_name = enabled_name.to_ascii_lowercase();

            // Skip Paradox descriptor files at top level; they are paired with their folder.
            if is_file && is_paradox && lower_enabled_name.ends_with(".mod") {
                continue;
            }

            if !matches_strategy_entry(strategy, &allowed_exts, is_dir, &lower_enabled_name) {
                continue;
            }

            report.discovered_count += 1;

            let norm_path = normalize_compare_path(&entry_path.to_string_lossy());
            if tracked_paths.contains(&norm_path) {
                report.already_tracked_count += 1;
                continue;
            }

            let paired_paradox = if is_dir && is_paradox {
                paradox_index.get(&lower_enabled_name)
            } else {
                None
            };

            let extracted = if is_dir {
                extract_dir_mod_metadata(&entry_path, enabled_name, paired_paradox)
            } else {
                extract_file_mod_metadata(enabled_name)
            };

            let (published_file_id, is_workshop_id) = match extracted.workshop_id {
                Some(wid) => {
                    if active_tracked_ids.contains(&wid) {
                        report.already_tracked_count += 1;
                        report.warnings.push(format!(
                            "Skipped '{}' (Workshop ID {wid} is already tracked in Library)",
                            raw_name
                        ));
                        continue;
                    }
                    active_tracked_ids.insert(wid.clone());
                    all_used_ids.insert(wid.clone());
                    (wid, true)
                }
                None => {
                    let local_id = make_local_synthetic_id(enabled_name, &mut all_used_ids);
                    (local_id, false)
                }
            };

            let enabled = paired_paradox
                .map(|p| p.enabled)
                .unwrap_or(enabled_from_name);
            let descriptor_path = paired_paradox.map(|p| p.descriptor_path.clone());
            let install_mode = if is_junction {
                InstallMode::Junction
            } else {
                InstallMode::Copy
            };
            let size_bytes = compute_path_size_bytes(&entry_path);
            let local_time_updated = compute_disk_mtime_secs(&entry_path);

            report.pending_imports.push(DiscoveredDiskMod {
                app_id: mapping.app_id,
                published_file_id,
                is_workshop_id,
                title: extracted.title,
                title_from_manifest: extracted.title_from_manifest,
                author: extracted.author,
                install_path: entry_path,
                install_mode,
                enabled,
                size_bytes,
                local_time_updated,
                descriptor_path,
            });
        }
    }

    Ok(report)
}

pub fn commit_discovered_mods(
    db: &Database,
    report: DiskScanReport,
    remote_items: &[WorkshopItemDetails],
) -> Result<ScanInstalledModsResult, AppError> {
    let remote_map: HashMap<&str, &WorkshopItemDetails> = remote_items
        .iter()
        .map(|item| (item.published_file_id.as_str(), item))
        .collect();

    let now = now_unix_secs();
    let mut imported_mods = Vec::with_capacity(report.pending_imports.len());
    let mut warnings = report.warnings;

    for cand in report.pending_imports {
        let remote = if cand.is_workshop_id {
            remote_map.get(cand.published_file_id.as_str()).copied()
        } else {
            None
        };

        let remote_matches_app =
            remote.is_some_and(|r| r.app_id == 0 || r.app_id == cand.app_id);
        let remote_valid = if remote_matches_app { remote } else { None };

        let title = match remote_valid {
            Some(r) if !r.title.trim().is_empty() && !cand.title_from_manifest => {
                r.title.trim().to_string()
            }
            Some(r) if !r.title.trim().is_empty() && cand.title.starts_with("Workshop #") => {
                r.title.trim().to_string()
            }
            _ => cand.title.clone(),
        };

        let author = if !cand.author.trim().is_empty() {
            cand.author.clone()
        } else {
            remote_valid
                .map(|r| r.author.trim().to_string())
                .unwrap_or_default()
        };

        let preview_url = remote_valid
            .map(|r| r.preview_url.trim().to_string())
            .unwrap_or_default();

        let dependencies = remote_valid
            .map(|r| r.children.clone())
            .unwrap_or_default();

        let local_time_updated = cand.local_time_updated;
        let remote_time_updated = remote_valid.map(|r| r.time_updated).unwrap_or(0);
        let update_available =
            cand.is_workshop_id && remote_time_updated > local_time_updated && local_time_updated > 0;

        let installed = InstalledMod {
            id: uuid::Uuid::new_v4().to_string(),
            published_file_id: cand.published_file_id.clone(),
            app_id: cand.app_id,
            title,
            author,
            preview_url,
            installed_version: local_time_updated,
            local_time_updated,
            remote_time_updated,
            update_available,
            install_path: cand.install_path.to_string_lossy().into_owned(),
            install_mode: cand.install_mode,
            enabled: cand.enabled,
            size_bytes: cand.size_bytes,
            dependencies,
            descriptor_path: cand
                .descriptor_path
                .map(|p| p.to_string_lossy().into_owned()),
            installed_at: now,
        };

        match db.upsert_installed_mod(&installed) {
            Ok(saved) => imported_mods.push(saved),
            Err(err) => warnings.push(format!(
                "Failed to import '{}' ({}): {err}",
                installed.title, installed.published_file_id
            )),
        }
    }

    Ok(ScanInstalledModsResult {
        scanned_games: report.scanned_games,
        discovered_count: report.discovered_count,
        imported_count: imported_mods.len(),
        already_tracked_count: report.already_tracked_count,
        imported_mods,
        warnings,
    })
}

pub fn scan_and_import_existing_mods_offline(
    db: &Database,
    app_id_filter: Option<u32>,
) -> Result<ScanInstalledModsResult, AppError> {
    let report = discover_untracked_disk_mods(db, app_id_filter)?;
    commit_discovered_mods(db, report, &[])
}

// --- Existing Mod Metadata Parsing Helpers ---

#[derive(Debug, Clone)]
struct ExtractedModMeta {
    workshop_id: Option<String>,
    title: String,
    title_from_manifest: bool,
    author: String,
}

fn normalize_compare_path(raw: &str) -> String {
    let normalized = raw.trim().replace('/', "\\");
    let trimmed = normalized.trim_end_matches('\\');
    let lower = trimmed.to_ascii_lowercase();
    lower
        .strip_suffix(".disabled")
        .unwrap_or(&lower)
        .to_string()
}

fn path_or_disabled_exists(path: &Path) -> bool {
    if fs::symlink_metadata(path).is_ok() {
        return true;
    }
    let raw = path.to_string_lossy();
    let alt = if let Some(stripped) = raw.strip_suffix(".disabled") {
        PathBuf::from(stripped)
    } else {
        PathBuf::from(format!("{raw}.disabled"))
    };
    fs::symlink_metadata(&alt).is_ok()
}

fn is_ignored_os_entry(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.is_empty()
        || lower.starts_with('.')
        || lower == "desktop.ini"
        || lower == "thumbs.db"
        || lower == "__macosx"
}

fn strip_disabled_suffix(name: &str) -> (&str, bool) {
    if name.len() > 9 && name[name.len() - 9..].eq_ignore_ascii_case(".disabled") {
        (&name[..name.len() - 9], false)
    } else {
        (name, true)
    }
}

fn matches_strategy_entry(
    strategy: InstallStrategy,
    allowed_exts: &[String],
    is_dir: bool,
    lower_enabled_name: &str,
) -> bool {
    match strategy {
        InstallStrategy::VpkCopy => !is_dir && lower_enabled_name.ends_with(".vpk"),
        InstallStrategy::SingleFile => {
            if is_dir {
                return false;
            }
            if !allowed_exts.is_empty() {
                return has_allowed_ext(lower_enabled_name, allowed_exts);
            }
            const JUNK_EXTS: &[&str] = &[
                ".txt", ".log", ".json", ".xml", ".ini", ".cfg", ".bak", ".tmp", ".md", ".mod",
            ];
            !JUNK_EXTS.iter().any(|ext| lower_enabled_name.ends_with(ext))
        }
        InstallStrategy::ExtractFolder
        | InstallStrategy::GmaExtract
        | InstallStrategy::ParadoxMod
        | InstallStrategy::ArmaAtMod => {
            if is_dir {
                true
            } else if !allowed_exts.is_empty() {
                has_allowed_ext(lower_enabled_name, allowed_exts)
            } else {
                false
            }
        }
    }
}

fn has_allowed_ext(lower_name: &str, allowed_exts: &[String]) -> bool {
    let Some(dot) = lower_name.rfind('.') else {
        return false;
    };
    let ext = &lower_name[dot + 1..];
    allowed_exts.iter().any(|allowed| allowed == ext)
}

fn read_text_prefix(path: &Path, max_bytes: usize) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; max_bytes];
    let n = file.read(&mut buf).ok()?;
    buf.truncate(n);
    let text = String::from_utf8_lossy(&buf).into_owned();
    Some(text.trim_start_matches('\u{FEFF}').to_string())
}

fn unescape_xml_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn index_paradox_descriptors(mod_dir: &Path) -> HashMap<String, ParadoxModMeta> {
    let mut index = HashMap::new();
    let Ok(rd) = fs::read_dir(mod_dir) else {
        return index;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let (enabled_name, enabled) = strip_disabled_suffix(&name);
        if !enabled_name.to_ascii_lowercase().ends_with(".mod") {
            continue;
        }
        if let Some(meta) = parse_paradox_mod_file(&path, enabled) {
            let key = meta.target_folder_lower.clone().unwrap_or_else(|| {
                enabled_name[..enabled_name.len() - 4].to_ascii_lowercase()
            });
            index.entry(key).or_insert(meta);
        }
    }
    index
}

fn parse_paradox_mod_file(path: &Path, enabled: bool) -> Option<ParadoxModMeta> {
    let text = read_text_prefix(path, 16 * 1024)?;
    let mut name = None;
    let mut remote_file_id = None;
    let mut target_folder_lower = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim().trim_matches('"').trim();
        if val.is_empty() {
            continue;
        }
        if key.eq_ignore_ascii_case("name") {
            name = Some(val.to_string());
        } else if key.eq_ignore_ascii_case("remote_file_id") && is_numeric_workshop_id(val) {
            remote_file_id = Some(val.to_string());
        } else if key.eq_ignore_ascii_case("path") {
            let clean = val.replace('\\', "/");
            if let Some(last) = clean.trim_end_matches('/').rsplit('/').next() {
                if !last.is_empty() {
                    target_folder_lower = Some(last.to_ascii_lowercase());
                }
            }
        }
    }

    Some(ParadoxModMeta {
        descriptor_path: path.to_path_buf(),
        enabled,
        name,
        remote_file_id,
        target_folder_lower,
    })
}

fn barotrauma_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?is)<contentpackage\b([^>]*)>").expect("valid barotrauma contentpackage regex")
    })
}

fn barotrauma_id_attr_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)\bsteamworkshopid\s*=\s*["']\s*(\d{5,15})\s*["']"#)
            .expect("valid steamworkshopid regex")
    })
}

fn barotrauma_name_attr_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)\bname\s*=\s*(?:"([^"]+)"|'([^']+)')"#).expect("valid name attr regex")
    })
}

fn parse_barotrauma_filelist_xml(dir: &Path) -> Option<(Option<String>, Option<String>)> {
    let path = dir.join("filelist.xml");
    if !path.is_file() {
        return None;
    }
    let text = read_text_prefix(&path, 16 * 1024)?;
    let tag_attrs = barotrauma_tag_regex()
        .captures(&text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())?;

    let workshop_id = barotrauma_id_attr_regex()
        .captures(tag_attrs)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());

    let name = barotrauma_name_attr_regex()
        .captures(tag_attrs)
        .and_then(|c| c.get(1).or_else(|| c.get(2)))
        .map(|m| unescape_xml_entities(m.as_str().trim()))
        .filter(|s| !s.is_empty());

    if workshop_id.is_none() && name.is_none() {
        None
    } else {
        Some((workshop_id, name))
    }
}

fn xml_tag_regex(tag: &str) -> Regex {
    Regex::new(&format!(r"(?is)<{tag}\b[^>]*>([^<]+)</{tag}>")).expect("valid xml tag regex")
}

fn parse_rimworld_about(dir: &Path) -> Option<(Option<String>, Option<String>, Option<String>)> {
    let about_dir = dir.join("About");
    if !about_dir.is_dir() {
        return None;
    }

    let mut workshop_id = None;
    let id_file = about_dir.join("PublishedFileId.txt");
    if id_file.is_file() {
        if let Some(txt) = read_text_prefix(&id_file, 128) {
            let trimmed = txt.trim();
            if is_numeric_workshop_id(trimmed) {
                workshop_id = Some(trimmed.to_string());
            }
        }
    }

    let mut name = None;
    let mut author = None;
    let about_xml = about_dir.join("About.xml");
    if about_xml.is_file() {
        if let Some(txt) = read_text_prefix(&about_xml, 32 * 1024) {
            name = xml_tag_regex("name")
                .captures(&txt)
                .and_then(|c| c.get(1))
                .map(|m| unescape_xml_entities(m.as_str().trim()))
                .filter(|s| !s.is_empty());
            author = xml_tag_regex("author")
                .captures(&txt)
                .and_then(|c| c.get(1))
                .map(|m| unescape_xml_entities(m.as_str().trim()))
                .filter(|s| !s.is_empty());
        }
    }

    if workshop_id.is_none() && name.is_none() && author.is_none() {
        None
    } else {
        Some((workshop_id, name, author))
    }
}

fn arma_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\bpublishedid\s*=\s*(\d{5,15})\s*;").expect("valid arma publishedid regex")
    })
}

fn arma_name_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)\bname\s*=\s*"([^"]+)"\s*;"#).expect("valid arma name regex")
    })
}

fn parse_arma_meta(dir: &Path) -> Option<(Option<String>, Option<String>)> {
    let mut workshop_id = None;
    let mut name = None;
    for filename in ["meta.cpp", "mod.cpp"] {
        let p = dir.join(filename);
        if !p.is_file() {
            continue;
        }
        let Some(txt) = read_text_prefix(&p, 16 * 1024) else {
            continue;
        };
        if workshop_id.is_none() {
            workshop_id = arma_id_regex()
                .captures(&txt)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string());
        }
        if name.is_none() {
            name = arma_name_regex()
                .captures(&txt)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().trim().to_string())
                .filter(|s| !s.is_empty());
        }
    }
    if workshop_id.is_none() && name.is_none() {
        None
    } else {
        Some((workshop_id, name))
    }
}

fn parse_zomboid_meta(dir: &Path) -> Option<(Option<String>, Option<String>)> {
    let mut workshop_id = None;
    let mut name = None;

    let workshop_txt = dir.join("workshop.txt");
    if workshop_txt.is_file() {
        if let Some(txt) = read_text_prefix(&workshop_txt, 16 * 1024) {
            for line in txt.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    let key = k.trim();
                    let val = v.trim();
                    if key.eq_ignore_ascii_case("id") && is_numeric_workshop_id(val) {
                        workshop_id = Some(val.to_string());
                    } else if key.eq_ignore_ascii_case("title") && !val.is_empty() {
                        name = Some(val.to_string());
                    }
                }
            }
        }
    }

    let mod_info = dir.join("mod.info");
    if mod_info.is_file() && name.is_none() {
        if let Some(txt) = read_text_prefix(&mod_info, 16 * 1024) {
            for line in txt.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    if k.trim().eq_ignore_ascii_case("name") && !v.trim().is_empty() {
                        name = Some(v.trim().to_string());
                        break;
                    }
                }
            }
        }
    }

    if workshop_id.is_none() && name.is_none() {
        None
    } else {
        Some((workshop_id, name))
    }
}

fn parse_json_manifest(dir: &Path) -> Option<(Option<String>, Option<String>, Option<String>)> {
    for filename in ["addon.json", "manifest.json", "mod.json", "info.json"] {
        let path = dir.join(filename);
        if !path.is_file() {
            continue;
        }
        let Some(txt) = read_text_prefix(&path, 64 * 1024) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&txt) else {
            continue;
        };
        let Some(obj) = val.as_object() else {
            continue;
        };

        let title = obj
            .get("title")
            .or_else(|| obj.get("name"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let author = obj
            .get("author")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let workshop_id = [
            "publishedFileId",
            "published_file_id",
            "steamWorkshopId",
            "steam_workshop_id",
            "workshopId",
            "workshop_id",
        ]
        .iter()
        .find_map(|key| {
            let v = obj.get(*key)?;
            let raw = match v {
                serde_json::Value::String(s) => s.trim().to_string(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => return None,
            };
            is_numeric_workshop_id(&raw).then_some(raw)
        });

        if workshop_id.is_some() || title.is_some() || author.is_some() {
            return Some((workshop_id, title, author));
        }
    }
    None
}

fn parse_generic_id_file(dir: &Path) -> Option<String> {
    for filename in [
        "publishedfileid.txt",
        "workshop_id.txt",
        "steam_workshop_id.txt",
        "steamworkshopid.txt",
    ] {
        let p = dir.join(filename);
        if p.is_file() {
            if let Some(txt) = read_text_prefix(&p, 128) {
                let trimmed = txt.trim();
                if is_numeric_workshop_id(trimmed) {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

fn filename_id_token_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:^|[\s_\-\(\[\.#])(\d{7,15})(?:$|[\s_\-\)\]\.])")
            .expect("valid filename workshop id regex")
    })
}

fn parse_name_heuristics(clean_stem: &str) -> (Option<String>, String) {
    let trimmed = clean_stem.trim().trim_start_matches('@').trim();
    if (7..=15).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return (Some(trimmed.to_string()), format!("Workshop #{trimmed}"));
    }

    let mut matched_id: Option<String> = None;
    for cap in filename_id_token_regex().captures_iter(trimmed) {
        if let Some(m) = cap.get(1) {
            matched_id = Some(m.as_str().to_string());
        }
    }

    let mut readable = trimmed.to_string();
    if let Some(id) = &matched_id {
        if let Some(rest) = readable.strip_prefix("workshop-") {
            readable = rest.to_string();
        } else if let Some(rest) = readable.strip_prefix("workshop_") {
            readable = rest.to_string();
        }
        readable = readable.replace(id, " ");
    }

    let cleaned_title: String = readable
        .chars()
        .map(|c| match c {
            '_' | '(' | ')' | '[' | ']' => ' ',
            other => other,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| matches!(c, '-' | '.' | '_' | ' '))
        .to_string();

    let final_title = if !cleaned_title.is_empty() {
        cleaned_title
    } else if let Some(id) = &matched_id {
        format!("Workshop #{id}")
    } else {
        trimmed.to_string()
    };

    (matched_id, final_title)
}

fn extract_dir_mod_metadata(
    dir: &Path,
    enabled_folder_name: &str,
    paired_paradox: Option<&ParadoxModMeta>,
) -> ExtractedModMeta {
    let mut workshop_id: Option<String> = None;
    let mut title: Option<String> = None;
    let mut author: Option<String> = None;

    // 1. Barotrauma filelist.xml
    if let Some((wid, name)) = parse_barotrauma_filelist_xml(dir) {
        if wid.is_some() {
            workshop_id = wid;
        }
        if name.is_some() {
            title = name;
        }
    }

    // 2. Paradox descriptor (.mod paired outside or descriptor.mod inside)
    if let Some(pmeta) = paired_paradox {
        if workshop_id.is_none() {
            workshop_id = pmeta.remote_file_id.clone();
        }
        if title.is_none() {
            title = pmeta.name.clone();
        }
    }
    let inner_desc = dir.join("descriptor.mod");
    if (workshop_id.is_none() || title.is_none()) && inner_desc.is_file() {
        if let Some(pmeta) = parse_paradox_mod_file(&inner_desc, true) {
            if workshop_id.is_none() {
                workshop_id = pmeta.remote_file_id;
            }
            if title.is_none() {
                title = pmeta.name;
            }
        }
    }

    // 3. RimWorld About/PublishedFileId.txt & About/About.xml
    if workshop_id.is_none() || title.is_none() || author.is_none() {
        if let Some((wid, name, auth)) = parse_rimworld_about(dir) {
            if workshop_id.is_none() {
                workshop_id = wid;
            }
            if title.is_none() {
                title = name;
            }
            if author.is_none() {
                author = auth;
            }
        }
    }

    // 4. Arma 3 meta.cpp / mod.cpp
    if workshop_id.is_none() || title.is_none() {
        if let Some((wid, name)) = parse_arma_meta(dir) {
            if workshop_id.is_none() {
                workshop_id = wid;
            }
            if title.is_none() {
                title = name;
            }
        }
    }

    // 5. Project Zomboid workshop.txt / mod.info
    if workshop_id.is_none() || title.is_none() {
        if let Some((wid, name)) = parse_zomboid_meta(dir) {
            if workshop_id.is_none() {
                workshop_id = wid;
            }
            if title.is_none() {
                title = name;
            }
        }
    }

    // 6. Generic JSON manifests (GMod addon.json, manifest.json, mod.json, info.json)
    if workshop_id.is_none() || title.is_none() || author.is_none() {
        if let Some((wid, name, auth)) = parse_json_manifest(dir) {
            if workshop_id.is_none() {
                workshop_id = wid;
            }
            if title.is_none() {
                title = name;
            }
            if author.is_none() {
                author = auth;
            }
        }
    }

    // 7. Generic Workshop ID text file
    if workshop_id.is_none() {
        workshop_id = parse_generic_id_file(dir);
    }

    // 8. Folder name heuristics
    let (name_wid, fallback_title) = parse_name_heuristics(enabled_folder_name);
    if workshop_id.is_none() {
        workshop_id = name_wid;
    }

    let (final_title, title_from_manifest) = match title {
        Some(t) => (t, true),
        None => (fallback_title, false),
    };

    ExtractedModMeta {
        workshop_id,
        title: final_title,
        title_from_manifest,
        author: author.unwrap_or_default(),
    }
}

fn extract_file_mod_metadata(enabled_file_name: &str) -> ExtractedModMeta {
    let stem = Path::new(enabled_file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(enabled_file_name);
    let (workshop_id, title) = parse_name_heuristics(stem);
    ExtractedModMeta {
        workshop_id,
        title,
        title_from_manifest: false,
        author: String::new(),
    }
}

fn make_local_synthetic_id(raw_name: &str, used_ids: &mut HashSet<String>) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw_name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('_');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('_');
    let base = if slug.is_empty() {
        "local:mod".to_string()
    } else {
        let truncated: String = slug.chars().take(64).collect();
        format!("local:{truncated}")
    };

    if used_ids.insert(base.clone()) {
        return base;
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base}_{n}");
        if used_ids.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

fn system_time_to_unix_secs(st: std::time::SystemTime) -> i64 {
    st.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

fn compute_disk_mtime_secs(path: &Path) -> i64 {
    let now = now_unix_secs();
    let mut latest = fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(system_time_to_unix_secs)
        .unwrap_or(0);

    if path.is_dir() {
        if let Ok(rd) = fs::read_dir(path) {
            for entry in rd.flatten().take(64) {
                if let Ok(meta) = entry.metadata() {
                    if let Ok(modified) = meta.modified() {
                        latest = latest.max(system_time_to_unix_secs(modified));
                    }
                }
            }
        }
    }

    latest.min(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_name_heuristics_handles_common_workshop_folder_patterns() {
        assert_eq!(
            parse_name_heuristics("2776270649"),
            (Some("2776270649".into()), "Workshop #2776270649".into())
        );
        assert_eq!(
            parse_name_heuristics("Neurotrauma_2776270649"),
            (Some("2776270649".into()), "Neurotrauma".into())
        );
        assert_eq!(
            parse_name_heuristics("workshop-3123456789"),
            (Some("3123456789".into()), "Workshop #3123456789".into())
        );
        assert_eq!(
            parse_name_heuristics("BaroTraumatic (2518816103)"),
            (Some("2518816103".into()), "BaroTraumatic".into())
        );
        // Short 4-digit years/versions should NOT be mistaken for Steam Workshop IDs
        assert_eq!(
            parse_name_heuristics("My_Custom_Sub_2025"),
            (None, "My Custom Sub 2025".into())
        );
    }

    #[test]
    fn strip_loader_wrapper_unwraps_bepinex_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("BepInEx").join("plugins").join("MyMod");
        let nested = target.join("BepInEx").join("plugins");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("Foo.dll"), b"x").unwrap();

        strip_loader_wrapper(&target).unwrap();

        assert!(target.join("Foo.dll").is_file());
        assert!(!target.join("BepInEx").exists());
    }

    #[test]
    fn strip_loader_wrapper_leaves_normal_layout_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("BepInEx").join("plugins").join("MyMod");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("Foo.dll"), b"x").unwrap();
        fs::write(target.join("readme.txt"), b"y").unwrap();

        strip_loader_wrapper(&target).unwrap();

        assert!(target.join("Foo.dll").is_file());
        assert!(target.join("readme.txt").is_file());
    }

    #[test]
    fn parse_barotrauma_filelist_extracts_id_and_unescaped_name() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join("filelist.xml"),
            "\u{FEFF}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<contentpackage name=\"Lua &amp; CsForBarotrauma\" modversion=\"1.0\" steamworkshopid=\"2559634234\">\n</contentpackage>",
        )
        .unwrap();

        let parsed = parse_barotrauma_filelist_xml(tmp.path()).unwrap();
        assert_eq!(parsed.0.as_deref(), Some("2559634234"));
        assert_eq!(parsed.1.as_deref(), Some("Lua & CsForBarotrauma"));
    }
}
