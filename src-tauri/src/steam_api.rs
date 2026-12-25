use crate::db::Database;
use crate::error::AppError;
use crate::models::{
    DependencyNode, GameSearchHit, ResolvedWorkshopBatch, WorkshopBrowseQuery, WorkshopBrowseResult,
    WorkshopItemDetails, WorkshopSort,
};
use regex::Regex;
use scraper::{Html, Selector};
use serde::{Deserialize, Deserializer};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

const STEAM_API_FILE_DETAILS: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";
const STEAM_API_COLLECTION_DETAILS: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetCollectionDetails/v1/";
const STEAM_API_QUERY_FILES: &str =
    "https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/";
const STEAM_WORKSHOP_DETAILS_URL: &str = "https://steamcommunity.com/sharedfiles/filedetails/";
const STEAM_WORKSHOP_BROWSE_URL: &str = "https://steamcommunity.com/workshop/browse/";
const STORE_SEARCH_URL: &str = "https://store.steampowered.com/api/storesearch/";
const STORE_SEARCH_PAGE_URL: &str = "https://store.steampowered.com/search/";

const CHROME_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const HTML_ACCEPT_HEADER: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
const HTML_ACCEPT_LANGUAGE: &str = "en-US,en;q=0.9";

const MAX_BFS_DEPTH: usize = 16;
const MAX_BFS_ITEMS: usize = 500;
const DETAILS_BATCH_SIZE: usize = 50;

// --- Flexible Serde Helpers ---

fn de_string_or_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrNum {
        Str(String),
        U64(u64),
        I64(i64),
    }

    match Option::<StringOrNum>::deserialize(deserializer)? {
        Some(StringOrNum::Str(s)) => Ok(s.trim().parse::<u64>().unwrap_or(0)),
        Some(StringOrNum::U64(v)) => Ok(v),
        Some(StringOrNum::I64(v)) => Ok(v.max(0) as u64),
        None => Ok(0),
    }
}

fn de_string_or_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrNum {
        Str(String),
        I64(i64),
        U64(u64),
    }

    match Option::<StringOrNum>::deserialize(deserializer)? {
        Some(StringOrNum::Str(s)) => Ok(s.trim().parse::<i64>().unwrap_or(0)),
        Some(StringOrNum::I64(v)) => Ok(v),
        Some(StringOrNum::U64(v)) => Ok(i64::try_from(v).unwrap_or(i64::MAX)),
        None => Ok(0),
    }
}

fn de_string_or_u32<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrNum {
        Str(String),
        U64(u64),
        I64(i64),
    }

    match Option::<StringOrNum>::deserialize(deserializer)? {
        Some(StringOrNum::Str(s)) => Ok(s.trim().parse::<u32>().unwrap_or(0)),
        Some(StringOrNum::U64(v)) => Ok(u32::try_from(v).unwrap_or(0)),
        Some(StringOrNum::I64(v)) => Ok(if v >= 0 { u32::try_from(v).unwrap_or(0) } else { 0 }),
        None => Ok(0),
    }
}

fn de_id_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum IdVal {
        Str(String),
        U64(u64),
        I64(i64),
    }

    match Option::<IdVal>::deserialize(deserializer)? {
        Some(IdVal::Str(s)) => Ok(s.trim().to_string()),
        Some(IdVal::U64(v)) => Ok(v.to_string()),
        Some(IdVal::I64(v)) => Ok(v.max(0).to_string()),
        None => Ok(String::new()),
    }
}

// --- Raw Steam API Response DTOs ---

#[derive(Debug, Deserialize)]
struct GetPublishedFileDetailsEnvelope {
    response: GetPublishedFileDetailsResponse,
}

#[derive(Debug, Deserialize)]
struct GetPublishedFileDetailsResponse {
    #[serde(default)]
    publishedfiledetails: Vec<RawPublishedFileDetail>,
}

#[derive(Debug, Deserialize)]
struct RawTag {
    #[serde(default)]
    tag: String,
}

#[derive(Debug, Deserialize)]
struct RawPreview {
    // QueryFiles publishes the screenshot link as `url` (older payloads used `preview_url`).
    #[serde(default, alias = "preview_url")]
    url: String,
}

#[derive(Debug, Deserialize)]
struct RawChild {
    #[serde(default, deserialize_with = "de_id_string")]
    publishedfileid: String,
    #[serde(default, deserialize_with = "de_string_or_u32")]
    #[allow(dead_code)]
    filetype: u32,
}

#[derive(Debug, Deserialize)]
struct RawPublishedFileDetail {
    #[serde(default, deserialize_with = "de_id_string")]
    publishedfileid: String,
    #[serde(default, deserialize_with = "de_string_or_u32")]
    result: u32,
    // Steam spells these `consumer_appid` / `creator_appid` (no underscore before `id`);
    // the local names keep the readable form, so both spellings are accepted.
    #[serde(
        default,
        rename = "consumer_appid",
        alias = "consumer_app_id",
        deserialize_with = "de_string_or_u32"
    )]
    consumer_app_id: u32,
    #[serde(
        default,
        rename = "creator_appid",
        alias = "creator_app_id",
        deserialize_with = "de_string_or_u32"
    )]
    creator_app_id: u32,
    #[serde(default)]
    creator: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    file_description: String,
    /// QueryFiles returns the blurb as `short_description`; without this the browse
    /// list has no text to show (and therefore no translate button) at all.
    #[serde(default)]
    short_description: String,
    #[serde(default)]
    preview_url: String,
    #[serde(default)]
    file_url: String,
    #[serde(default, deserialize_with = "de_string_or_u64")]
    file_size: u64,
    #[serde(default, deserialize_with = "de_string_or_i64")]
    time_updated: i64,
    #[serde(default, deserialize_with = "de_string_or_u64")]
    subscriptions: u64,
    #[serde(default, deserialize_with = "de_string_or_u32")]
    file_type: u32,
    #[serde(default)]
    tags: Vec<RawTag>,
    #[serde(default)]
    previews: Vec<RawPreview>,
    #[serde(default)]
    children: Vec<RawChild>,
}

