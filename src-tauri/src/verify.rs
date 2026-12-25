//! Staged-file integrity checks.
//!
//! Every finished download is verified before it is handed to the installer:
//! the byte count must match what the server announced, a SHA-256 digest is
//! computed for the log / modlist record, and archives are opened once so a
//! truncated `.zip` / `.gma` is reported as a download problem instead of
//! surfacing later as a cryptic extraction error.

use crate::archive::{detect_archive_kind, ArchiveKind};
use crate::error::AppError;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;

// ------------------------------------------------------------------- SHA-256

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Streaming SHA-256 so multi-hundred-MB downloads are hashed without loading
/// the whole file into memory.
pub struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buffered: usize,
    total_len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: [0u8; 64],
            buffered: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);

        if self.buffered > 0 {
            let take = (64 - self.buffered).min(data.len());
            self.buffer[self.buffered..self.buffered + take].copy_from_slice(&data[..take]);
            self.buffered += take;
            data = &data[take..];
            if self.buffered == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.buffered = 0;
            }
        }

        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }

        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buffered = data.len();
        }
    }

    pub fn finish_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buffered != 56 {
            self.update(&[0x00]);
        }
        self.update(&bit_len.to_be_bytes());
        debug_assert_eq!(self.buffered, 0);

        let mut out = String::with_capacity(64);
        for word in self.state {
            out.push_str(&format!("{word:08x}"));
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let mut a = self.state[0];
        let mut b = self.state[1];
        let mut c = self.state[2];
        let mut d = self.state[3];
        let mut e = self.state[4];
        let mut f = self.state[5];
        let mut g = self.state[6];
        let mut h = self.state[7];

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

pub fn sha256_hex_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finish_hex()
}

pub fn sha256_hex_file(path: &Path) -> Result<String, AppError> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finish_hex())
}

// -------------------------------------------------------------- Verification

/// What kind of payload a staged file looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayloadKind {
    Zip,
    SevenZ,
    TarGz,
    Gma,
    Other,
}

impl PayloadKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PayloadKind::Zip => "zip",
            PayloadKind::SevenZ => "7z",
            PayloadKind::TarGz => "tar.gz",
            PayloadKind::Gma => "gma",
            PayloadKind::Other => "bin",
        }
    }
}

pub struct StagedVerify {
    pub bytes: u64,
    pub sha256: String,
    pub kind: PayloadKind,
    /// False when an archive could not be opened (usually a truncated download).
    pub structure_ok: bool,
    pub problem: Option<String>,
}

pub fn detect_payload_kind(path: &Path) -> PayloadKind {
    match detect_archive_kind(path) {
        Some(ArchiveKind::Zip) => PayloadKind::Zip,
        Some(ArchiveKind::SevenZ) => PayloadKind::SevenZ,
        Some(ArchiveKind::TarGz) => PayloadKind::TarGz,
        None => {
            if has_gma_magic(path) {
                PayloadKind::Gma
            } else {
                PayloadKind::Other
            }
        }
    }
}

fn has_gma_magic(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 4];
    matches!(file.read_exact(&mut header), Ok(())) && &header == b"GMAD"
}

/// Opens ZIP payloads so a half-downloaded archive fails here with a clear
/// message. Other formats are validated by magic bytes only (cheap).
fn check_structure(path: &Path, kind: PayloadKind) -> (bool, Option<String>) {
    match kind {
        PayloadKind::Zip => {
            let file = match File::open(path) {
                Ok(file) => file,
                Err(err) => return (false, Some(err.to_string())),
            };
            match zip::ZipArchive::new(file) {
                Ok(mut archive) => {
                    let count = archive.len();
                    for index in 0..count {
                        // Reading the entry header of every member catches a
                        // truncated central directory / missing payload.
                        if let Err(err) = archive.by_index(index) {
                            return (
                                false,
                                Some(format!("ZIP 第 {} 个条目无法读取：{err}", index + 1)),
                            );
                        }
                    }
                    (true, None)
                }
                Err(err) => (false, Some(format!("ZIP 结构损坏：{err}"))),
            }
        }
        PayloadKind::Gma => {
            let len = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            if len < 28 {
                (false, Some("GMA 头部不完整".into()))
            } else {
                (true, None)
            }
        }
        PayloadKind::SevenZ | PayloadKind::TarGz => (true, None),
        PayloadKind::Other => (true, None),
    }
}

/// Computes digest + structure health for a staged file.
///
/// `expected_bytes` (from `Content-Length` / `Content-Range`) is enforced when
/// greater than zero; a mismatch is reported in `problem`.
pub fn verify_staged_file(
    path: &Path,
    expected_bytes: Option<u64>,
) -> Result<StagedVerify, AppError> {
    let bytes = fs::metadata(path)?.len();
    let kind = detect_payload_kind(path);
    let sha256 = sha256_hex_file(path)?;
    let (structure_ok, mut problem) = check_structure(path, kind);

    if let Some(expected) = expected_bytes.filter(|value| *value > 0) {
        if bytes != expected {
            problem = Some(format!(
                "大小不匹配：收到 {bytes} 字节，服务器声明 {expected} 字节"
            ));
        }
    }

    Ok(StagedVerify {
        bytes,
        sha256,
        kind,
        structure_ok,
        problem,
    })
}

/// Fails with a user-facing (bilingual) message when a staged payload is broken.
pub fn ensure_staged_ok(path: &Path, expected_bytes: Option<u64>) -> Result<StagedVerify, AppError> {
    let report = verify_staged_file(path, expected_bytes)?;
    if let Some(problem) = &report.problem {
        return Err(AppError::Parse(format!(
            "下载文件校验失败（{}）：{problem} / Download verification failed: {problem}",
            path.display()
        )));
    }
    if !report.structure_ok {
        return Err(AppError::Parse(format!(
            "下载文件不完整（{}）：压缩包结构无法读取，请重新下载 / Corrupted archive, please re-download: {}",
            path.display(),
            path.display()
        )));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let long = vec![b'a'; 1000];
        assert_eq!(
            sha256_hex_bytes(&long),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }

    #[test]
    fn sha256_produces_same_digest_in_chunks() {
        let data: Vec<u8> = (0u8..=255).cycle().take(70000).collect();
        let whole = sha256_hex_bytes(&data);
        let mut hasher = Sha256::new();
        for chunk in data.chunks(97) {
            hasher.update(chunk);
        }
        assert_eq!(whole, hasher.finish_hex());
    }

    #[test]
    fn broken_zip_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.zip");
        let mut file = File::create(&path).unwrap();
        file.write_all(b"PK\x03\x04not-a-real-zip").unwrap();
        drop(file);

        let report = verify_staged_file(&path, None).unwrap();
        assert_eq!(report.kind, PayloadKind::Zip);
        assert!(!report.structure_ok || report.problem.is_some());
        assert!(ensure_staged_ok(&path, None).is_err());
    }
}
