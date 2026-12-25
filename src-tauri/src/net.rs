//! Network routing helpers: Steam++ (Watt Toolkit) uses a hosts override plus a local
//! HTTPS reverse proxy, while Clash/other tools use a system HTTP proxy. Only one of them
//! can win per request, so the client must be able to pick the route explicitly.

use crate::error::AppError;
use crate::models::{NetworkDiagnostics, NetworkProbe};
use std::time::{Duration, Instant};

const CHROME_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub const MODE_AUTO: &str = "auto";
pub const MODE_DIRECT: &str = "direct";
pub const MODE_MANUAL: &str = "manual";

/// Builds a client for one routing mode.
/// - `proxy_url = None`      → auto: default reqwest behaviour (environment/system proxy)
/// - `proxy_url = Some("")`  → direct: ignores every proxy, so a hosts-based Steam++ reverse proxy wins
/// - `proxy_url = Some(url)` → manual: connects through the given proxy URL (http/socks5)
pub fn build_client(app_version: &str, proxy_url: Option<&str>) -> Result<reqwest::Client, reqwest::Error> {
    let builder = base_builder(app_version).timeout(Duration::from_secs(45));
    build_routed(builder, proxy_url).build()
}

/// Same routing and connection settings as `build_client`, but **without** the global
/// request timeout: a multi-GB file download legitimately runs far longer than 45s.
/// Only `connect_timeout` is kept, so a dead route still fails fast.
pub fn build_download_client(
    version: &str,
    proxy_url: Option<&str>,
) -> Result<reqwest::Client, reqwest::Error> {
    let builder = base_builder(version);
    build_routed(builder, proxy_url).build()
}

fn base_builder(app_version: &str) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(format!("SWorkshopDownloader/{app_version}"))
        .connect_timeout(Duration::from_secs(15))
        .pool_idle_timeout(Duration::from_secs(90))
}

/// Applies the routing mode shared by every client this app builds.
fn build_routed(
    mut builder: reqwest::ClientBuilder,
    proxy_url: Option<&str>,
) -> reqwest::ClientBuilder {
    match proxy_url.map(str::trim) {
        Some("") => {
            builder = builder.no_proxy();
        }
        Some(url) if !url.is_empty() => {
            match reqwest::Proxy::all(url) {
                Ok(proxy) => builder = builder.proxy(proxy),
                Err(err) => {
                    crate::logger::warn("net", &format!("invalid proxy '{url}': {err}; falling back to system proxy"));
                }
            }
        }
        _ => {
            // Auto: honour the Windows system proxy (Clash / v2rayN / etc.).
            if let Some(system) = windows_system_proxy() {
                match reqwest::Proxy::all(&system) {
                    Ok(proxy) => {
                        builder = builder.proxy(proxy);
                        crate::logger::info("net", &format!("using system proxy {system}"));
                    }
                    Err(err) => {
                        crate::logger::warn("net", &format!("system proxy '{system}' rejected: {err}"));
                    }
                }
            }
        }
    }

    builder
}

/// Reads the hosts file and reports whether Steam-related domains point at localhost.
pub fn detect_steam_hosts_override() -> (bool, Vec<String>) {
    let mut entries = Vec::new();
    let mut detected = false;

    #[cfg(windows)]
    let hosts_path = std::path::PathBuf::from(
        std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()),
    )
    .join("System32\\drivers\\etc\\hosts");
    #[cfg(not(windows))]
    let hosts_path = std::path::PathBuf::from("/etc/hosts");

    let Ok(content) = std::fs::read_to_string(&hosts_path) else {
        return (false, entries);
    };

    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(address) = parts.next() else { continue };
        let is_local = address == "127.0.0.1" || address == "::1" || address == "0.0.0.0";
        if !is_local {
            continue;
        }
        for host in parts {
            let host_lower = host.to_ascii_lowercase();
            if host_lower.contains("steamcommunity")
                || host_lower.contains("steampowered")
                || host_lower.contains("steamstatic")
                || host_lower.contains("steampp")
            {
                detected = true;
                if !entries.iter().any(|existing: &String| existing == host) {
                    entries.push(host.to_string());
                }
            }
        }
    }

    entries.truncate(12);
    (detected, entries)
}