impl RawPublishedFileDetail {
    fn into_workshop_item(self) -> WorkshopItemDetails {
        let app_id = if self.consumer_app_id != 0 {
            self.consumer_app_id
        } else {
            self.creator_app_id
        };
        let description = if !self.description.is_empty() {
            self.description
        } else if !self.file_description.is_empty() {
            self.file_description
        } else {
            self.short_description
        };
        let file_url = {
            let trimmed = self.file_url.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        };
        let mut children = Vec::new();
        let mut seen = HashSet::new();
        for child in self.children {
            let cid = child.publishedfileid.trim().to_string();
            if !cid.is_empty() && seen.insert(cid.clone()) {
                children.push(cid);
            }
        }
        let tags = self
            .tags
            .into_iter()
            .map(|t| t.tag.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let preview_urls: Vec<String> = self
            .previews
            .into_iter()
            .map(|p| p.url.trim().to_string())
            .filter(|url| !url.is_empty())
            .take(8)
            .collect();

        WorkshopItemDetails {
            published_file_id: self.publishedfileid,
            app_id,
            title: self.title,
            author: self.creator,
            description,
            preview_url: self.preview_url,
            preview_urls,
            file_url,
            file_size: self.file_size,
            time_updated: self.time_updated,
            subscriptions: self.subscriptions,
            tags,
            children,
            is_collection: self.file_type == 2,
        }
    }
}

#[derive(Debug, Deserialize)]
struct GetCollectionDetailsEnvelope {
    response: GetCollectionDetailsResponse,
}

#[derive(Debug, Deserialize)]
struct GetCollectionDetailsResponse {
    #[serde(default)]
    collectiondetails: Vec<RawCollectionDetail>,
}

#[derive(Debug, Deserialize)]
struct RawCollectionDetail {
    #[serde(default, deserialize_with = "de_string_or_u32")]
    result: u32,
    #[serde(default)]
    children: Vec<RawChild>,
}

#[derive(Debug, Deserialize)]
struct QueryFilesEnvelope {
    response: QueryFilesResponse,
}

#[derive(Debug, Deserialize)]
struct QueryFilesResponse {
    #[serde(default)]
    total: u64,
    #[serde(default)]
    publishedfiledetails: Vec<RawPublishedFileDetail>,
}

// --- URL & Input Parsing ---

fn url_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:https?://)?steamcommunity\.com/(?:sharedfiles|workshop)/filedetails/?[^\s,;]*?[?&]id=(\d{5,15})|steam://url/CommunityFilePage/(\d{5,15})",
        )
        .expect("valid workshop URL regex")
    })
}

fn bare_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{5,15}$").expect("valid bare ID regex"))
}

pub fn parse_workshop_input(raw_input: &str) -> Vec<String> {
    let url_re = url_id_regex();
    let bare_re = bare_id_regex();

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for token in raw_input.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let trimmed = token.trim_matches(|c: char| matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']'));
        if trimmed.is_empty() {
            continue;
        }

        let mut matched_url = false;
        for cap in url_re.captures_iter(trimmed) {
            matched_url = true;
            if let Some(m) = cap.get(1).or_else(|| cap.get(2)) {
                let id = m.as_str().to_string();
                if seen.insert(id.clone()) {
                    out.push(id);
                }
            }
        }

        if !matched_url && bare_re.is_match(trimmed) {
            let id = trimmed.to_string();
            if seen.insert(id.clone()) {
                out.push(id);
            }
        }
    }

    out
}

// --- Steam Web API Calls ---

pub async fn fetch_published_file_details(
    client: &reqwest::Client,
    ids: &[String],
) -> Result<Vec<WorkshopItemDetails>, AppError> {
    let mut unique_ids = Vec::new();
    let mut seen = HashSet::new();
    for id in ids {
        let trimmed = id.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            unique_ids.push(trimmed.to_string());
        }
    }

    if unique_ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut results = Vec::with_capacity(unique_ids.len());

    for chunk in unique_ids.chunks(DETAILS_BATCH_SIZE) {
        let mut form: Vec<(String, String)> = Vec::with_capacity(chunk.len() + 2);
        form.push(("itemcount".to_string(), chunk.len().to_string()));
        form.push(("includechildren".to_string(), "true".to_string()));
        for (idx, id) in chunk.iter().enumerate() {
            form.push((format!("publishedfileids[{idx}]"), id.clone()));
        }

        let resp = client
            .post(STEAM_API_FILE_DETAILS)
            .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
            .form(&form)
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Parse(format!(
                "Steam GetPublishedFileDetails returned HTTP {}",
                resp.status()
            )));
        }

        let envelope: GetPublishedFileDetailsEnvelope = resp.json().await?;
        for raw in envelope.response.publishedfiledetails {
            if raw.result == 1 && !raw.publishedfileid.is_empty() {
                results.push(raw.into_workshop_item());
            }
        }
    }

    Ok(results)
}

pub async fn fetch_collection_details(
    client: &reqwest::Client,
    collection_id: &str,
) -> Result<Vec<String>, AppError> {
    let trimmed = collection_id.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("Collection ID cannot be empty".into()));
    }

    let form = [
        ("collectioncount", "1"),
        ("publishedfileids[0]", trimmed),
    ];

    let resp = client
        .post(STEAM_API_COLLECTION_DETAILS)
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .form(&form)
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Parse(format!(
            "Steam GetCollectionDetails returned HTTP {}",
            resp.status()
        )));
    }

    let envelope: GetCollectionDetailsEnvelope = resp.json().await?;
    let mut children = Vec::new();
    let mut seen = HashSet::new();

    if let Some(detail) = envelope.response.collectiondetails.into_iter().next() {
        if detail.result != 1 {
            return Err(AppError::NotFound(format!(
                "Workshop collection {trimmed} not found or inaccessible (result={})",
                detail.result
            )));
        }
        for child in detail.children {
            let cid = child.publishedfileid.trim().to_string();
            if !cid.is_empty() && seen.insert(cid.clone()) {
                children.push(cid);
            }
        }
    }

    Ok(children)
}

