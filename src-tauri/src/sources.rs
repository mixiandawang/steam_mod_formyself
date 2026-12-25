//! Third-party mod sources (Thunderstore / GitHub / Nexus Mods).
//!
//! Steam Workshop lives in `steam_api`; everything else that can be browsed and
//! bookmarked through the cross-source favorites feature is normalised here.

use crate::error::AppError;
use crate::models::{NexusGame, SourceItem, ThunderstoreCommunity};
use futures_util::StreamExt;
use scraper::{Html, Selector};
use serde::de::{DeserializeSeed, SeqAccess, Visitor};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt;
use std::path::Path;
use tokio::io::AsyncWriteExt;

const CHROME_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const THUNDERSTORE_API: &str = "https://thunderstore.io/api/experimental";
const GITHUB_SEARCH_URL: &str = "https://api.github.com/search/repositories";
const NEXUS_API: &str = "https://api.nexusmods.com/v1";

/// Community package dumps can be large; refuse anything absurd instead of
/// filling the disk (Lethal Company is already ~340 MB of JSON).
const MAX_DUMP_BYTES: u64 = 600 * 1024 * 1024;

// ---------------------------------------------------------------- Thunderstore

#[derive(Debug, Clone)]
struct TsPackage {
    name: String,
    full_name: String,
    owner: String,
    package_url: String,
    date_updated: String,
    total_downloads: i64,
    version_number: String,
    description: String,
    icon: String,
    download_url: String,
}

impl TsPackage {
    fn matches(&self, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        self.name.to_lowercase().contains(needle)
            || self.owner.to_lowercase().contains(needle)
            || self.description.to_lowercase().contains(needle)
    }

    fn into_item(self, community: &str) -> SourceItem {
        SourceItem {
            source: "thunderstore".into(),
            external_id: self.full_name,
            title: self.name,
            author: self.owner,
            game_name: community.to_string(),
            summary: self.description,
            preview_url: self.icon,
            page_url: self.package_url,
            download_url: self.download_url,
            version: self.version_number,
            downloads: self.total_downloads.max(0),
            updated_at: self.date_updated,
            tags: Vec::new(),
        }
    }
}

#[derive(serde::Deserialize)]
struct RawTsVersion {
    #[serde(default)]
    version_number: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    download_url: String,
    #[serde(default)]
    downloads: i64,
    #[serde(default)]
    date_created: String,
}

#[derive(serde::Deserialize)]
struct RawTsPackage {
    #[serde(default)]
    name: String,
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    package_url: String,
    #[serde(default)]
    date_updated: String,
    #[serde(default)]
    total_downloads: Option<i64>,
    /// The v1 dump nests description/icon/download counts inside `versions`.
    #[serde(default)]
    versions: Vec<RawTsVersion>,
}

struct TsCollector {
    needle: String,
    items: Vec<TsPackage>,
    scanned: usize,
}

impl<'de, 'a> DeserializeSeed<'de> for &'a mut TsCollector {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_seq(TsSeqVisitor { state: self })
    }
}

struct TsSeqVisitor<'a> {
    state: &'a mut TsCollector,
}

impl<'de, 'a> Visitor<'de> for TsSeqVisitor<'a> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a Thunderstore package array")
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<(), A::Error>
    where
        A: SeqAccess<'de>,
    {
        while let Some(raw) = seq.next_element::<RawTsPackage>()? {
            let state = &mut *self.state;
            state.scanned += 1;
            let latest = raw
                .versions
                .into_iter()
                .max_by(|a, b| a.date_created.cmp(&b.date_created))
                .unwrap_or(RawTsVersion {
                    version_number: String::new(),
                    description: String::new(),
                    icon: String::new(),
                    download_url: String::new(),
                    downloads: 0,
                    date_created: String::new(),
                });
            let downloads = raw
                .total_downloads
                .filter(|value| *value > 0)
                .unwrap_or(latest.downloads);
            let pkg = TsPackage {
                name: raw.name,
                full_name: raw.full_name,
                owner: raw.owner,
                package_url: raw.package_url,
                date_updated: raw.date_updated,
                total_downloads: downloads,
                version_number: latest.version_number,
                description: latest.description,
                icon: latest.icon,
                download_url: latest.download_url,
            };
            if pkg.matches(&state.needle) {
                state.items.push(pkg);
            }
        }
        Ok(())
    }
}

