use crate::error::AppError;
use flate2::read::GzDecoder;
use sevenz_rust2::{ArchiveReader, Password};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};
use tar::{Archive, EntryType};
use zip::ZipArchive;

pub fn sanitize_relative_path(raw: &str) -> Result<PathBuf, AppError> {
    if raw.contains('\0') {
        return Err(AppError::Archive(
            "Archive entry path contains invalid NUL byte".into(),
        ));
    }

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Archive("Archive entry path cannot be empty".into()));
    }

    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(AppError::Archive(format!(
            "Unsafe rooted archive entry path: '{raw}'"
        )));
    }

    if has_windows_drive_prefix(trimmed) {
        return Err(AppError::Archive(format!(
            "Unsafe drive-prefixed archive entry path: '{raw}'"
        )));
    }

    let normalized = trimmed.replace('\\', "/");
    let mut clean = PathBuf::new();

    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(AppError::Archive(format!(
                "Zip-slip traversal '..' rejected in archive entry: '{raw}'"
            )));
        }
        if segment.contains(':') {
            return Err(AppError::Archive(format!(
                "Unsafe ':' component rejected in archive entry: '{raw}'"
            )));
        }
        clean.push(segment);
    }

    if clean.as_os_str().is_empty() {
        return Err(AppError::Archive(format!(
            "Archive entry path '{raw}' resolved to empty path"
        )));
    }

    for comp in clean.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::Archive(format!(
                    "Unsafe path component rejected in archive entry: '{raw}'"
                )));
            }
        }
    }

    Ok(clean)
}

fn has_windows_drive_prefix(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn is_dot_only(raw: &str) -> bool {
    let normalized = raw.trim().replace('\\', "/");
    let trimmed = normalized.trim_matches('/');
    trimmed.is_empty() || trimmed == "."
}

pub fn extract_zip(archive_path: &Path, dest_dir: &Path) -> Result<usize, AppError> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(BufReader::new(file))?;
    fs::create_dir_all(dest_dir)?;

    let mut extracted_files = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let raw_name = entry.name().to_string();

        if is_dot_only(&raw_name) {
            continue;
        }

        let rel_path = sanitize_relative_path(&raw_name)?;
        let out_path = dest_dir.join(&rel_path);

        if entry.is_dir() || raw_name.ends_with('/') || raw_name.ends_with('\\') {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out_file = File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out_file)?;
            extracted_files += 1;
        }
    }

    Ok(extracted_files)
}

pub fn extract_tar_gz(archive_path: &Path, dest_dir: &Path) -> Result<usize, AppError> {
    let file = File::open(archive_path)?;
    let decoder = GzDecoder::new(BufReader::new(file));
    let mut archive = Archive::new(decoder);
    fs::create_dir_all(dest_dir)?;

    let mut extracted_files = 0usize;
    for entry_res in archive.entries()? {
        let mut entry = entry_res?;
        let raw_path = entry.path()?.to_string_lossy().into_owned();

        if is_dot_only(&raw_path) {
            continue;
        }

        let rel_path = sanitize_relative_path(&raw_path)?;
        let out_path = dest_dir.join(&rel_path);
        let entry_type = entry.header().entry_type();

        match entry_type {
            EntryType::Directory => {
                fs::create_dir_all(&out_path)?;
            }
            EntryType::Regular | EntryType::Continuous => {
                if let Some(parent) = out_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out_file = File::create(&out_path)?;
                std::io::copy(&mut entry, &mut out_file)?;
                extracted_files += 1;
            }
            EntryType::Symlink | EntryType::Link => {
                return Err(AppError::Archive(format!(
                    "Unsafe link entry rejected in tar archive: '{raw_path}'"
                )));
            }
            _ => {}
        }
    }

    Ok(extracted_files)
}

pub fn extract_7z(archive_path: &Path, dest_dir: &Path) -> Result<usize, AppError> {
    let file = File::open(archive_path)?;
    let mut reader = ArchiveReader::new(BufReader::new(file), Password::empty())
        .map_err(|e| AppError::Archive(format!("Failed to open 7z archive: {e}")))?;

    fs::create_dir_all(dest_dir)?;

    let mut extracted_files = 0usize;
    let mut callback_err: Option<AppError> = None;

    let run_res = reader.for_each_entries(|entry, reader_stream| {
        let raw_name = entry.name();
        if is_dot_only(raw_name) {
            return Ok(true);
        }

        let rel_path = match sanitize_relative_path(raw_name) {
            Ok(p) => p,
            Err(err) => {
                callback_err = Some(err);
                return Ok(false);
            }
        };

        let out_path = dest_dir.join(&rel_path);
        if entry.is_directory() {
            if let Err(io_err) = fs::create_dir_all(&out_path) {
                callback_err = Some(AppError::Io(io_err));
                return Ok(false);
            }
        } else {
            if let Some(parent) = out_path.parent() {
                if let Err(io_err) = fs::create_dir_all(parent) {
                    callback_err = Some(AppError::Io(io_err));
                    return Ok(false);
                }
            }
            let mut out_file = match File::create(&out_path) {
                Ok(f) => f,
                Err(io_err) => {
                    callback_err = Some(AppError::Io(io_err));
                    return Ok(false);
                }
            };
            if let Err(io_err) = std::io::copy(reader_stream, &mut out_file) {
                callback_err = Some(AppError::Io(io_err));
                return Ok(false);
            }
            extracted_files += 1;
        }

        Ok(true)
    });

    if let Some(err) = callback_err {
        return Err(err);
    }

    run_res.map_err(|e| AppError::Archive(format!("Failed to extract 7z archive: {e}")))?;

    Ok(extracted_files)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    TarGz,
    SevenZ,
}

pub fn detect_archive_kind(archive_path: &Path) -> Option<ArchiveKind> {
    let lower_name = archive_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if lower_name.ends_with(".tar.gz") || lower_name.ends_with(".tgz") {
        return Some(ArchiveKind::TarGz);
    }
    if lower_name.ends_with(".zip") {
        return Some(ArchiveKind::Zip);
    }
    if lower_name.ends_with(".7z") {
        return Some(ArchiveKind::SevenZ);
    }

    // Fallback to magic bytes when filename lacks a recognized archive extension (e.g. `.bin`)
    if let Ok(mut file) = File::open(archive_path) {
        let mut header = [0u8; 6];
        if let Ok(n) = file.read(&mut header) {
            if n >= 6 && header[..6] == [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C] {
                return Some(ArchiveKind::SevenZ);
            }
            if n >= 4
                && (header[..4] == [0x50, 0x4B, 0x03, 0x04]
                    || header[..4] == [0x50, 0x4B, 0x05, 0x06]
                    || header[..4] == [0x50, 0x4B, 0x07, 0x08])
            {
                return Some(ArchiveKind::Zip);
            }
            if n >= 2 && header[..2] == [0x1F, 0x8B] {
                return Some(ArchiveKind::TarGz);
            }
        }
    }

    None
}

pub fn extract_archive_if_supported(
    archive_path: &Path,
    dest_dir: &Path,
) -> Result<bool, AppError> {
    match detect_archive_kind(archive_path) {
        Some(ArchiveKind::Zip) => {
            extract_zip(archive_path, dest_dir)?;
            Ok(true)
        }
        Some(ArchiveKind::TarGz) => {
            extract_tar_gz(archive_path, dest_dir)?;
            Ok(true)
        }
        Some(ArchiveKind::SevenZ) => {
            extract_7z(archive_path, dest_dir)?;
            Ok(true)
        }
        None => Ok(false),
    }
}