async fn scrape_required_items_html(
    client: &reqwest::Client,
    published_file_id: &str,
) -> Result<Vec<String>, AppError> {
    let resp = client
        .get(STEAM_WORKSHOP_DETAILS_URL)
        .query(&[("id", published_file_id)])
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .header(reqwest::header::ACCEPT, HTML_ACCEPT_HEADER)
        .header(reqwest::header::ACCEPT_LANGUAGE, HTML_ACCEPT_LANGUAGE)
        .send()
        .await?;

    if !resp.status().is_success() {
        return Ok(Vec::new());
    }

    let html = resp.text().await?;
    Ok(parse_required_items_from_html(&html, published_file_id))
}

fn parse_required_items_from_html(html: &str, self_id: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    let Ok(selector) = Selector::parse("#RequiredItems a[href*=\"filedetails\"]") else {
        return Vec::new();
    };
    let url_re = url_id_regex();
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for el in doc.select(&selector) {
        if let Some(href) = el.value().attr("href") {
            if let Some(cap) = url_re.captures(href) {
                if let Some(m) = cap.get(1).or_else(|| cap.get(2)) {
                    let id = m.as_str().to_string();
                    if id != self_id && seen.insert(id.clone()) {
                        out.push(id);
                    }
                }
            }
        }
    }

    out
}

// --- Resolution & Recursive Dependency BFS ---

async fn build_resolved_batch(
    client: &reqwest::Client,
    db: &Database,
    initial_ids: Vec<String>,
    force_collection_id: Option<&str>,
) -> Result<ResolvedWorkshopBatch, AppError> {
    if initial_ids.is_empty() {
        return Err(AppError::InvalidInput(
            "No valid Steam Workshop IDs or URLs found".into(),
        ));
    }

    let mut details_cache: HashMap<String, WorkshopItemDetails> = HashMap::new();
    let mut warnings = Vec::new();
    let mut collection_title: Option<String> = None;

    let initial_details = fetch_published_file_details(client, &initial_ids).await?;
    for item in initial_details {
        details_cache.insert(item.published_file_id.clone(), item);
    }

    let mut root_items: Vec<WorkshopItemDetails> = Vec::new();
    let mut root_seen = HashSet::new();

    for id in &initial_ids {
        let Some(item) = details_cache.get(id).cloned() else {
            warnings.push(format!("Workshop item {id} not found or private"));
            continue;
        };

        let is_collection_target =
            item.is_collection || force_collection_id.is_some_and(|cid| cid == id);

        if is_collection_target {
            if collection_title.is_none() && !item.title.trim().is_empty() {
                collection_title = Some(item.title.clone());
            }
            match fetch_collection_details(client, id).await {
                Ok(child_ids) => {
                    if child_ids.is_empty() {
                        warnings.push(format!("Collection {id} has no items"));
                    } else {
                        let missing: Vec<String> = child_ids
                            .iter()
                            .filter(|cid| !details_cache.contains_key(cid.as_str()))
                            .cloned()
                            .collect();
                        if !missing.is_empty() {
                            match fetch_published_file_details(client, &missing).await {
                                Ok(fetched) => {
                                    for f in fetched {
                                        details_cache.insert(f.published_file_id.clone(), f);
                                    }
                                }
                                Err(e) => {
                                    warnings.push(format!(
                                        "Failed to fetch details for some collection items in {id}: {e}"
                                    ));
                                }
                            }
                        }

                        if let Some(col_entry) = details_cache.get_mut(id) {
                            col_entry.is_collection = true;
                            col_entry.children = child_ids.clone();
                        }

                        for cid in child_ids {
                            if let Some(child_detail) = details_cache.get(&cid) {
                                if !child_detail.is_collection && root_seen.insert(cid.clone()) {
                                    root_items.push(child_detail.clone());
                                }
                            } else {
                                warnings.push(format!(
                                    "Collection item {cid} in {id} could not be resolved"
                                ));
                            }
                        }
                    }
                }
                Err(e) => {
                    warnings.push(format!("Failed to expand collection {id}: {e}"));
                }
            }
        } else if root_seen.insert(item.published_file_id.clone()) {
            root_items.push(item);
        }
    }

    // BFS recursive dependency traversal with cycle detection & bounds
    let mut visited: HashSet<String> = HashSet::new();
    let mut bfs_queue: VecDeque<(String, usize)> = VecDeque::new();
    let mut all_items: Vec<DependencyNode> = Vec::new();

    for root in &root_items {
        if !visited.contains(&root.published_file_id) {
            bfs_queue.push_back((root.published_file_id.clone(), 0));
        }
    }

    while !bfs_queue.is_empty() && all_items.len() < MAX_BFS_ITEMS {
        let mut layer_items = Vec::new();
        let mut missing_ids = Vec::new();

        while let Some((id, depth)) = bfs_queue.pop_front() {
            if !visited.insert(id.clone()) {
                continue;
            }
            if !details_cache.contains_key(&id) {
                missing_ids.push(id.clone());
            }
            layer_items.push((id, depth));
            if layer_items.len() + all_items.len() >= MAX_BFS_ITEMS {
                break;
            }
        }

        if !missing_ids.is_empty() {
            match fetch_published_file_details(client, &missing_ids).await {
                Ok(fetched) => {
                    for f in fetched {
                        details_cache.insert(f.published_file_id.clone(), f);
                    }
                }
                Err(e) => {
                    warnings.push(format!("Failed fetching dependency metadata: {e}"));
                }
            }
        }

        for (id, depth) in layer_items {
            if all_items.len() >= MAX_BFS_ITEMS {
                warnings.push(format!(
                    "Dependency resolution truncated at max limit of {MAX_BFS_ITEMS} items"
                ));
                break;
            }

            let Some(mut item) = details_cache.get(&id).cloned() else {
                warnings.push(format!("Dependency {id} not found or private"));
                continue;
            };

            if !item.is_collection && item.children.is_empty() {
                if let Ok(scraped_children) = scrape_required_items_html(client, &id).await {
                    if !scraped_children.is_empty() {
                        item.children = scraped_children;
                        details_cache.insert(id.clone(), item.clone());
                    }
                }
            }

            let already_installed = db
                .is_workshop_item_installed(item.app_id, &item.published_file_id)
                .unwrap_or(false);

            all_items.push(DependencyNode {
                published_file_id: item.published_file_id.clone(),
                title: item.title.clone(),
                app_id: item.app_id,
                file_size: item.file_size,
                file_url: item.file_url.clone(),
                preview_url: item.preview_url.clone(),
                already_installed,
                children: item.children.clone(),
            });

            if depth < MAX_BFS_DEPTH {
                for child_id in &item.children {
                    if !visited.contains(child_id) {
                        bfs_queue.push_back((child_id.clone(), depth + 1));
                    }
                }
            } else if !item.children.is_empty() {
                warnings.push(format!(
                    "Max dependency depth ({MAX_BFS_DEPTH}) reached at item {id}"
                ));
            }
        }
    }

    Ok(ResolvedWorkshopBatch {
        root_items,
        all_items,
        collection_title,
        warnings,
    })
}

