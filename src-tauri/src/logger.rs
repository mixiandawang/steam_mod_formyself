use serde::Serialize;
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const RING_CAPACITY: usize = 500;
const LOG_FILE_NAME: &str = "app.log";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub timestamp_ms: i64,
    pub level: String,
    pub target: String,
    pub message: String,
}

struct Sink {
    dir: PathBuf,
    file: Option<File>,
    ring: VecDeque<LogEntry>,
}

static SINK: OnceLock<Mutex<Sink>> = OnceLock::new();

pub fn init(data_dir: &Path) {
    let dir = data_dir.join("logs");
    let _ = fs::create_dir_all(&dir);
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LOG_FILE_NAME))
        .ok();

    let _ = SINK.set(Mutex::new(Sink {
        dir,
        file,
        ring: VecDeque::new(),
    }));

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log("error", "panic", &format!("{info}"));
        default_hook(info);
    }));

    log("info", "app", "logger initialised");
}

pub fn log(level: &str, target: &str, message: &str) {
    let entry = LogEntry {
        timestamp_ms: chrono::Utc::now().timestamp_millis(),
        level: level.to_string(),
        target: target.to_string(),
        message: message.to_string(),
    };

    eprintln!("[{level}][{target}] {message}");

    let Some(sink) = SINK.get() else { return };
    let Ok(mut sink) = sink.lock() else { return };

    let flat = message.replace(['\r', '\n'], " ");
    let line = format!(
        "{},{},{},{}\n",
        entry.timestamp_ms, entry.level, entry.target, flat
    );
    if let Some(file) = sink.file.as_mut() {
        let _ = file.write_all(line.as_bytes());
        let _ = file.flush();
    }

    if sink.ring.len() >= RING_CAPACITY {
        sink.ring.pop_front();
    }
    sink.ring.push_back(entry);
}

pub fn info(target: &str, message: &str) {
    log("info", target, message);
}

pub fn warn(target: &str, message: &str) {
    log("warn", target, message);
}

pub fn error(target: &str, message: &str) {
    log("error", target, message);
}

pub fn recent(limit: usize) -> Vec<LogEntry> {
    let Some(sink) = SINK.get() else {
        return Vec::new();
    };
    let Ok(sink) = sink.lock() else {
        return Vec::new();
    };
    let take = limit.min(sink.ring.len());
    sink.ring
        .iter()
        .skip(sink.ring.len() - take)
        .cloned()
        .collect()
}

pub fn clear() {
    let Some(sink) = SINK.get() else { return };
    let Ok(mut sink) = sink.lock() else { return };
    sink.ring.clear();
    let path = sink.dir.join(LOG_FILE_NAME);
    sink.file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&path)
        .ok();
}

pub fn log_path() -> String {
    SINK.get()
        .and_then(|sink| sink.lock().ok().map(|s| s.dir.join(LOG_FILE_NAME)))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}