/// Reads the WinINET system proxy (what Clash / v2rayN switch on when you enable
/// "system proxy"). reqwest only reads environment variables, so we read the registry
/// ourselves — otherwise the app silently bypasses the user's proxy.
pub fn windows_system_proxy() -> Option<String> {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;

        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings")
            .ok()?;
        let enabled: u32 = key.get_value("ProxyEnable").unwrap_or(0);
        if enabled == 0 {
            return None;
        }
        let server: String = key.get_value("ProxyServer").ok()?;
        let server = server.trim();
        if server.is_empty() {
            return None;
        }
        // Formats: "127.0.0.1:7897" or "http=127.0.0.1:7897;https=127.0.0.1:7897".
        let candidate = server
            .split(';')
            .find_map(|part| {
                let (scheme, address) = part.split_once('=')?;
                if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") {
                    Some(address.trim().to_string())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| server.to_string());

        if candidate.contains("://") {
            Some(candidate)
        } else {
            Some(format!("http://{candidate}"))
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Two-tier network verdict used by the auto-fix loop.
///
/// * `Stable` — Steam Web API, steamcommunity and Thunderstore all answer.
/// * `Usable` — the core pair (Steam Web API + Thunderstore) answers but the
///   community site is blocked; browsing/downloading still work partly.
/// * `Down`   — a core endpoint failed, so switching the route is worth trying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetHealth {
    Stable,
    Usable,
    Down,
}

impl NetHealth {
    pub fn as_str(self) -> &'static str {
        match self {
            NetHealth::Stable => "stable",
            NetHealth::Usable => "usable",
            NetHealth::Down => "down",
        }
    }

    pub fn is_healthy(self) -> bool {
        !matches!(self, NetHealth::Down)
    }
}

/// Fast reachability check used by the auto-fix loop.
pub async fn network_check(client: &reqwest::Client) -> (NetHealth, String) {
    const ENDPOINTS: [(&str, &str); 3] = [
        (
            "api.steampowered.com",
            "https://api.steampowered.com/ISteamWebAPIUtil/GetServerInfo/v1/",
        ),
        ("steamcommunity.com", "https://steamcommunity.com/workshop/"),
        (
            "thunderstore.io",
            "https://thunderstore.io/api/experimental/community/",
        ),
    ];

    let (steam_api, steam_community, thunderstore) = tokio::join!(
        probe_fast(client, ENDPOINTS[0].1),
        probe_fast(client, ENDPOINTS[1].1),
        probe_fast(client, ENDPOINTS[2].1),
    );

    let steam_api_ok = steam_api.is_ok();
    let steam_community_ok = steam_community.is_ok();
    let thunderstore_ok = thunderstore.is_ok();

    let health = if steam_api_ok && steam_community_ok && thunderstore_ok {
        NetHealth::Stable
    } else if steam_api_ok && thunderstore_ok {
        NetHealth::Usable
    } else {
        NetHealth::Down
    };

    let detail = format!(
        "steam_api={} steam_community={} thunderstore={}",
        probe_label(&steam_api),
        probe_label(&steam_community),
        probe_label(&thunderstore),
    );

    (health, detail)
}

/// "OK" or `FAIL(reason)` so the self-check progress line stays actionable.
fn probe_label(result: &Result<u16, String>) -> String {
    match result {
        Ok(_) => "OK".to_string(),
        Err(err) => format!("FAIL({})", short_reason(err)),
    }
}

fn short_reason(err: &str) -> String {
    let lower = err.to_ascii_lowercase();
    let reason = if lower.contains("timed out") || lower.contains("timeout") {
        "timeout".to_string()
    } else if lower.contains("certificate") || lower.contains("tls") || lower.contains("handshake")
    {
        "tls".to_string()
    } else if lower.contains("dns") || lower.contains("resolve") {
        "dns".to_string()
    } else if lower.contains("connection refused") {
        "refused".to_string()
    } else if lower.contains("reset") {
        "reset".to_string()
    } else if lower.contains("http ") {
        err.trim().to_string()
    } else {
        err.chars().take(48).collect::<String>()
    };
    reason
}

/// A proxied route needs 4-9s for the community site and sometimes drops a single
/// TLS handshake, so one short attempt would report a healthy route as broken.
async fn probe_fast(client: &reqwest::Client, url: &str) -> Result<u16, String> {
    const ATTEMPTS: u32 = 2;
    let mut last_error = String::new();

    for attempt in 1..=ATTEMPTS {
        match client
            .get(url)
            .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
            .timeout(Duration::from_secs(10))
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() || status.is_redirection() {
                    return Ok(status.as_u16());
                }
                return Err(format!("HTTP {}", status.as_u16()));
            }
            Err(err) => {
                last_error = describe_probe_error(&err);
                if attempt < ATTEMPTS {
                    tokio::time::sleep(Duration::from_millis(600)).await;
                }
            }
        }
    }

    Err(last_error)
}