pub async fn resolve_workshop_inputs(
    client: &reqwest::Client,
    db: &Database,
    raw_input: &str,
) -> Result<ResolvedWorkshopBatch, AppError> {
    let ids = parse_workshop_input(raw_input);
    build_resolved_batch(client, db, ids, None).await
}

pub async fn resolve_collection(
    client: &reqwest::Client,
    db: &Database,
    collection_id: &str,
) -> Result<ResolvedWorkshopBatch, AppError> {
    let ids = parse_workshop_input(collection_id);
    let target = ids
        .into_iter()
        .next()
        .ok_or_else(|| AppError::InvalidInput("Invalid Steam Workshop collection ID".into()))?;
    build_resolved_batch(client, db, vec![target.clone()], Some(&target)).await
}

// --- Workshop Browser ---

/// Resolves a plain game name (localized) to Steam AppIDs via the public store search API.
pub async fn search_store_games(
    client: &reqwest::Client,
    term: &str,
) -> Result<Vec<GameSearchHit>, AppError> {
    let query = term.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }

    #[derive(Deserialize)]
    struct Envelope {
        #[serde(default)]
        items: Vec<Item>,
    }

    #[derive(Deserialize)]
    struct Item {
        id: u32,
        #[serde(default)]
        name: String,
    }

    // A dead store endpoint must not abort the whole search: try the HTML page instead.
    let json_attempt = client
        .get(STORE_SEARCH_URL)
        .query(&[("term", query), ("cc", "CN"), ("l", "schinese")])
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await;

    if let Ok(resp) = json_attempt {
        if resp.status().is_success() {
            if let Ok(envelope) = resp.json::<Envelope>().await {
                let hits: Vec<GameSearchHit> = envelope
                    .items
                    .into_iter()
                    .filter(|item| item.id > 0 && !item.name.trim().is_empty())
                    .take(12)
                    .map(|item| GameSearchHit {
                        app_id: item.id,
                        name: item.name,
                    })
                    .collect();
                if !hits.is_empty() {
                    return Ok(hits);
                }
            }
        } else {
            crate::logger::warn(
                "search",
                &format!("store search JSON returned HTTP {}", resp.status()),
            );
        }
    } else if let Err(err) = json_attempt {
        crate::logger::warn("search", &format!("store search JSON unreachable: {err}"));
    }

    // The JSON endpoint also ignores CJK names (e.g. 泰拉瑞亚), so the page is the fallback.
    match search_store_games_html(client, query).await {
        Ok(hits) if !hits.is_empty() => Ok(hits),
        Ok(_) => Ok(Vec::new()),
        Err(err) => {
            crate::logger::error("search", &format!("store search page failed: {err}"));
            Err(AppError::Internal(
                "搜索游戏失败：无法连接 Steam 商店（网络 / 代理问题）。请在 设置 → 网络 里换一条线路，或开启 Steam++ / Clash 后重试。 / Cannot reach store.steampowered.com. Switch the routing mode under Settings → Network, or enable Steam++ / Clash."
                    .into(),
            ))
        }
    }
}

async fn search_store_games_html(
    client: &reqwest::Client,
    term: &str,
) -> Result<Vec<GameSearchHit>, AppError> {
    let resp = client
        .get(STORE_SEARCH_PAGE_URL)
        .query(&[("term", term), ("cc", "CN"), ("l", "schinese")])
        .header(reqwest::header::ACCEPT, HTML_ACCEPT_HEADER)
        .header(reqwest::header::ACCEPT_LANGUAGE, HTML_ACCEPT_LANGUAGE)
        .send()
        .await?;

    if !resp.status().is_success() {
        return Ok(Vec::new());
    }

    let html = resp.text().await?;
    let doc = Html::parse_document(&html);
    let row_sel = Selector::parse("a[data-ds-appid]").unwrap();
    let title_sel = Selector::parse("span.title").unwrap();

    let mut hits: Vec<GameSearchHit> = Vec::new();
    for row in doc.select(&row_sel) {
        let Some(app_id) = row
            .value()
            .attr("data-ds-appid")
            .and_then(|v| v.trim().parse::<u32>().ok())
        else {
            continue;
        };
        let name = row
            .select(&title_sel)
            .next()
            .map(|el| el.text().collect::<String>().trim().to_string())
            .unwrap_or_default();
        if app_id == 0 || name.is_empty() {
            continue;
        }
        if hits.iter().any(|hit| hit.app_id == app_id) {
            continue;
        }
        hits.push(GameSearchHit { app_id, name });
        if hits.len() >= 12 {
            break;
        }
    }

    Ok(hits)
}

