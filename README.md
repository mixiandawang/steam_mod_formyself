# SWorkshop Downloader

Desktop Steam Workshop Downloader & Mod Manager built with **Rust + Tauri v2 + React/TypeScript** for Windows (targeting standalone / non-Steam / cracked game installations).

## Highlights

- **Dual-Path Workshop Downloader**: Direct HTTP fast-path with automatic fallback to portable SteamCMD (piped anonymous engine on Windows).
- **Automatic `#RequiredItems` Dependency Resolution**: Recursively resolves and queues Steam Workshop required mods from both URL input and the built-in Workshop Browser.
- **Zero-Key Workshop Browser**: Browse, search, filter, and queue Steam Workshop items without requiring a Steam Web API key.
- **Cracked / Standalone Game Scanner & Mod Library**: Detect local game directories, install/uninstall/toggle mods (`LocalMods` / custom subfolders), check mod updates on startup, 1-click **Update All**, and export/import modlists.
- **SoftGlass UI + Dual Themes**: Frameless dark UI with `framer-motion` spring choreography, **Obsidian** & **Vermilion Alley** themes, EN/VI localization, and zero-reset tab persistence.
- **Signed Auto-Updates via GitHub Releases**: Uses Tauri v2 `tauri-plugin-updater` with minisign signature verification against GitHub Releases (`latest.json`).

## Download

Grab the latest release from [GitHub Releases](https://github.com/ZerosSyrex/SWorkshop-Downloader/releases/latest):

- **`SWorkshop Downloader_<version>_x64-setup.exe`** — Standard Windows installer with automatic background update checks and 1-click **Update & Restart**.
- **`SWorkshop-Downloader-v<version>-portable-x64.zip`** — Zero-install Portable edition (`portable.flag` stores all app data under `./data`).

## Build from Source (Windows x64)

Prerequisites: Node.js 22+, Rust stable (`x86_64-pc-windows-msvc`), Visual Studio Build Tools (C++ workload).

```powershell
npm.cmd ci
cargo test --manifest-path src-tauri/Cargo.toml
npm.cmd run tauri build
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/package-portable.ps1
```

## Shipping a New Auto-Update Release

Bump version across `package.json`, `src-tauri/tauri.conf.json`, and `src-tauri/Cargo.toml`, tag, and push in one command:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/release.ps1 -Version 0.1.1
```

GitHub Actions (`.github/workflows/release.yml`) automatically runs `cargo test`, builds & signs the NSIS installer, publishes `latest.json`, and attaches the Portable ZIP to the release.