fn filter_dump(path: &Path, needle: &str) -> Result<(Vec<TsPackage>, usize), AppError> {
    let file = std::fs::File::open(path)?;
    let reader = std::io::BufReader::with_capacity(1 << 20, file);
    let mut de = serde_json::Deserializer::from_reader(reader);
    let mut collector = TsCollector {
        needle: needle.to_lowercase(),
        items: Vec::new(),
        scanned: 0,
    };
    (&mut collector).deserialize(&mut de)?;
    let scanned = collector.scanned;
    Ok((collector.items, scanned))
}

async fn download_to_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    accept: &str,
    timeout_secs: u64,
) -> Result<u64, AppError> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    // Write to a .part file first: a truncated body must never be mistaken for a good cache.
    let part = dest.with_extension("part");
    let resp = client
        .get(url)
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .header(reqwest::header::ACCEPT, accept)
        // Large community indexes need far more than the global 45 s budget.
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .send()
        .await?
        .error_for_status()?;

    let mut stream = resp.bytes_stream();
    let mut file = tokio::fs::File::create(&part).await?;
    let mut total: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(err) => {
                drop(file);
                let _ = tokio::fs::remove_file(&part).await;
                return Err(AppError::Internal(format!(
                    "索引下载中断（已下载 {} MB）：{err}。请重试，或在设置 → 网络里切换线路。",
                    total / (1024 * 1024)
                )));
            }
        };
        total += chunk.len() as u64;
        if total > MAX_DUMP_BYTES {
            drop(file);
            let _ = tokio::fs::remove_file(&part).await;
            return Err(AppError::Internal(format!(
                "Community index is larger than {} MB; open the Thunderstore website instead.",
                MAX_DUMP_BYTES / (1024 * 1024)
            )));
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);

    if !index_looks_complete(&part) {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(AppError::Internal(format!(
            "社区索引下载不完整（{} MB），已丢弃，请重试。 / Community index download was truncated at {} MB.",
            total / (1024 * 1024),
            total / (1024 * 1024)
        )));
    }

    if dest.exists() {
        let _ = tokio::fs::remove_file(dest).await;
    }
    tokio::fs::rename(&part, dest).await?;
    Ok(total)
}

/// A valid Thunderstore dump is a JSON array; a truncated stream usually ends mid-token.
fn index_looks_complete(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if len < 2 {
        return false;
    }
    let window = len.min(4096);
    if file.seek(SeekFrom::End(-(window as i64))).is_err() {
        return false;
    }
    let mut tail = String::new();
    if file.read_to_string(&mut tail).is_err() {
        return false;
    }
    tail.trim_end().ends_with(']')
}

/// Downloads (and caches) the full package list of one Thunderstore community.
pub async fn thunderstore_sync_index(
    client: &reqwest::Client,
    community: &str,
    cache_dir: &Path,
    refresh: bool,
) -> Result<std::path::PathBuf, AppError> {
    let slug = community.trim().to_ascii_lowercase();
    if slug.is_empty()
        || !slug
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AppError::InvalidInput(format!(
            "Invalid Thunderstore community identifier: '{community}'"
        )));
    }

    let dest = cache_dir.join(format!("thunderstore-{slug}.json"));
    if !refresh && dest.exists() {
        if let Ok(meta) = std::fs::metadata(&dest) {
            // A cached file from an interrupted download must be rebuilt, not reused.
            if meta.len() > 1024 && index_looks_complete(&dest) {
                return Ok(dest);
            }
            let _ = std::fs::remove_file(&dest);
        }
    }

    let url = format!("https://thunderstore.io/c/{slug}/api/v1/package/");
    let started = std::time::Instant::now();
    crate::logger::info("sources", &format!("thunderstore index download start: {slug}"));
    // Big communities (Lethal Company ~340 MB) need a long single-request budget.
    let bytes = download_to_file(client, &url, &dest, "application/json", 900).await?;
    crate::logger::info(
        "sources",
        &format!(
            "thunderstore index cached {slug} ({} MB in {:.1}s)",
            bytes / (1024 * 1024),
            started.elapsed().as_secs_f32()
        ),
    );
    Ok(dest)
}