pub async fn browse_workshop(
    client: &reqwest::Client,
    api_key: &str,
    query: &WorkshopBrowseQuery,
    retries: usize,
) -> Result<WorkshopBrowseResult, AppError> {
    let trimmed_key = api_key.trim();
    let page = query.page.max(1);

    // 1) Official query API first: it only needs api.steampowered.com, so a blocked
    //    steamcommunity.com no longer breaks browsing when a key is configured.
    let mut api_error: Option<AppError> = None;
    if !trimmed_key.is_empty() {
        match browse_workshop_via_api(client, trimmed_key, query, page).await {
            Ok(result) => return Ok(result),
            Err(err) => {
                crate::logger::warn(
                    "browse",
                    &format!("appid={} QueryFiles failed: {err}", query.app_id),
                );
                api_error = Some(err);
            }
        }
    }

    // 2) The HTML listing needs steamcommunity.com. When it is blocked every attempt
    //    hangs until the timeout (tens of seconds per route), so probe cheaply first
    //    and fail fast with an actionable hint instead of freezing the UI.
    if !community_reachable(client).await {
        crate::logger::warn(
            "browse",
            &format!(
                "appid={} steamcommunity unreachable; apiKey={} apiError={}",
                query.app_id,
                if trimmed_key.is_empty() { "no" } else { "yes" },
                api_error
                    .as_ref()
                    .map(|err| err.to_string())
                    .unwrap_or_else(|| "none".into())
            ),
        );
        let hint = if trimmed_key.is_empty() {
            "创意工坊列表页（steamcommunity.com）连不上，当前也没有配置 Steam Web API Key。\
             到「设置 → Steam Web API Key」填入免费 Key 后，浏览会改走官方 API，不再依赖社区站。 / \
             steamcommunity.com is unreachable and no Steam Web API Key is configured. Add a free key under Settings → Steam Web API Key to browse through the official API instead."
                .to_string()
        } else {
            let api_note: String = api_error
                .as_ref()
                .map(|err| err.to_string())
                .unwrap_or_default()
                .chars()
                .take(160)
                .collect();
            format!(
                "创意工坊列表页（steamcommunity.com）连不上，官方查询 API 也失败了（{api_note}）。请检查代理/加速设置，或稍后重试。 / \
                 Both steamcommunity.com and the Workshop query API failed ({api_note}). Check your proxy or acceleration settings and retry."
            )
        };
        return Err(AppError::Internal(hint));
    }

    // Steam (and any proxy in front of it) intermittently drops or redirects the HTML
    // listing request. Short retries turn most transient failures into successes.
    let attempts = retries.max(1);
    let mut last_error = match browse_workshop_via_html(client, query, page).await {
        Ok(result) => return Ok(result),
        Err(err) => err,
    };
    for attempt in 1..attempts {
        tokio::time::sleep(std::time::Duration::from_millis(700 * attempt as u64)).await;
        match browse_workshop_via_html(client, query, page).await {
            Ok(result) => {
                crate::logger::info(
                    "browse",
                    &format!("appid={} recovered after retry {}", query.app_id, attempt),
                );
                return Ok(result);
            }
            Err(err) => last_error = err,
        }
    }
    Err(last_error)
}

/// Cheap reachability probe so a blocked community site fails early instead of
/// waiting for the full listing timeout on every route. A proxied route needs 4-9s
/// for this page, so a tighter budget would report a healthy proxy as unreachable.
async fn community_reachable(client: &reqwest::Client) -> bool {
    match client
        .get(STEAM_WORKSHOP_BROWSE_URL)
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .timeout(std::time::Duration::from_secs(12))
        .send()
        .await
    {
        Ok(resp) => resp.status().is_success() || resp.status().is_redirection(),
        Err(_) => false,
    }
}

async fn browse_workshop_via_api(
    client: &reqwest::Client,
    api_key: &str,
    query: &WorkshopBrowseQuery,
    page: u32,
) -> Result<WorkshopBrowseResult, AppError> {
    const PER_PAGE: u32 = 30;
    let query_type = match query.sort {
        WorkshopSort::Trend => "3",          // RankedByTrend
        WorkshopSort::Mostrecent => "1",     // RankedByPublicationDate
        WorkshopSort::Toprated => "0",       // RankedByVote
        WorkshopSort::Mostsubscribed => "9", // RankedByTotalUniqueSubscriptions
    };

    let mut params: Vec<(String, String)> = vec![
        ("key".into(), api_key.to_string()),
        ("appid".into(), query.app_id.to_string()),
        ("query_type".into(), query_type.to_string()),
        ("page".into(), page.to_string()),
        ("numperpage".into(), PER_PAGE.to_string()),
        ("return_tags".into(), "true".into()),
        ("return_previews".into(), "true".into()),
        ("return_children".into(), "true".into()),
        ("return_short_description".into(), "true".into()),
    ];

    let search = query.search_text.trim();
    if !search.is_empty() {
        params.push(("search_text".into(), search.to_string()));
    }
    if let Some(tag) = &query.required_tag {
        let t = tag.trim();
        if !t.is_empty() {
            params.push(("requiredtags[0]".into(), t.to_string()));
        }
    }

    // api.steampowered.com is intermittently unreachable on unstable links, and a
    // proxied route routinely needs 2-9s per call. Two 20s attempts cover that window
    // while still failing fast enough when the host is fully blocked.
    const MAX_API_ATTEMPTS: u32 = 2;
    const API_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
    let mut last_error: Option<AppError> = None;

    for attempt in 1..=MAX_API_ATTEMPTS {
        let sent = client
            .get(STEAM_API_QUERY_FILES)
            .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
            .query(&params)
            .timeout(API_TIMEOUT)
            .send()
            .await;

        let resp = match sent {
            Ok(resp) => resp,
            Err(err) => {
                let detail = redact_api_key(&describe_http_error(&err));
                crate::logger::warn(
                    "browse",
                    &format!("QueryFiles attempt {attempt}/{MAX_API_ATTEMPTS} failed: {detail}"),
                );
                last_error = Some(AppError::Parse(format!("QueryFiles 请求失败：{detail}")));
                if attempt < MAX_API_ATTEMPTS {
                    tokio::time::sleep(std::time::Duration::from_millis(400 * u64::from(attempt)))
                        .await;
                }
                continue;
            }
        };

        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(AppError::InvalidInput(
                "Steam Web API Key 被拒绝（HTTP 401/403）：Key 无效、已被重置，或账号受限无法使用 Web API。请到「设置 → Steam Web API Key」重新粘贴一个新 Key。 / The Steam Web API key was rejected (HTTP 401/403): it is invalid, was reset, or the account is restricted. Paste a fresh key under Settings → Steam Web API Key."
                    .into(),
            ));
        }
        if !status.is_success() {
            let message = format!("IPublishedFileService/QueryFiles returned HTTP {status}");
            crate::logger::warn("browse", &format!("{message} (attempt {attempt})"));
            last_error = Some(AppError::Parse(message));
            if attempt < MAX_API_ATTEMPTS {
                tokio::time::sleep(std::time::Duration::from_millis(400 * u64::from(attempt))).await;
            }
            continue;
        }

        let envelope: QueryFilesEnvelope = match resp.json().await {
            Ok(envelope) => envelope,
            Err(err) => {
                last_error = Some(AppError::Parse(format!(
                    "QueryFiles 响应解析失败：{err}"
                )));
                if attempt < MAX_API_ATTEMPTS {
                    tokio::time::sleep(std::time::Duration::from_millis(
                        400 * u64::from(attempt),
                    ))
                    .await;
                }
                continue;
            }
        };

        let total = envelope.response.total;
        let items: Vec<WorkshopItemDetails> = envelope
            .response
            .publishedfiledetails
            .into_iter()
            .filter(|r| !r.publishedfileid.is_empty() && (r.result == 0 || r.result == 1))
            .map(RawPublishedFileDetail::into_workshop_item)
            .collect();

        let has_next_page = (u64::from(page) * u64::from(PER_PAGE)) < total;

        return Ok(WorkshopBrowseResult {
            items,
            page,
            has_next_page,
            used_api_key: true,
        });
    }

    Err(last_error.unwrap_or_else(|| {
        AppError::Parse("IPublishedFileService/QueryFiles failed without a reason".into())
    }))
}

