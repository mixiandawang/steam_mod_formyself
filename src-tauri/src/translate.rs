use crate::error::AppError;
use serde::Deserialize;

const MYMEMORY_URL: &str = "https://api.mymemory.translated.net/get";
// `translate.googleapis.com/translate_a/single` answers HTTP 429 from ordinary
// residential/proxied IPs, while this endpoint still serves plain JSON.
const GOOGLE_URL: &str = "https://clients5.google.com/translate_a/t";
const MAX_CHUNK_CHARS: usize = 450;

/// Which backend to use. `auto` keeps the current behaviour (MyMemory, then Google).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Auto,
    MyMemory,
    Google,
    Off,
}

impl Engine {
    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "disabled" => Engine::Off,
            "mymemory" => Engine::MyMemory,
            "google" => Engine::Google,
            _ => Engine::Auto,
        }
    }
}

/// Stable FNV-1a hash so cached translations survive restarts and upgrades.
pub fn cache_key(target: &str, text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in target.as_bytes().iter().chain([0u8].iter()).chain(text.as_bytes()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Translates plain text using the configured engine.
pub async fn translate_text(
    client: &reqwest::Client,
    text: &str,
    target: &str,
    engine: Engine,
) -> Result<String, AppError> {
    let cleaned = text.trim();
    if cleaned.is_empty() {
        return Ok(String::new());
    }
    if engine == Engine::Off {
        return Err(AppError::InvalidInput(
            "Machine translation is disabled in Settings → Translation".into(),
        ));
    }

    let target = if target.trim().is_empty() {
        "zh-CN"
    } else {
        target.trim()
    };

    let mut parts: Vec<String> = Vec::new();
    for chunk in split_chunks(cleaned, MAX_CHUNK_CHARS) {
        parts.push(translate_chunk(client, &chunk, target, engine).await?);
    }

    Ok(parts.join("\n"))
}

fn split_chunks(text: &str, max_chars: usize) -> Vec<String> {
    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();

    for line in text.lines() {
        let line = line.trim_end();
        if line.chars().count() > max_chars {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
            }
            let mut buf = String::new();
            for ch in line.chars() {
                buf.push(ch);
                if buf.chars().count() >= max_chars {
                    chunks.push(std::mem::take(&mut buf));
                }
            }
            if !buf.is_empty() {
                chunks.push(buf);
            }
            continue;
        }

        if current.chars().count() + line.chars().count() + 1 > max_chars && !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(line);
    }

    if !current.trim().is_empty() {
        chunks.push(current);
    }

    chunks
}

async fn translate_chunk(
    client: &reqwest::Client,
    chunk: &str,
    target: &str,
    engine: Engine,
) -> Result<String, AppError> {
    match engine {
        Engine::MyMemory => translate_via_mymemory(client, chunk, target).await,
        Engine::Google => translate_via_google(client, chunk, target).await,
        Engine::Auto | Engine::Off => {
            match translate_via_mymemory(client, chunk, target).await {
                Ok(text) => Ok(text),
                Err(first_err) => match translate_via_google(client, chunk, target).await {
                    Ok(text) => Ok(text),
                    Err(_) => Err(first_err),
                },
            }
        }
    }
}

async fn translate_via_mymemory(
    client: &reqwest::Client,
    chunk: &str,
    target: &str,
) -> Result<String, AppError> {
    #[derive(Deserialize)]
    struct Data {
        #[serde(rename = "translatedText")]
        translated_text: String,
    }

    #[derive(Deserialize)]
    struct Envelope {
        #[serde(rename = "responseData")]
        response_data: Data,
        #[serde(rename = "responseStatus", default)]
        response_status: serde_json::Value,
        // MyMemory sends `null` here for ordinary requests, which cannot be
        // deserialised into a plain bool — that was the "error decoding response body".
        #[serde(rename = "quotaFinished", default)]
        quota_finished: Option<bool>,
    }

    // MyMemory rejects the literal source language "auto" (it answers 200 with an
    // "INVALID SOURCE LANGUAGE" note); "Autodetect" is the spelling it accepts.
    let lang_pair = format!("Autodetect|{target}");
    let resp = client
        .get(MYMEMORY_URL)
        .query(&[("q", chunk), ("langpair", lang_pair.as_str())])
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Parse(format!(
            "MyMemory returned HTTP {}",
            resp.status()
        )));
    }

    let envelope: Envelope = resp.json().await?;
    if envelope.quota_finished.unwrap_or(false) {
        return Err(AppError::Parse("MyMemory daily quota reached".into()));
    }

    let status_ok = envelope
        .response_status
        .as_i64()
        .map(|code| code == 200)
        .or_else(|| envelope.response_status.as_str().map(|s| s == "200"))
        .unwrap_or(true);
    if !status_ok {
        return Err(AppError::Parse("MyMemory rejected the request".into()));
    }

    let text = envelope.response_data.translated_text.trim().to_string();
    if text.is_empty() || text.to_ascii_uppercase().contains("MYMEMORY WARNING") {
        return Err(AppError::Parse("MyMemory returned no translation".into()));
    }

    Ok(text)
}

async fn translate_via_google(
    client: &reqwest::Client,
    chunk: &str,
    target: &str,
) -> Result<String, AppError> {
    let resp = client
        .get(GOOGLE_URL)
        .query(&[
            ("client", "dict-chrome-ex"),
            ("sl", "auto"),
            ("tl", target),
            ("q", chunk),
        ])
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Parse(format!(
            "Google translate returned HTTP {}",
            resp.status()
        )));
    }

    let payload: serde_json::Value = resp.json().await?;
    if !payload.is_array() {
        return Err(AppError::Parse("Unexpected Google translate payload".into()));
    }

    // This endpoint answers `[["译文","en"]]` (one merged segment) while the older
    // `translate_a/single` answered `[[["译文","原文",...]],...]`; walk both.
    let mut out = String::new();
    collect_segment_text(&payload, &mut out);

    if out.trim().is_empty() {
        return Err(AppError::Parse("Google translate returned no text".into()));
    }

    Ok(out)
}

/// Appends the translated string of every segment in a Google response, tolerating
/// both nesting depths without hard-coding either one.
fn collect_segment_text(value: &serde_json::Value, out: &mut String) {
    let Some(items) = value.as_array() else {
        return;
    };
    let Some(first) = items.first() else {
        return;
    };
    if let Some(text) = first.as_str() {
        out.push_str(text);
        return;
    }
    for item in items {
        collect_segment_text(item, out);
    }
}
