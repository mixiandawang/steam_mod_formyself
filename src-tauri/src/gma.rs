use crate::error::AppError;
use serde_json::json;
use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{BufReader, Write};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct GmaSummary {
    pub name: String,
    pub description: String,
    pub author: String,
    pub steam_id: u64,
    pub timestamp: u64,
    pub addon_version: i32,
    pub files_extracted: usize,
    pub total_bytes: u64,
}

#[derive(Debug)]
struct GmaEntry {
    rel_path: PathBuf,
    size: usize,
    _crc: u32,
}

pub fn extract_gma_file(src_path: &Path, dest_dir: &Path) -> Result<GmaSummary, AppError> {
    let bytes = fs::read(src_path)?;
    extract_gma_bytes(&bytes, dest_dir)
}

pub fn extract_gma_bytes(bytes: &[u8], dest_dir: &Path) -> Result<GmaSummary, AppError> {
    let raw: Cow<'_, [u8]> = if bytes.starts_with(b"GMAD") {
        Cow::Borrowed(bytes)
    } else {
        let mut reader = BufReader::new(bytes);
        let mut decompressed = Vec::new();
        lzma_rs::lzma_decompress(&mut reader, &mut decompressed).map_err(|e| {
            AppError::Gma(format!(
                "Input is neither a valid GMAD archive nor LZMA-compressed GMAD: {e}"
            ))
        })?;
        if !decompressed.starts_with(b"GMAD") {
            return Err(AppError::Gma(
                "Decompressed LZMA payload does not begin with GMAD magic".into(),
            ));
        }
        Cow::Owned(decompressed)
    };

    let mut cursor = SliceCursor::new(&raw);

    let magic = cursor.read_exact(4)?;
    if magic != b"GMAD" {
        return Err(AppError::Gma("Invalid GMAD magic header".into()));
    }

    let version = cursor.read_u8()?;
    if !(1..=3).contains(&version) {
        return Err(AppError::Gma(format!(
            "Unsupported GMAD format version: {version} (expected 1..=3)"
        )));
    }

    let steam_id = cursor.read_u64_le()?;
    let timestamp = cursor.read_u64_le()?;

    if version > 1 {
        loop {
            let required = cursor.read_cstring()?;
            if required.is_empty() {
                break;
            }
        }
    }

    let name = cursor.read_cstring()?;
    let description = cursor.read_cstring()?;
    let author = cursor.read_cstring()?;
    let addon_version = cursor.read_i32_le()?;

    let mut entries = Vec::new();
    loop {
        let file_number = cursor.read_u32_le()?;
        if file_number == 0 {
            break;
        }
        let rel_path_str = cursor.read_cstring()?;
        let rel_path = sanitize_gma_rel_path(&rel_path_str)?;
        let size_i64 = cursor.read_i64_le()?;
        if size_i64 < 0 {
            return Err(AppError::Gma(format!(
                "Negative file size ({size_i64}) for GMAD entry '{rel_path_str}'"
            )));
        }
        let size = usize::try_from(size_i64)
            .map_err(|_| AppError::Gma(format!("GMAD entry size overflow: {size_i64}")))?;
        let crc = cursor.read_u32_le()?;
        entries.push(GmaEntry {
            rel_path,
            size,
            _crc: crc,
        });
    }

    fs::create_dir_all(dest_dir)?;

    let mut files_extracted = 0usize;
    let mut total_bytes = 0u64;
    let mut has_addon_json = false;

    for entry in entries {
        let payload = cursor.read_exact(entry.size)?;
        let out_path = dest_dir.join(&entry.rel_path);
        if entry
            .rel_path
            .to_string_lossy()
            .eq_ignore_ascii_case("addon.json")
        {
            has_addon_json = true;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out_file = File::create(&out_path)?;
        out_file.write_all(payload)?;
        files_extracted += 1;
        total_bytes = total_bytes.saturating_add(entry.size as u64);
    }

    let addon_json_path = dest_dir.join("addon.json");
    if !has_addon_json && !addon_json_path.exists() {
        let addon_json = build_addon_json(&name, &description, &author);
        let serialized = serde_json::to_string_pretty(&addon_json)?;
        let mut f = File::create(&addon_json_path)?;
        f.write_all(serialized.as_bytes())?;
        f.write_all(b"\n")?;
    }

    Ok(GmaSummary {
        name,
        description,
        author,
        steam_id,
        timestamp,
        addon_version,
        files_extracted,
        total_bytes,
    })
}

fn build_addon_json(name: &str, description: &str, author: &str) -> serde_json::Value {
    if let Ok(serde_json::Value::Object(mut obj)) = serde_json::from_str::<serde_json::Value>(description) {
        obj.entry("title".to_string())
            .or_insert_with(|| json!(name));
        if !author.is_empty() {
            obj.entry("author".to_string())
                .or_insert_with(|| json!(author));
        }
        obj.entry("type".to_string())
            .or_insert_with(|| json!("ServerContent"));
        obj.entry("tags".to_string()).or_insert_with(|| json!([]));
        serde_json::Value::Object(obj)
    } else {
        json!({
            "title": name,
            "description": description,
            "author": author,
            "type": "ServerContent",
            "tags": []
        })
    }
}

fn sanitize_gma_rel_path(raw: &str) -> Result<PathBuf, AppError> {
    if raw.contains('\0') {
        return Err(AppError::Gma(
            "GMAD entry path contains invalid NUL byte".into(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Gma("GMAD entry path cannot be empty".into()));
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(AppError::Gma(format!(
            "GMAD entry path '{raw}' cannot be rooted"
        )));
    }
    if has_windows_drive_prefix(trimmed) {
        return Err(AppError::Gma(format!(
            "GMAD entry path '{raw}' contains forbidden drive prefix"
        )));
    }

    let normalized = trimmed.replace('\\', "/");
    let mut clean = PathBuf::new();
    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(AppError::Gma(format!(
                "GMAD entry path '{raw}' contains forbidden traversal component '..'"
            )));
        }
        if segment.contains(':') {
            return Err(AppError::Gma(format!(
                "GMAD entry path '{raw}' contains forbidden ':' character"
            )));
        }
        clean.push(segment);
    }

    if clean.as_os_str().is_empty() {
        return Err(AppError::Gma(format!(
            "GMAD entry path '{raw}' resolved to empty path"
        )));
    }

    for comp in clean.components() {
        match comp {
            Component::Normal(_) => {}
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::Gma(format!(
                    "GMAD entry path '{raw}' contains unsafe path component"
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

struct SliceCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> SliceCursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], AppError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| AppError::Gma("GMAD offset overflow".into()))?;
        if end > self.data.len() {
            return Err(AppError::Gma(format!(
                "Unexpected EOF in GMAD stream at offset {} (needed {len} bytes)",
                self.pos
            )));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, AppError> {
        Ok(self.read_exact(1)?[0])
    }

    fn read_u32_le(&mut self) -> Result<u32, AppError> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32_le(&mut self) -> Result<i32, AppError> {
        let b = self.read_exact(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64_le(&mut self) -> Result<u64, AppError> {
        let b = self.read_exact(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_i64_le(&mut self) -> Result<i64, AppError> {
        let b = self.read_exact(8)?;
        Ok(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_cstring(&mut self) -> Result<String, AppError> {
        let remaining = &self.data[self.pos..];
        let nul_pos = remaining
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| AppError::Gma("Unterminated string in GMAD header".into()))?;
        let text = String::from_utf8_lossy(&remaining[..nul_pos]).into_owned();
        self.pos += nul_pos + 1;
        Ok(text)
    }
}