/// reqwest's `Display` only prints "error sending request for url (...)", which hides
/// the actual cause (timeout / TLS / DNS) that lives in the source chain.
fn describe_http_error(err: &reqwest::Error) -> String {
    let mut parts = vec![err.to_string()];
    let mut source = std::error::Error::source(err);
    while let Some(cause) = source {
        parts.push(cause.to_string());
        source = cause.source();
    }
    parts.join(" | ")
}

/// The query string carries the API key; never let it reach the log file.
fn redact_api_key(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find("key=") {
        out.push_str(&rest[..index]);
        out.push_str("key=***");
        let tail = &rest[index + 4..];
        let end = tail
            .find(|c: char| c == '&' || c == ')' || c.is_whitespace() || c == '"')
            .unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

async fn browse_workshop_via_html(
    client: &reqwest::Client,
    query: &WorkshopBrowseQuery,
    page: u32,
) -> Result<WorkshopBrowseResult, AppError> {
    let mut params: Vec<(String, String)> = vec![
        ("appid".into(), query.app_id.to_string()),
        ("browsesort".into(), query.sort.as_str().to_string()),
        ("section".into(), "readytouseitems".into()),
        ("p".into(), page.to_string()),
    ];

    let search = query.search_text.trim();
    if !search.is_empty() {
        params.push(("searchtext".into(), search.to_string()));
    }
    if let Some(tag) = &query.required_tag {
        let t = tag.trim();
        if !t.is_empty() {
            params.push(("requiredtags[]".into(), t.to_string()));
        }
    }

    let resp = client
        .get(STEAM_WORKSHOP_BROWSE_URL)
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .header(reqwest::header::ACCEPT, HTML_ACCEPT_HEADER)
        .header(reqwest::header::ACCEPT_LANGUAGE, HTML_ACCEPT_LANGUAGE)
        .timeout(std::time::Duration::from_secs(20))
        .query(&params)
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Parse(format!(
            "Steam Workshop browse returned HTTP {}",
            resp.status()
        )));
    }

    let html = resp.text().await?;
    let (scraped_cards, has_next_page) = parse_browse_html(&html, page, query.app_id);

    // Steam silently redirects to the Workshop landing page (~53 KB) when it will not serve a listing.
    if scraped_cards.is_empty() && html.len() < 150_000 {
        return Err(AppError::Parse(
            "Steam returned the Workshop landing page instead of an item listing. \
             Configure a Steam Web API key in Settings, or make sure steamcommunity.com is reachable. \
             / Steam 返回了工坊首页而非列表，请配置 API Key 或检查网络。"
                .into(),
        ));
    }

    let ids: Vec<String> = scraped_cards
        .iter()
        .map(|c| c.published_file_id.clone())
        .collect();

    let enriched = if ids.is_empty() {
        Vec::new()
    } else {
        fetch_published_file_details(client, &ids).await.unwrap_or_default()
    };

    let mut enriched_map: HashMap<String, WorkshopItemDetails> = enriched
        .into_iter()
        .map(|item| (item.published_file_id.clone(), item))
        .collect();

    let mut items = Vec::with_capacity(scraped_cards.len());
    for card in scraped_cards {
        if let Some(mut item) = enriched_map.remove(&card.published_file_id) {
            if !card.author.is_empty() {
                item.author = card.author;
            }
            if item.title.is_empty() && !card.title.is_empty() {
                item.title = card.title;
            }
            if item.preview_url.is_empty() && !card.preview_url.is_empty() {
                item.preview_url = card.preview_url;
            }
            if item.app_id == 0 {
                item.app_id = query.app_id;
            }
            items.push(item);
        } else {
            items.push(card);
        }
    }

    Ok(WorkshopBrowseResult {
        items,
        page,
        has_next_page,
        used_api_key: false,
    })
}

