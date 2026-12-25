# SWorkshop Downloader

A Windows desktop tool for browsing, downloading and managing Steam Workshop mods. Built with Tauri 2 + React + Rust — a single executable, local SQLite storage, no cloud service required.

> This repository is a **locally modified fork** of [ZerosSyrex/SWorkshop-Downloader](https://github.com/ZerosSyrex/SWorkshop-Downloader), containing a number of networking, UI and security fixes. All original copyright belongs to the upstream author.

[中文文档](README.md)

---

## Features

### Steam Workshop
- Search the Workshop by AppID or game name, with sorting (most popular, most recent, highest rated, most subscribed), keyword and tag filters, and pagination
- Right-hand detail panel: cover image, screenshot gallery, file size, last update, subscriptions, tags, and the full description (fetched from `GetPublishedFileDetails` instead of the one-liner in the list response)
- BBCode rendering for descriptions (tolerant stack-based parser), with one-click translation into Chinese cached locally
- Cards in the list support direct download and favorite; clicking the title opens the details
- Dependency (required mods) dialog: already-installed items are greyed out and locked, missing ones are checkable, and only the checked ones get installed
- External links found in a description are extracted into an "External distribution" section (Nexus / GitHub / author site, etc.) that opens directly

### Multi-source discovery
- Thunderstore: pick a community, then search packages; rebuild index, sort, one-click install into a target folder
- GitHub: repository search
- Nexus Mods: requires a personal API key; supports latest / updated / trending, with fuzzy matching of the game domain against loaded games
- ModDB: keyword search (the site is behind Cloudflare, so when the server request returns 403 the app falls back to opening the results page in your browser)
- A consistent right-hand detail panel with optional auto-translation of descriptions

### Local games and mapping
- Automatic Steam library discovery (parses `libraryfolders.vdf`, scans both `appworkshop_*.acf` and `appmanifest_*.acf`, so games that never used the Workshop are still listed)
- Cracked / portable install detection: recognizes `steam_appid.txt`, `steam_settings/`, `steam_emu.ini`, `flt.ini`, `tenoke.ini`, `codex.ini`, `rune.ini`, and known executables, with a generic fallback that accepts any likely main executable (blacklisting installers and crash reporters)
- For scan results, the app can look up the AppID from the folder or exe name: a unique match is filled in automatically, multiple matches are offered as a list for you to choose, and manual entry is always available
- The mapping table supports creating new profiles, editing and deleting; drive letters are normalized to uppercase
- "My Games" page: lists only games that were detected and mapped, with cover art and installed mod counts, expandable into the mod list

### Mod library and favorites
- The mod library is grouped by game: a wall of game cards, then the mod list for the selected game
- Enable / disable, uninstall, check for updates, export / import mod lists
- Favorites are grouped by game (game card wall → open one game's favorites), with the source shown only as a label

### Downloads and networking
- Queue with concurrency, pause, cancel, retry and "clear completed"
- Generic link downloads use multi-threaded HTTP Range chunks (concurrency configurable), falling back to a single thread when the server does not support Range
- Three routing modes: auto (follow the system proxy), direct (ignore all proxies — suited for hosts-based reverse proxies like Steam++), and manual proxy
- Network self-check: concurrently probes the Steam API, Steam Community and Thunderstore, and reports stable / usable / unavailable based on consecutive successes, with automatic detection and repair of the route
- Separate timeout policies for queries and downloads: API calls have a global timeout, file downloads only keep a connect timeout

### Miscellaneous
- UI in Simplified Chinese / English / Tiếng Việt
- Custom accent color, background image and opacity
- Three data directory locations: next to the executable, the system AppData folder, or a custom folder (migrated automatically when switching)

---

## Tech stack

| Layer | Choice |
|---|---|
| Desktop shell | Tauri 2 |
| Frontend | React 18, TypeScript, Vite 6, framer-motion, lucide-react |
| Backend | Rust (reqwest + rustls, rusqlite, scraper, zip / sevenz-rust2 / tar / flate2) |
| Storage | SQLite (single file inside the data directory) |
| Downloads | SteamCMD (Workshop items) + a custom multi-threaded HTTP Range downloader (arbitrary links / Thunderstore packages) |

---

## Requirements

- Windows 10 / 11 (x64) with the WebView2 runtime (bundled with Windows 11)
- Node.js 18+
- Rust (stable) + MSVC build tools + Windows SDK
- Optional: SteamCMD (the app can download and initialize it automatically)

## Development and build

```powershell
npm install
npm run tauri dev          # development mode
```

Release build (the environment variables below are the ones used on the author's machine, to stop Git's bundled `link.exe` from shadowing the MSVC linker):

```powershell
$msvc='C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207'
$sdk='C:\Program Files (x86)\Windows Kits\10'
$env:RUSTUP_HOME='D:\TOOL\rust\rustup'; $env:CARGO_HOME='D:\TOOL\rust\cargo'
$env:PATH="$msvc\bin\Hostx64\x64;D:\TOOL\rust\cargo\bin;D:\TOOL\Nodejs;$env:PATH"
$env:INCLUDE="$msvc\include;$sdk\Include\10.0.26100.0\ucrt;$sdk\Include\10.0.26100.0\um;$sdk\Include\10.0.26100.0\shared;$sdk\Include\10.0.26100.0\winrt;$sdk\Include\10.0.26100.0\cppwinrt"
$env:LIB="$msvc\lib\x64;$sdk\Lib\10.0.26100.0\ucrt\x64;$sdk\Lib\10.0.26100.0\um\x64"

cd <project root>
npm.cmd run tauri build -- --no-bundle   # produces only the exe, no installer
# Drop --no-bundle when you need an installer; signing requires TAURI_SIGNING_PRIVATE_KEY
```

> Do **not** use `cargo build --release` to produce a runnable build. It skips the frontend asset embedding, and the app will start to a white window failing to reach `localhost`.

## Configuration

On first launch, complete the following in Settings:

| Item | Purpose | Required |
|---|---|---|
| Steam Web API Key | Workshop lists / details / collection parsing | Strongly recommended |
| Nexus API Key | Nexus results in multi-source search | Optional |
| Routing mode | Auto / Direct / Manual proxy | Depends on your network |
| Translation engine | Auto (MyMemory → Google fallback) / single engine / off | Optional |
| Steam account | Needed to download Workshop items gated on game ownership | Optional (anonymous by default) |

Get keys at Steam `https://steamcommunity.com/dev/apikey` and Nexus `https://www.nexusmods.com/users/myaccount?tab=api`.

---

## Known limitations

- **SteamCMD download permissions**: an anonymous login can only download Workshop items that are open to anonymous access; **items requiring ownership of the game need an account login**. The Web API key plays no part in download authorization. The UI states this explicitly when a download fails.
- **ModDB**: the site enforces Cloudflare checks, so server-side requests usually return 403; the app then falls back to opening the search results in your system browser.
- **Nexus game domains**: the API only accepts the slug used in the site URL (e.g. `stellarblade`, `stardewvalley`), not localized names.
- **Translation**: uses free endpoints (MyMemory / unofficial Google endpoint) that are quota-limited and rate-limited. Long descriptions are translated in segments, and results are cached locally for 90 days.
- **Icons**: cover art for local games comes from the Steam CDN first, then falls back to `*.ico / logo.png / icon.png` inside the game folder, and finally to the first letter of the name.
- Automatic AppID detection relies on store search, so sequel, soundtrack and same-name matches produce multiple candidates that need manual confirmation.

---

## Project layout

```
src/                    frontend
  components/           shared components (BBCode, dependency picker, game icon, log drawer, ...)
  views/                pages (queue, workshop browser, multi-source, mod library, my games, favorites, games & profiles, settings)
  lib/                  Tauri IPC wrappers, BBCode parser, theming
  i18n/                 zh / en / vi
src-tauri/
  src/                  Rust backend (steam_api, steam_lib, scanner, installer, queue, downloader, sources, net, ...)
  tauri.conf.json       app configuration
```

## Data directory

The location can be switched under Settings → Data location:

```
<data dir>/
  sworkshop.db          SQLite database
  logs/app.log          runtime log
  staging/              download staging
  steamcmd/             SteamCMD runtime
```

---

## Disclaimer

- This tool is intended for **managing and downloading content you are entitled to access**. Download permission for Workshop items is determined by Steam and by game ownership; this project **provides no way to bypass that permission**.
- Obtaining access-controlled content through third-party mirrors, borrowed credentials or similar means may violate the Steam Subscriber Agreement and put your account at risk. This project is not affiliated with such use.
- Check the license of every mod you download; redistributing someone else's work requires the author's permission.

## Credits

- Upstream project: [ZerosSyrex/SWorkshop-Downloader](https://github.com/ZerosSyrex/SWorkshop-Downloader)
- Built on Tauri, React and the Rust ecosystem, plus the public APIs of [Thunderstore](https://thunderstore.io), [Nexus Mods](https://www.nexusmods.com) and [ModDB](https://www.moddb.com)