/// reqwest's Display only shows the top-level message; the real cause (timeout /
/// TLS / DNS) lives in the source chain.
fn describe_probe_error(err: &reqwest::Error) -> String {
    let mut parts = vec![err.to_string()];
    let mut source = std::error::Error::source(err);
    while let Some(cause) = source {
        parts.push(cause.to_string());
        source = cause.source();
    }
    parts.join(" | ")
}

/// Probes the well-known local proxy ports (Clash / v2rayN / Steam++ style).
pub fn detect_local_proxy_ports() -> Vec<u16> {
    const CANDIDATES: [u16; 6] = [7890, 7891, 7897, 1080, 10808, 8080];
    CANDIDATES
        .iter()
        .copied()
        .filter(|port| {
            let address = std::net::SocketAddr::from(([127, 0, 0, 1], *port));
            std::net::TcpStream::connect_timeout(&address, Duration::from_millis(180)).is_ok()
        })
        .collect()
}

/// Short, human-readable description of the proxy the system would use.
pub fn system_proxy_summary() -> String {
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return format!("{key}={trimmed}");
            }
        }
    }
    if let Some(system) = windows_system_proxy() {
        return format!("WinINET={system}");
    }
    String::new()
}

async fn probe(client: &reqwest::Client, target: &str, url: &str) -> NetworkProbe {
    let started = Instant::now();
    let result = client
        .get(url)
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .header(reqwest::header::ACCEPT, "text/html,application/json;q=0.9,*/*;q=0.8")
        .timeout(Duration::from_secs(12))
        .send()
        .await;

    let elapsed_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(resp) => {
            let status = resp.status().as_u16();
            NetworkProbe {
                target: target.to_string(),
                url: url.to_string(),
                ok: resp.status().is_success() || resp.status().is_redirection(),
                status,
                elapsed_ms,
                detail: resp.status().canonical_reason().unwrap_or("").to_string(),
            }
        }
        Err(err) => NetworkProbe {
            target: target.to_string(),
            url: url.to_string(),
            ok: false,
            status: 0,
            elapsed_ms,
            detail: err.to_string(),
        },
    }
}

/// Measures reachability of the endpoints this app depends on, through one client.
pub async fn run_diagnostics(
    client: &reqwest::Client,
    mode: &str,
    proxy_url: &str,
) -> Result<NetworkDiagnostics, AppError> {
    let (steam_hosts_override, hosts_entries) = detect_steam_hosts_override();

    let targets = [
        ("steamcommunity.com", "https://steamcommunity.com/workshop/"),
        (
            "api.steampowered.com",
            "https://api.steampowered.com/ISteamWebAPIUtil/GetServerInfo/v1/",
        ),
        (
            "store.steampowered.com",
            "https://store.steampowered.com/api/storesearch/?term=portal&cc=CN&l=schinese",
        ),
        ("thunderstore.io", "https://thunderstore.io/api/experimental/community/"),
    ];

    let (a, b, c, d) = tokio::join!(
        probe(client, targets[0].0, targets[0].1),
        probe(client, targets[1].0, targets[1].1),
        probe(client, targets[2].0, targets[2].1),
        probe(client, targets[3].0, targets[3].1),
    );
    let probes = vec![a, b, c, d];

    let steam_ok = probes.first().map(|probe| probe.ok).unwrap_or(false);
    let any_failed = probes.iter().any(|probe| !probe.ok);

    let hint_code = if steam_hosts_override {
        if mode == MODE_AUTO && !steam_ok {
            "steampp_bypassed"
        } else {
            "steampp_active"
        }
    } else if !any_failed {
        "ok"
    } else if !steam_ok {
        "failing"
    } else {
        "steampp_inactive"
    };

    Ok(NetworkDiagnostics {
        mode: mode.to_string(),
        proxy_url: proxy_url.to_string(),
        system_proxy: system_proxy_summary(),
        local_proxy_ports: detect_local_proxy_ports(),
        steam_hosts_override,
        hosts_entries,
        hint_code: hint_code.to_string(),
        probes,
    })
}