fn parse_browse_html(
    html: &str,
    current_page: u32,
    app_id: u32,
) -> (Vec<WorkshopItemDetails>, bool) {
    let doc = Html::parse_document(html);
    let card_sel = Selector::parse(".workshopItem").ok();
    let link_sel = Selector::parse("a.ugc, a[href*=\"filedetails\"]").ok();
    let title_sel = Selector::parse(".workshopItemTitle").ok();
    let author_sel = Selector::parse(".workshopItemAuthorName a, .workshopItemAuthorName").ok();
    let img_sel = Selector::parse("img.workshopItemPreviewImage, img").ok();
    let pagebtn_sel = Selector::parse("a.pagebtn").ok();
    let url_re = url_id_regex();

    let mut items = Vec::new();
    let mut seen = HashSet::new();

    if let Some(card_sel) = card_sel {
        for card in doc.select(&card_sel) {
            let mut id: Option<String> = None;
            if let Some(ref lsel) = link_sel {
                for a in card.select(lsel) {
                    if let Some(data_id) = a.value().attr("data-publishedfileid") {
                        let trimmed = data_id.trim();
                        if bare_id_regex().is_match(trimmed) {
                            id = Some(trimmed.to_string());
                            break;
                        }
                    }
                    if let Some(href) = a.value().attr("href") {
                        if let Some(cap) = url_re.captures(href) {
                            if let Some(m) = cap.get(1).or_else(|| cap.get(2)) {
                                id = Some(m.as_str().to_string());
                                break;
                            }
                        }
                    }
                }
            }

            let Some(published_file_id) = id else {
                continue;
            };
            if !seen.insert(published_file_id.clone()) {
                continue;
            }

            let title = title_sel
                .as_ref()
                .and_then(|s| card.select(s).next())
                .map(|el| el.text().collect::<String>().trim().to_string())
                .unwrap_or_default();

            let author = author_sel
                .as_ref()
                .and_then(|s| card.select(s).next())
                .map(|el| el.text().collect::<String>().trim().to_string())
                .unwrap_or_default();

            let preview_url = img_sel
                .as_ref()
                .and_then(|s| card.select(s).next())
                .and_then(|el| el.value().attr("src"))
                .map(|s| s.trim().to_string())
                .unwrap_or_default();

            items.push(WorkshopItemDetails {
                published_file_id,
                app_id,
                title,
                author,
                description: String::new(),
                preview_url,
                preview_urls: Vec::new(),
                file_url: None,
                file_size: 0,
                time_updated: 0,
                subscriptions: 0,
                tags: Vec::new(),
                children: Vec::new(),
                is_collection: false,
            });
        }
    }

    // Fallback for modern Steam React SSR layout (uses hashed CSS classes + <a href="...filedetails/?id=..."> + <script id="valve-ssr-data">)
    let mut ssr_total: Option<u64> = None;
    let ssr_script_sel = Selector::parse("script#valve-ssr-data").ok();
    let ssr_text = ssr_script_sel
        .as_ref()
        .and_then(|sel| doc.select(sel).next())
        .map(|el| el.text().collect::<String>());

    if let Some(ref raw_ssr) = ssr_text {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_ssr) {
            ssr_total = find_json_u64(&val, "total");
            if items.is_empty() {
                let mut ssr_ids = Vec::new();
                collect_json_published_file_ids(&val, &mut ssr_ids, &mut seen);
                for published_file_id in ssr_ids {
                    items.push(WorkshopItemDetails {
                        published_file_id,
                        app_id,
                        title: String::new(),
                        author: String::new(),
                        description: String::new(),
                        preview_url: String::new(),
                        preview_urls: Vec::new(),
                        file_url: None,
                        file_size: 0,
                        time_updated: 0,
                        subscriptions: 0,
                        tags: Vec::new(),
                        children: Vec::new(),
                        is_collection: false,
                    });
                }
            }
        }
    }

    if items.is_empty() {
        if let Ok(ssr_link_sel) = Selector::parse("a[href*=\"filedetails\"]") {
            for a in doc.select(&ssr_link_sel) {
                let Some(href) = a.value().attr("href") else {
                    continue;
                };
                let Some(cap) = url_re.captures(href) else {
                    continue;
                };
                let Some(m) = cap.get(1).or_else(|| cap.get(2)) else {
                    continue;
                };
                let published_file_id = m.as_str().to_string();
                if !seen.insert(published_file_id.clone()) {
                    continue;
                }

                let preview_url = img_sel
                    .as_ref()
                    .and_then(|s| a.select(s).next())
                    .and_then(|el| el.value().attr("src"))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();

                let title = a
                    .value()
                    .attr("title")
                    .or_else(|| a.value().attr("aria-label"))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        a.text()
                            .collect::<String>()
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                    });

                items.push(WorkshopItemDetails {
                    published_file_id,
                    app_id,
                    title,
                    author: String::new(),
                    description: String::new(),
                    preview_url,
                    preview_urls: Vec::new(),
                    file_url: None,
                    file_size: 0,
                    time_updated: 0,
                    subscriptions: 0,
                    tags: Vec::new(),
                    children: Vec::new(),
                    is_collection: false,
                });
            }
        }
    }

    let next_page_marker = format!("p={}", current_page + 1);
    let has_pagebtn_next = pagebtn_sel
        .as_ref()
        .map(|sel| {
            doc.select(sel).any(|el| {
                let text = el.text().collect::<String>();
                let href = el.value().attr("href").unwrap_or("");
                let disabled = el
                    .value()
                    .attr("class")
                    .is_some_and(|c| c.contains("disabled"));
                !disabled
                    && (text.contains('>')
                        || text.to_ascii_lowercase().contains("next")
                        || href.contains(&next_page_marker))
            })
        })
        .unwrap_or(false);

    let has_any_next_link = Selector::parse("a[href]")
        .ok()
        .map(|sel| {
            doc.select(&sel).any(|el| {
                let href = el.value().attr("href").unwrap_or("");
                href.contains(&format!("?{next_page_marker}"))
                    || href.contains(&format!("&{next_page_marker}"))
            })
        })
        .unwrap_or(false);

    let has_ssr_more = ssr_total
        .map(|total| u64::from(current_page) * 30 < total)
        .unwrap_or(false);

    let has_next_page =
        has_pagebtn_next || has_any_next_link || has_ssr_more || items.len() >= 25;

    (items, has_next_page)
}