pub async fn thunderstore_search(
    client: &reqwest::Client,
    community: &str,
    query: &str,
    limit: usize,
    cache_dir: &Path,
    refresh: bool,
) -> Result<Vec<SourceItem>, AppError> {
    let index = thunderstore_sync_index(client, community, cache_dir, refresh).await?;
    let needle = query.trim().to_string();
    let wanted = limit.clamp(1, 60);
    let parse_path = index.clone();
    let (mut items, scanned) =
        tokio::task::spawn_blocking(move || filter_dump(&parse_path, &needle)).await??;

    // The v1 dump reports `total_downloads: -1`, so fall back to "recently updated" ordering.
    items.sort_by(|a, b| {
        b.total_downloads
            .max(0)
            .cmp(&a.total_downloads.max(0))
            .then_with(|| b.date_updated.cmp(&a.date_updated))
    });
    items.truncate(wanted);
    crate::logger::info(
        "sources",
        &format!(
            "thunderstore search '{query}' in {community}: {} hit(s) of {scanned} package(s)",
            items.len()
        ),
    );

    let slug = community.trim().to_ascii_lowercase();
    Ok(items.into_iter().map(|pkg| pkg.into_item(&slug)).collect())
}

pub async fn thunderstore_communities(
    client: &reqwest::Client,
) -> Result<Vec<ThunderstoreCommunity>, AppError> {
    let resp = client
        .get(format!("{THUNDERSTORE_API}/community/"))
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await?
        .error_for_status()?;
    let payload: Value = resp.json().await?;
    let mut out = Vec::new();
    if let Some(results) = payload.get("results").and_then(Value::as_array) {
        for entry in results {
            let identifier = entry
                .get("identifier")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if identifier.is_empty() {
                continue;
            }
            out.push(ThunderstoreCommunity {
                name: entry
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&identifier)
                    .to_string(),
                identifier,
            });
        }
    }
    Ok(out)
}

// --------------------------------------------------------------------- GitHub