fn find_json_u64(val: &serde_json::Value, key: &str) -> Option<u64> {
    match val {
        serde_json::Value::Object(map) => {
            if let Some(v) = map.get(key) {
                if let Some(n) = v.as_u64() {
                    return Some(n);
                }
                if let Some(s) = v.as_str() {
                    if let Ok(n) = s.trim().parse::<u64>() {
                        return Some(n);
                    }
                }
            }
            for child in map.values() {
                if let Some(found) = find_json_u64(child, key) {
                    return Some(found);
                }
            }
            None
        }
        serde_json::Value::Array(arr) => {
            for child in arr {
                if let Some(found) = find_json_u64(child, key) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn collect_json_published_file_ids(
    val: &serde_json::Value,
    out: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    match val {
        serde_json::Value::Object(map) => {
            if let Some(v) = map.get("publishedfileid") {
                let id_opt = v
                    .as_str()
                    .map(|s| s.trim().to_string())
                    .or_else(|| v.as_u64().map(|n| n.to_string()));
                if let Some(id) = id_opt {
                    if bare_id_regex().is_match(&id) && seen.insert(id.clone()) {
                        out.push(id);
                    }
                }
            }
            for child in map.values() {
                collect_json_published_file_ids(child, out, seen);
            }
        }
        serde_json::Value::Array(arr) => {
            for child in arr {
                collect_json_published_file_ids(child, out, seen);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_api_key_masks_query_secret() {
        let raw = "error sending request for url (https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/?key=ABCDEF0123456789&appid=294100&page=1)";
        let masked = redact_api_key(raw);
        assert!(!masked.contains("ABCDEF0123456789"));
        assert!(masked.contains("key=***&appid=294100"));
    }

    #[test]
    fn parse_workshop_input_handles_all_formats_and_deduplicates_in_order() {
        let raw = "
            https://steamcommunity.com/sharedfiles/filedetails/?id=123456789
            https://steamcommunity.com/workshop/filedetails/?searchtext=gmod&id=987654321
            steam://url/CommunityFilePage/555666777
            123456789, 112233445; 987654321
            not_an_id 123 999888777666555444
        ";
        let ids = parse_workshop_input(raw);
        assert_eq!(
            ids,
            vec!["123456789", "987654321", "555666777", "112233445"]
        );
    }

    #[test]
    fn deserialize_published_file_details_accepts_strings_or_integers() {
        let json = r#"{
            "response": {
                "publishedfiledetails": [
                    {
                        "publishedfileid": 284719201,
                        "result": "1",
                        "consumer_app_id": "4000",
                        "title": "Test Mod",
                        "file_size": "1048576",
                        "time_updated": 1700000000,
                        "subscriptions": "42000",
                        "file_type": 2,
                        "file_url": "",
                        "tags": [{"tag": "Addon"}],
                        "children": [{"publishedfileid": 111222333, "filetype": "0"}]
                    }
                ]
            }
        }"#;
        let parsed: GetPublishedFileDetailsEnvelope = serde_json::from_str(json).unwrap();
        let detail = parsed
            .response
            .publishedfiledetails
            .into_iter()
            .next()
            .unwrap()
            .into_workshop_item();
        assert_eq!(detail.published_file_id, "284719201");
        assert_eq!(detail.app_id, 4000);
        assert_eq!(detail.file_size, 1_048_576);
        assert_eq!(detail.time_updated, 1_700_000_000);
        assert_eq!(detail.subscriptions, 42_000);
        assert!(detail.is_collection);
        assert_eq!(detail.file_url, None);
        assert_eq!(detail.children, vec!["111222333"]);
    }

    #[test]
    fn scrape_required_items_extracts_unique_dependencies() {
        let html = r#"
            <div id="RequiredItems">
                <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=111111111">Dep 1</a>
                <a href="https://steamcommunity.com/workshop/filedetails/?id=222222222">Dep 2</a>
                <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=111111111">Dup</a>
                <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=999999999">Self</a>
            </div>
        "#;
        let deps = parse_required_items_from_html(html, "999999999");
        assert_eq!(deps, vec!["111111111", "222222222"]);
    }

    #[test]
    fn parse_browse_html_supports_classic_workshop_items() {
        let html = r##"
            <div class="workshopBrowseItems">
                <div class="workshopItem">
                    <a class="ugc" href="https://steamcommunity.com/sharedfiles/filedetails/?id=111222333" data-publishedfileid="111222333">
                        <img class="workshopItemPreviewImage" src="https://example.com/a.jpg" />
                    </a>
                    <div class="workshopItemTitle">Classic Mod A</div>
                    <div class="workshopItemAuthorName"><a href="#">AuthorA</a></div>
                </div>
                <div class="workshopItem">
                    <a class="ugc" href="https://steamcommunity.com/sharedfiles/filedetails/?id=444555666">
                        <img class="workshopItemPreviewImage" src="https://example.com/b.jpg" />
                    </a>
                    <div class="workshopItemTitle">Classic Mod B</div>
                    <div class="workshopItemAuthorName">AuthorB</div>
                </div>
            </div>
            <div class="workshopBrowsePagingControls">
                <a class="pagebtn" href="?appid=4000&p=2">&gt;</a>
            </div>
        "##;
        let (items, has_next) = parse_browse_html(html, 1, 4000);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].published_file_id, "111222333");
        assert_eq!(items[0].title, "Classic Mod A");
        assert_eq!(items[0].author, "AuthorA");
        assert_eq!(items[0].preview_url, "https://example.com/a.jpg");
        assert_eq!(items[1].published_file_id, "444555666");
        assert!(has_next);
    }

    #[test]
    fn parse_browse_html_supports_react_ssr_links_and_valve_ssr_data() {
        let html_links_only = r#"
            <div class="_1a2b3c">
                <a class="_9x8y7z" href="https://steamcommunity.com/sharedfiles/filedetails/?id=777888999">
                    <img src="https://example.com/ssr1.jpg" />
                    <span>SSR Mod One</span>
                </a>
                <a class="_9x8y7z" href="https://steamcommunity.com/sharedfiles/filedetails/?id=777888999">Duplicate Link</a>
                <a class="_9x8y7z" href="https://steamcommunity.com/sharedfiles/filedetails/?id=123123123" title="SSR Mod Two"></a>
            </div>
            <a href="/workshop/browse/?appid=4000&p=2">Next</a>
        "#;
        let (items, has_next) = parse_browse_html(html_links_only, 1, 4000);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].published_file_id, "777888999");
        assert_eq!(items[0].title, "SSR Mod One");
        assert_eq!(items[0].preview_url, "https://example.com/ssr1.jpg");
        assert_eq!(items[1].published_file_id, "123123123");
        assert_eq!(items[1].title, "SSR Mod Two");
        assert!(has_next);

        let html_ssr_json = r#"
            <script id="valve-ssr-data" type="application/json">
                {"data":{"total":120,"items":[{"publishedfileid":"555444333"},{"publishedfileid":666555444}]}}
            </script>
        "#;
        let (ssr_items, ssr_next) = parse_browse_html(html_ssr_json, 1, 4000);
        assert_eq!(ssr_items.len(), 2);
        assert_eq!(ssr_items[0].published_file_id, "555444333");
        assert_eq!(ssr_items[1].published_file_id, "666555444");
        assert!(ssr_next);
    }
}