pub async fn github_search(
    client: &reqwest::Client,
    query: &str,
    limit: usize,
) -> Result<Vec<SourceItem>, AppError> {
    let q = query.trim();
    if q.is_empty() {
        return Err(AppError::InvalidInput("GitHub search query is empty".into()));
    }
    let per_page = limit.clamp(1, 50).to_string();
    let resp = client
        .get(GITHUB_SEARCH_URL)
        .header(reqwest::header::USER_AGENT, "SWorkshopDownloader")
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .query(&[
            ("q", q),
            ("sort", "stars"),
            ("order", "desc"),
            ("per_page", per_page.as_str()),
        ])
        .send()
        .await?;

    if resp.status() == reqwest::StatusCode::FORBIDDEN
        || resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS
    {
        return Err(AppError::Internal(
            "GitHub rate limit reached (unauthenticated searches are limited). Try again in a minute."
                .into(),
        ));
    }
    let resp = resp.error_for_status()?;
    let payload: Value = resp.json().await?;

    let mut out = Vec::new();
    if let Some(items) = payload.get("items").and_then(Value::as_array) {
        for item in items {
            let full_name = item
                .get("full_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if full_name.is_empty() {
                continue;
            }
            let topics = item
                .get("topics")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            out.push(SourceItem {
                source: "github".into(),
                external_id: full_name.clone(),
                title: item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&full_name)
                    .to_string(),
                author: item
                    .get("owner")
                    .and_then(|owner| owner.get("login"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                game_name: String::new(),
                summary: item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                preview_url: item
                    .get("owner")
                    .and_then(|owner| owner.get("avatar_url"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                page_url: item
                    .get("html_url")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                download_url: String::new(),
                version: String::new(),
                downloads: item.get("stargazers_count").and_then(Value::as_i64).unwrap_or(0),
                updated_at: item
                    .get("pushed_at")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                tags: topics,
            });
        }
    }
    crate::logger::info(
        "sources",
        &format!("github search '{q}': {} hit(s)", out.len()),
    );
    Ok(out)
}

// ---------------------------------------------------------------------- Nexus

fn nexus_key_header(key: &str) -> Result<&str, AppError> {
    let key = key.trim();
    if key.is_empty() {
        return Err(AppError::InvalidInput(
            "Nexus API key is not configured (Settings → External sources)".into(),
        ));
    }
    Ok(key)
}

fn value_str(value: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(text) = value.get(*key).and_then(Value::as_str) {
            if !text.trim().is_empty() {
                return text.trim().to_string();
            }
        }
    }
    String::new()
}

fn value_i64(value: &Value, keys: &[&str]) -> i64 {
    for key in keys {
        if let Some(number) = value.get(*key).and_then(Value::as_i64) {
            return number;
        }
    }
    0
}

pub async fn nexus_games(client: &reqwest::Client, api_key: &str) -> Result<Vec<NexusGame>, AppError> {
    let key = nexus_key_header(api_key)?;
    let resp = client
        .get(format!("{NEXUS_API}/games.json"))
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .header("apikey", key)
        .send()
        .await?;
    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(AppError::InvalidInput(
            "Nexus rejected the API key (401)".into(),
        ));
    }
    let payload: Value = resp.error_for_status()?.json().await?;
    let mut out = Vec::new();
    if let Some(items) = payload.as_array() {
        for item in items {
            let domain = value_str(item, &["domain_name", "domainName"]);
            if domain.is_empty() {
                continue;
            }
            out.push(NexusGame {
                name: value_str(item, &["name"]),
                domain,
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

pub async fn nexus_feed(
    client: &reqwest::Client,
    api_key: &str,
    game: &str,
    mode: &str,
) -> Result<Vec<SourceItem>, AppError> {
    let key = nexus_key_header(api_key)?;
    let slug = game.trim().to_ascii_lowercase();
    if slug.is_empty() {
        return Err(AppError::InvalidInput("Nexus game domain is empty".into()));
    }
    let endpoint = match mode {
        "updated" => "latest_updated",
        "trending" => "trending",
        _ => "latest_added",
    };
    let resp = client
        .get(format!("{NEXUS_API}/games/{slug}/mods/{endpoint}.json"))
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .header("apikey", key)
        .query(&[("period", "1w")])
        .send()
        .await?;
    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(AppError::InvalidInput(
            "Nexus rejected the API key (401)".into(),
        ));
    }
    // 404 means the slug is not a Nexus game domain: say so instead of a bare status.
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(AppError::InvalidInput(format!(
            "「{slug}」域名无效，请点『加载游戏列表』选择，或填写网站 URL 中的 slug（例如 stellarblade）"
        )));
    }
    let payload: Value = resp.error_for_status()?.json().await?;
    let list = payload.as_array().cloned().unwrap_or_default();

    let mut out = Vec::new();
    for item in list {
        let mod_id = value_i64(&item, &["mod_id", "modId"]);
        if mod_id <= 0 {
            continue;
        }
        let name = value_str(&item, &["name"]);
        let author = value_str(&item, &["author", "uploaded_by"]);
        out.push(SourceItem {
            source: "nexus".into(),
            external_id: mod_id.to_string(),
            title: if name.is_empty() {
                format!("mod {mod_id}")
            } else {
                name
            },
            author,
            game_name: slug.clone(),
            summary: value_str(&item, &["summary", "description"]),
            preview_url: value_str(&item, &["picture_url", "thumbnail_url", "pictureUrl"]),
            page_url: value_str(&item, &["mod_page_url"])
                .or_else_nonempty(|| format!("https://www.nexusmods.com/{slug}/mods/{mod_id}")),
            download_url: String::new(),
            version: value_str(&item, &["version"]),
            downloads: value_i64(&item, &["mod_downloads", "downloads"]),
            updated_at: value_str(&item, &["updated_at", "created_at", "latest_file_update"]),
            tags: Vec::new(),
        });
    }
    crate::logger::info(
        "sources",
        &format!("nexus {endpoint} {slug}: {} item(s)", out.len()),
    );
    Ok(out)
}

// ---------------------------------------------------------------------- ModDB
//
// ModDB exposes no public API, so the mods listing is scraped. The listing doubles
// as a keyword search once `filter=t` is present: `/mods?filter=t&kw=<query>`.
// Without `filter=t` the `kw` parameter is silently ignored by the server.

const MODDB_BASE: &str = "https://www.moddb.com";
const MODDB_SEARCH_URL: &str = "https://www.moddb.com/mods";

fn moddb_absolute_url(href: &str) -> String {
    let href = href.trim();
    if href.is_empty() {
        String::new()
    } else if href.starts_with("http://") || href.starts_with("https://") {
        href.to_string()
    } else if href.starts_with("//") {
        format!("https:{href}")
    } else if href.starts_with('/') {
        format!("{MODDB_BASE}{href}")
    } else {
        format!("{MODDB_BASE}/{href}")
    }
}

fn squeeze_whitespace(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One row of `div.rowcontent` looks like:
/// ```html
/// <div class="row rowcontent ...">
///   <a href="/mods/<slug>" class="image"><img src="https://media.moddb.com/..."></a>
///   <div class="content">
///     <a href="/games/<slug>" title="<game>"><img ...></a>
///     <h4><a href="/mods/<slug>">Title</a></h4>
///     <span class="date"><time datetime="2026-12-25T07:25:57+00:00">...</time></span>
///     <span class="subheading"><time datetime="...">Released ...</time> Genre</span>
///     <p>Summary...</p>
///   </div>
/// </div>
/// ```
fn parse_moddb_items(html: &str, limit: usize) -> Vec<SourceItem> {
    let doc = Html::parse_document(html);
    let (
        Ok(row_sel),
        Ok(title_sel),
        Ok(image_sel),
        Ok(game_sel),
        Ok(date_sel),
        Ok(stamp_sel),
        Ok(summary_sel),
    ) = (
        Selector::parse("div.rowcontent"),
        Selector::parse("h4 a"),
        Selector::parse("a.image img"),
        Selector::parse("a[href^=\"/games/\"]"),
        Selector::parse("span.date"),
        Selector::parse("span.date time"),
        Selector::parse("p"),
    )
    else {
        return Vec::new();
    };

    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<SourceItem> = Vec::new();

    for row in doc.select(&row_sel) {
        let Some(title_link) = row.select(&title_sel).next() else {
            continue;
        };
        let href = title_link.value().attr("href").unwrap_or_default().trim();
        // Rows of the listing always point at a mod detail page.
        if !href.starts_with("/mods/") || href.starts_with("/mods/add") {
            continue;
        }
        let title = squeeze_whitespace(&title_link.text().collect::<String>());
        if title.is_empty() {
            continue;
        }
        let page_url = moddb_absolute_url(href);
        if page_url.is_empty() || !seen.insert(page_url.clone()) {
            continue;
        }

        let preview_url = row
            .select(&image_sel)
            .next()
            .map(|img| {
                img.value()
                    .attr("src")
                    .or_else(|| img.value().attr("data-src"))
                    .unwrap_or_default()
                    .to_string()
            })
            .map(|src| moddb_absolute_url(&src))
            .unwrap_or_default();

        let game_name = row
            .select(&game_sel)
            .next()
            .map(|link| match link.value().attr("title") {
                Some(name) => squeeze_whitespace(name),
                None => link
                    .value()
                    .attr("href")
                    .unwrap_or_default()
                    .trim_start_matches("/games/")
                    .to_string(),
            })
            .unwrap_or_default();

        // Prefer the machine-readable timestamp; the visible text is "1 hour ago".
        let updated_at = row
            .select(&stamp_sel)
            .next()
            .map(|stamp| stamp.value().attr("datetime").unwrap_or_default().to_string())
            .filter(|stamp| !stamp.is_empty())
            .or_else(|| {
                row.select(&date_sel)
                    .next()
                    .map(|span| squeeze_whitespace(&span.text().collect::<String>()))
            })
            .unwrap_or_default();

        let summary = row
            .select(&summary_sel)
            .next()
            .map(|p| squeeze_whitespace(&p.text().collect::<String>()))
            .unwrap_or_default();

        out.push(SourceItem {
            source: "moddb".into(),
            // The detail path is stable and unique per mod.
            external_id: href.to_string(),
            title,
            // The listing does not expose the author; it lives on the detail page only.
            author: String::new(),
            game_name,
            summary,
            preview_url,
            page_url,
            download_url: String::new(),
            version: String::new(),
            downloads: 0,
            updated_at,
            tags: Vec::new(),
        });
    }

    out.truncate(limit.max(1));
    out
}

pub async fn moddb_search(
    client: &reqwest::Client,
    query: &str,
    limit: usize,
) -> Result<Vec<SourceItem>, AppError> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let resp = client
        .get(MODDB_SEARCH_URL)
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .header(
            reqwest::header::ACCEPT,
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
        .query(&[("filter", "t"), ("kw", q)])
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?;

    let html = resp.text().await?;
    let items = parse_moddb_items(&html, limit);
    crate::logger::info(
        "sources",
        &format!("moddb search '{q}': {} item(s)", items.len()),
    );
    Ok(items)
}

trait NonEmptyOr {
    fn or_else_nonempty<F: FnOnce() -> String>(self, fallback: F) -> String;
}

impl NonEmptyOr for String {
    fn or_else_nonempty<F: FnOnce() -> String>(self, fallback: F) -> String {
        if self.is_empty() {
            fallback()
        } else {
            self
        }
    }
}

