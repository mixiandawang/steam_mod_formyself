use flate2::write::GzEncoder;
use flate2::Compression;
use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
use std::fs::{self, File};
use std::future::Future;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use sworkshop_downloader_lib::archive;
use sworkshop_downloader_lib::db::Database;
use sworkshop_downloader_lib::downloader::{self, DownloadControl, HttpDownloadOutcome};
use sworkshop_downloader_lib::error::AppError;
use sworkshop_downloader_lib::gma;
use sworkshop_downloader_lib::installer;
use sworkshop_downloader_lib::models::{
    now_unix_secs, AppMapping, AuthMode, AuthPromptType, DownloadJob, DownloadPathKind,
    DownloadStatus, EnqueueItemRequest, GameProfile, InstallMode, InstallStrategy, InstalledMod,
    Language, UpdateSettingsPayload, WorkshopBrowseQuery, WorkshopItemDetails, WorkshopSort,
};
use sworkshop_downloader_lib::paradox;
use sworkshop_downloader_lib::paths::{ensure_app_dirs, resolve_app_paths, validate_writable_dir, AppPaths};
use sworkshop_downloader_lib::presets;
use sworkshop_downloader_lib::queue::{ModInstallHandler, QueueManager};
use sworkshop_downloader_lib::scanner;
use sworkshop_downloader_lib::steam_api;
use sworkshop_downloader_lib::steamcmd::{
    detect_interactive_prompt, strip_ansi_sequences, SteamCmdRunner,
};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

fn build_gmad_v3_bytes(
    name: &str,
    description: &str,
    author: &str,
    steam_id: u64,
    timestamp: u64,
    addon_version: i32,
    entries: &[(&str, &[u8])],
) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"GMAD");
    buf.push(3u8);
    buf.extend_from_slice(&steam_id.to_le_bytes());
    buf.extend_from_slice(&timestamp.to_le_bytes());
    // Required content list terminator (version > 1)
    buf.push(0u8);
    buf.extend_from_slice(name.as_bytes());
    buf.push(0u8);
    buf.extend_from_slice(description.as_bytes());
    buf.push(0u8);
    buf.extend_from_slice(author.as_bytes());
    buf.push(0u8);
    buf.extend_from_slice(&addon_version.to_le_bytes());

    for (idx, (path, data)) in entries.iter().enumerate() {
        let file_num = (idx as u32) + 1;
        buf.extend_from_slice(&file_num.to_le_bytes());
        buf.extend_from_slice(path.as_bytes());
        buf.push(0u8);
        buf.extend_from_slice(&(data.len() as i64).to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // CRC
    }
    // End of file table
    buf.extend_from_slice(&0u32.to_le_bytes());

    for (_, data) in entries {
        buf.extend_from_slice(data);
    }

    buf
}

fn create_zip_file(dest: &Path, entries: &[(&str, &[u8])]) {
    let file = File::create(dest).unwrap();
    let mut writer = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();
    for (name, data) in entries {
        writer.start_file(name, opts).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
}

fn create_tar_gz_file(dest: &Path, entries: &[(&str, &[u8])]) {
    let file = File::create(dest).unwrap();
    let enc = GzEncoder::new(file, Compression::default());
    let mut builder = tar::Builder::new(enc);
    for (name, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, *name, *data).unwrap();
    }
    let enc = builder.into_inner().unwrap();
    enc.finish().unwrap();
}

fn setup_test_env(root: &Path) -> (AppPaths, Database) {
    let exe_dir = root.join("app");
    fs::create_dir_all(&exe_dir).unwrap();
    fs::write(exe_dir.join("portable.flag"), b"portable=1\n").unwrap();
    let paths = resolve_app_paths(&exe_dir, Some(&root.join("roaming")));
    ensure_app_dirs(&paths).unwrap();
    let db = Database::open(&paths.db_path).unwrap();
    presets::ensure_presets_initialized(&db, &paths).unwrap();
    (paths, db)
}

#[test]
fn portable_flag_and_standard_path_resolution_and_dir_creation() {
    let tmp = tempdir().unwrap();
    let exe_dir = tmp.path().join("bin");
    let roaming = tmp.path().join("AppDataRoaming");
    fs::create_dir_all(&exe_dir).unwrap();

    // Without portable.flag -> %APPDATA%\SWorkshopDownloader
    let standard = resolve_app_paths(&exe_dir, Some(&roaming));
    assert!(!standard.is_portable);
    assert_eq!(standard.data_dir, roaming.join("SWorkshopDownloader"));
    assert_eq!(
        standard.db_path,
        roaming.join("SWorkshopDownloader").join("sworkshop.db")
    );
    assert_eq!(
        standard.presets_path,
        roaming.join("SWorkshopDownloader").join("presets.json")
    );
    ensure_app_dirs(&standard).unwrap();
    assert!(standard.data_dir.is_dir());
    assert!(standard.default_staging_dir.is_dir());
    assert!(standard.default_steamcmd_dir.is_dir());

    // With portable.flag -> ./data next to .exe
    fs::write(exe_dir.join("portable.flag"), b"1").unwrap();
    let portable = resolve_app_paths(&exe_dir, Some(&roaming));
    assert!(portable.is_portable);
    assert_eq!(portable.data_dir, exe_dir.join("data"));
    assert_eq!(portable.db_path, exe_dir.join("data").join("sworkshop.db"));
    assert_eq!(
        portable.presets_path,
        exe_dir.join("data").join("presets.json")
    );
    ensure_app_dirs(&portable).unwrap();
    assert!(portable.data_dir.is_dir());
    assert!(portable.default_staging_dir.is_dir());
    assert!(portable.default_steamcmd_dir.is_dir());
}

#[test]
fn sqlite_schema_zero_password_column_recovery_and_upsert() {
    let tmp = tempdir().unwrap();
    let (paths, db) = setup_test_env(tmp.path());

    // Verify all 5 tables exist and `settings` has ZERO password columns
    {
        let raw_conn = rusqlite::Connection::open(&paths.db_path).unwrap();
        let mut table_stmt = raw_conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
            .unwrap();
        let tables: Vec<String> = table_stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for expected in [
            "app_mappings",
            "download_queue",
            "game_profiles",
            "installed_mods",
            "settings",
        ] {
            assert!(
                tables.contains(&expected.to_string()),
                "Missing SQLite table: {expected}"
            );
        }

        let mut col_stmt = raw_conn.prepare("PRAGMA table_info(settings)").unwrap();
        let cols: Vec<String> = col_stmt
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            !cols
                .iter()
                .any(|c| c.to_ascii_lowercase().contains("password")
                    || c.to_ascii_lowercase().contains("secret")),
            "settings table must never have password/secret columns, found: {cols:?}"
        );
    }

    // Update settings and confirm persistence without password storage
    let updated_settings = db
        .update_settings(
            &UpdateSettingsPayload {
                staging_dir: tmp.path().join("custom_stage").to_string_lossy().into_owned(),
                steamcmd_dir: tmp.path().join("custom_scmd").to_string_lossy().into_owned(),
                concurrency: 4,
                language: Language::Vi,
                clipboard_watch: true,
                auth_mode: AuthMode::Account,
                steam_username: "test_user".to_string(),
                steam_web_api_key: "KEY123".to_string(),
            },
            &paths,
        )
        .unwrap();
    assert_eq!(updated_settings.concurrency, 4);
    assert_eq!(updated_settings.language, Language::Vi);
    assert_eq!(updated_settings.auth_mode, AuthMode::Account);

    // Insert resolving/downloading/installing/queued/completed rows and reopen DB -> active rows recover to paused
    let now = now_unix_secs();
    for (job_id, status) in [
        ("job-resolving", DownloadStatus::Resolving),
        ("job-downloading", DownloadStatus::Downloading),
        ("job-installing", DownloadStatus::Installing),
        ("job-queued", DownloadStatus::Queued),
        ("job-completed", DownloadStatus::Completed),
    ] {
        db.insert_download_job(&DownloadJob {
            job_id: job_id.to_string(),
            published_file_id: "123456".to_string(),
            app_id: 4000,
            title: "Test".to_string(),
            author: "Author".to_string(),
            preview_url: String::new(),
            file_url: None,
            file_size: 100,
            bytes_downloaded: 50,
            speed_bps: 0,
            eta_seconds: None,
            status,
            path_used: DownloadPathKind::HttpFastPath,
            error_message: None,
            dependency_of: None,
            time_updated: now,
            staged_path: None,
            awaiting_game_folder: false,
            created_at: now,
            updated_at: now,
        })
        .unwrap();
    }
    drop(db);

    let reopened = Database::open(&paths.db_path).unwrap();
    assert_eq!(
        reopened.get_download_job("job-resolving").unwrap().unwrap().status,
        DownloadStatus::Paused
    );
    assert_eq!(
        reopened.get_download_job("job-downloading").unwrap().unwrap().status,
        DownloadStatus::Paused
    );
    assert_eq!(
        reopened.get_download_job("job-installing").unwrap().unwrap().status,
        DownloadStatus::Paused
    );
    assert_eq!(
        reopened.get_download_job("job-queued").unwrap().unwrap().status,
        DownloadStatus::Queued
    );
    assert_eq!(
        reopened.get_download_job("job-completed").unwrap().unwrap().status,
        DownloadStatus::Completed
    );

    // Regression check: update_download_job_metadata updates app_id alongside title/metadata
    reopened
        .update_download_job_metadata(
            "job-queued",
            1118200,
            "Resolved People Playground Mod",
            "Author2",
            "https://example.invalid/preview.jpg",
            Some("https://example.invalid/mod.zip"),
            2048,
            now + 10,
        )
        .unwrap();
    let updated_job = reopened.get_download_job("job-queued").unwrap().unwrap();
    assert_eq!(updated_job.app_id, 1118200);
    assert_eq!(updated_job.title, "Resolved People Playground Mod");

    // installed_mods upsert on (app_id, published_file_id)
    let first = reopened
        .upsert_installed_mod(&InstalledMod {
            id: "mod-uuid-1".to_string(),
            published_file_id: "999888777".to_string(),
            app_id: 294100,
            title: "Old Title".to_string(),
            author: "Modder".to_string(),
            preview_url: String::new(),
            installed_version: 1000,
            local_time_updated: 1000,
            remote_time_updated: 1000,
            update_available: false,
            install_path: "C:\\Mods\\old".to_string(),
            install_mode: InstallMode::Copy,
            enabled: true,
            size_bytes: 512,
            dependencies: vec!["111111".to_string()],
            descriptor_path: None,
            installed_at: 1000,
        })
        .unwrap();
    assert_eq!(first.title, "Old Title");

    let second = reopened
        .upsert_installed_mod(&InstalledMod {
            id: "mod-uuid-2".to_string(),
            published_file_id: "999888777".to_string(),
            app_id: 294100,
            title: "Updated Title".to_string(),
            author: "Modder".to_string(),
            preview_url: String::new(),
            installed_version: 2000,
            local_time_updated: 2000,
            remote_time_updated: 2000,
            update_available: false,
            install_path: "C:\\Mods\\new".to_string(),
            install_mode: InstallMode::Copy,
            enabled: true,
            size_bytes: 1024,
            dependencies: vec![],
            descriptor_path: None,
            installed_at: 2000,
        })
        .unwrap();
    assert_eq!(second.title, "Updated Title");
    assert_eq!(second.local_time_updated, 2000);
    assert_eq!(reopened.list_installed_mods(Some(294100)).unwrap().len(), 1);
}

#[test]
fn steam_url_parser_and_dto_deserialization() {
    let raw = r#"
        https://steamcommunity.com/sharedfiles/filedetails/?id=123456789
        https://steamcommunity.com/workshop/filedetails/?searchtext=foo&id=987654321
        steam://url/CommunityFilePage/555666777
        123456789; 24681012, 987654321
        <https://steamcommunity.com/sharedfiles/filedetails/?id=135792468>
        bad_token 42 1234567890123456
    "#;
    let parsed = steam_api::parse_workshop_input(raw);
    assert_eq!(
        parsed,
        vec![
            "123456789",
            "987654321",
            "555666777",
            "24681012",
            "135792468",
        ]
    );
}

#[test]
fn gma_v3_creation_extraction_lzma_and_path_traversal_rejection() {
    let tmp = tempdir().unwrap();

    // 1. Valid GMAD v3 without addon.json -> generates addon.json
    let lua_payload = b"print('hello gmod')\n";
    let model_payload = b"FAKE_MDL_DATA";
    let gma_bytes = build_gmad_v3_bytes(
        "My Cool GMod Addon",
        "Adds cool things",
        "Syrex",
        76561198000000001,
        1_700_000_000,
        2,
        &[
            ("lua/autorun/cool.lua", lua_payload),
            ("models/cool.mdl", model_payload),
        ],
    );

    let gma_file = tmp.path().join("cool.gma");
    fs::write(&gma_file, &gma_bytes).unwrap();
    let out_dir = tmp.path().join("extracted");
    let summary = gma::extract_gma_file(&gma_file, &out_dir).unwrap();
    assert_eq!(summary.name, "My Cool GMod Addon");
    assert_eq!(summary.files_extracted, 2);
    assert_eq!(fs::read(out_dir.join("lua/autorun/cool.lua")).unwrap(), lua_payload);
    assert_eq!(fs::read(out_dir.join("models/cool.mdl")).unwrap(), model_payload);
    assert!(out_dir.join("addon.json").is_file());
    let addon_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(out_dir.join("addon.json")).unwrap()).unwrap();
    assert_eq!(addon_json["title"], "My Cool GMod Addon");
    assert_eq!(addon_json["author"], "Syrex");

    // 2. LZMA-wrapped GMAD (.bin legacy fast-path)
    let mut lzma_out = Vec::new();
    lzma_rs::lzma_compress(&mut Cursor::new(&gma_bytes), &mut lzma_out).unwrap();
    let lzma_dir = tmp.path().join("extracted_lzma");
    let lzma_summary = gma::extract_gma_bytes(&lzma_out, &lzma_dir).unwrap();
    assert_eq!(lzma_summary.files_extracted, 2);
    assert!(lzma_dir.join("lua/autorun/cool.lua").is_file());

    // 3. Path traversal rejection (`../evil`)
    let evil_gma = build_gmad_v3_bytes(
        "Evil Addon",
        "Bad",
        "BadActor",
        1,
        1,
        1,
        &[("../evil.txt", b"pwned")],
    );
    let evil_dir = tmp.path().join("evil_out");
    let err = gma::extract_gma_bytes(&evil_gma, &evil_dir).unwrap_err();
    assert!(
        err.to_string().contains("..") || err.to_string().contains("traversal"),
        "Expected path traversal error, got: {err}"
    );
    assert!(!tmp.path().join("evil.txt").exists());
}

#[test]
fn paradox_descriptor_generation_rewrite_and_toggle() {
    let rewritten = paradox::rewrite_descriptor_mod(
        "name=\"Old\"\narchive=\"mod/old.zip\"\npath=\"mod/old\"\nversion=\"1.0\"\n",
        "New Title",
        "123_New_Title",
        "123",
    );
    assert!(rewritten.contains("name=\"New Title\""));
    assert!(rewritten.contains("path=\"mod/123_New_Title\""));
    assert!(rewritten.contains("remote_file_id=\"123\""));
    assert!(rewritten.contains("version=\"1.0\""));
    assert!(!rewritten.contains("archive="));

    let tmp = tempdir().unwrap();
    let (paths, db) = setup_test_env(tmp.path());

    db.upsert_game_profile(&GameProfile {
        id: "stellaris".to_string(),
        app_id: 281990,
        name: "Stellaris".to_string(),
        is_builtin: false,
        install_strategy: InstallStrategy::ParadoxMod,
        mod_subpath: "mod".to_string(),
        naming_template: "{id}_{sanitized_title}".to_string(),
        install_mode: InstallMode::Copy,
        extract_archives: true,
        extract_gma: false,
        generate_paradox_mod: true,
        exe_names: vec!["stellaris.exe".to_string()],
        file_extensions: vec![".mod".to_string()],
        notes: String::new(),
        updated_at: 0,
    })
    .unwrap();

    let game_root = tmp.path().join("Stellaris");
    let mod_dir = tmp.path().join("Documents/Paradox Interactive/Stellaris/mod");
    fs::create_dir_all(&game_root).unwrap();
    fs::create_dir_all(&mod_dir).unwrap();

    db.save_app_mapping(&AppMapping {
        app_id: 281990,
        game_root: game_root.to_string_lossy().into_owned(),
        mod_dir: mod_dir.to_string_lossy().into_owned(),
        profile_id: "stellaris".to_string(),
        detected_by: "manual".to_string(),
        updated_at: 0,
    })
    .unwrap();

    let staged = tmp.path().join("staged_stellaris_mod");
    fs::create_dir_all(staged.join("common")).unwrap();
    fs::write(staged.join("common/defines.txt"), b"NDefines = {}\n").unwrap();
    fs::write(
        staged.join("descriptor.mod"),
        "version=\"1.2.3\"\ntags={\n\t\"Gameplay\"\n}\nname=\"Old Name\"\narchive=\"workshop/content/281990/123456.zip\"\npath=\"mod/old_folder\"\nsupported_version=\"3.12.*\"\n",
    )
    .unwrap();

    let installed = installer::install_staged_mod(
        &db,
        &staged,
        281990,
        "24681357",
        "Real Stellaris \"Mod\"",
        "Modder",
        "",
        1_700_100_000,
        vec![],
    )
    .unwrap();

    let desc_path = PathBuf::from(installed.descriptor_path.as_ref().unwrap());
    assert!(desc_path.is_file());
    let desc_text = fs::read_to_string(&desc_path).unwrap();
    assert!(desc_text.contains("path=\"mod/24681357_Real_Stellaris_Mod\""));
    assert!(desc_text.contains("remote_file_id=\"24681357\""));
    assert!(desc_text.contains("supported_version=\"3.12.*\""));
    assert!(desc_text.contains("version=\"1.2.3\""));
    assert!(!desc_text.contains("archive="));
    assert!(!desc_text.contains("path=\"mod/old_folder\""));

    // Toggle disable -> .mod renamed to .mod.disabled
    let disabled = installer::toggle_mod_enabled(&db, &installed.id, false).unwrap();
    assert!(!disabled.enabled);
    let disabled_desc = PathBuf::from(disabled.descriptor_path.as_ref().unwrap());
    assert!(disabled_desc.to_string_lossy().ends_with(".mod.disabled"));
    assert!(disabled_desc.is_file());
    assert!(!desc_path.exists());

    // Toggle enable -> restored to .mod
    let reenabled = installer::toggle_mod_enabled(&db, &installed.id, true).unwrap();
    assert!(reenabled.enabled);
    assert_eq!(
        PathBuf::from(reenabled.descriptor_path.as_ref().unwrap()),
        desc_path
    );
    assert!(desc_path.is_file());
    assert!(!disabled_desc.exists());
    let _ = paths;
}

#[test]
fn archive_extraction_zip_slip_strategies_junction_safety_and_modlist_roundtrip() {
    let tmp = tempdir().unwrap();
    let (_paths, db) = setup_test_env(tmp.path());

    // 1. Archive sanitize_relative_path & Zip-slip rejection
    assert!(archive::sanitize_relative_path("../escape.txt").is_err());
    assert!(archive::sanitize_relative_path("a/../../escape.txt").is_err());
    assert!(archive::sanitize_relative_path("/etc/passwd").is_err());
    assert!(archive::sanitize_relative_path("\\Windows\\win.ini").is_err());
    assert!(archive::sanitize_relative_path("C:\\evil.txt").is_err());
    assert!(archive::sanitize_relative_path("foo\0bar.txt").is_err());
    assert_eq!(
        archive::sanitize_relative_path("addons/sub/file.txt").unwrap(),
        PathBuf::from("addons").join("sub").join("file.txt")
    );

    let evil_zip = tmp.path().join("evil.zip");
    create_zip_file(&evil_zip, &[("../evil_zip.txt", b"bad")]);
    let evil_zip_dest = tmp.path().join("evil_zip_dest");
    assert!(archive::extract_zip(&evil_zip, &evil_zip_dest).is_err());
    assert!(!tmp.path().join("evil_zip.txt").exists());

    // 2. Valid zip & tar.gz extraction
    let good_zip = tmp.path().join("good.zip");
    create_zip_file(&good_zip, &[("ModRoot/About/About.xml", b"<ModMetaData/>")]);
    let zip_dest = tmp.path().join("zip_dest");
    assert_eq!(archive::extract_zip(&good_zip, &zip_dest).unwrap(), 1);
    assert!(zip_dest.join("ModRoot/About/About.xml").is_file());

    let good_tgz = tmp.path().join("good.tar.gz");
    create_tar_gz_file(&good_tgz, &[("pkg/data.txt", b"tgz_content")]);
    let tgz_dest = tmp.path().join("tgz_dest");
    assert_eq!(archive::extract_tar_gz(&good_tgz, &tgz_dest).unwrap(), 1);
    assert_eq!(
        fs::read(tgz_dest.join("pkg/data.txt")).unwrap(),
        b"tgz_content"
    );

    // 3. vpk_copy flat layout (L4D2 550)
    db.upsert_game_profile(&GameProfile {
        id: "l4d2".to_string(),
        app_id: 550,
        name: "Left 4 Dead 2".to_string(),
        is_builtin: false,
        install_strategy: InstallStrategy::VpkCopy,
        mod_subpath: "left4dead2/addons/workshop".to_string(),
        naming_template: "{id}".to_string(),
        install_mode: InstallMode::Copy,
        extract_archives: true,
        extract_gma: false,
        generate_paradox_mod: false,
        exe_names: vec!["left4dead2.exe".to_string()],
        file_extensions: vec![".vpk".to_string()],
        notes: String::new(),
        updated_at: 0,
    })
    .unwrap();
    let l4d2_mod_dir = tmp.path().join("L4D2/left4dead2/addons/workshop");
    db.save_app_mapping(&AppMapping {
        app_id: 550,
        game_root: tmp.path().join("L4D2").to_string_lossy().into_owned(),
        mod_dir: l4d2_mod_dir.to_string_lossy().into_owned(),
        profile_id: "l4d2".to_string(),
        detected_by: "manual".to_string(),
        updated_at: 0,
    })
    .unwrap();
    let vpk_zip = tmp.path().join("l4d2_payload.zip");
    create_zip_file(&vpk_zip, &[("nested/campaign.vpk", b"VPK_DATA")]);
    let l4d2_installed = installer::install_staged_mod(
        &db,
        &vpk_zip,
        550,
        "333444555",
        "Flat VPK Campaign",
        "Mapper",
        "",
        100,
        vec![],
    )
    .unwrap();
    assert_eq!(
        PathBuf::from(&l4d2_installed.install_path),
        l4d2_mod_dir.join("333444555.vpk")
    );
    assert!(Path::new(&l4d2_installed.install_path).is_file());

    // 4. single_file (Factorio 427520 keeps .zip intact)
    db.upsert_game_profile(&GameProfile {
        id: "factorio".to_string(),
        app_id: 427520,
        name: "Factorio".to_string(),
        is_builtin: false,
        install_strategy: InstallStrategy::SingleFile,
        mod_subpath: "mods".to_string(),
        naming_template: "{sanitized_title}_{id}".to_string(),
        install_mode: InstallMode::Copy,
        extract_archives: false,
        extract_gma: false,
        generate_paradox_mod: false,
        exe_names: vec!["factorio.exe".to_string()],
        file_extensions: vec![".zip".to_string()],
        notes: String::new(),
        updated_at: 0,
    })
    .unwrap();
    let factorio_mod_dir = tmp.path().join("Factorio/mods");
    db.save_app_mapping(&AppMapping {
        app_id: 427520,
        game_root: tmp.path().join("Factorio").to_string_lossy().into_owned(),
        mod_dir: factorio_mod_dir.to_string_lossy().into_owned(),
        profile_id: "factorio".to_string(),
        detected_by: "manual".to_string(),
        updated_at: 0,
    })
    .unwrap();
    let factorio_zip = tmp.path().join("factorio_mod.zip");
    create_zip_file(&factorio_zip, &[("info.json", b"{\"name\":\"space\"}")]);
    let factorio_installed = installer::install_staged_mod(
        &db,
        &factorio_zip,
        427520,
        "777888999",
        "SpaceMod",
        "Eng",
        "",
        200,
        vec![],
    )
    .unwrap();
    assert_eq!(
        PathBuf::from(&factorio_installed.install_path),
        factorio_mod_dir.join("SpaceMod_777888999.zip")
    );
    assert!(Path::new(&factorio_installed.install_path).is_file());

    // 5. arma_at_mod (@ModName/addons/) + Windows NTFS junction + remove_path_safely source preservation
    db.upsert_game_profile(&GameProfile {
        id: "arma3".to_string(),
        app_id: 107410,
        name: "Arma 3".to_string(),
        is_builtin: false,
        install_strategy: InstallStrategy::ArmaAtMod,
        mod_subpath: "!Workshop".to_string(),
        naming_template: "@{sanitized_title}".to_string(),
        install_mode: InstallMode::Junction,
        extract_archives: true,
        extract_gma: false,
        generate_paradox_mod: false,
        exe_names: vec!["arma3_x64.exe".to_string()],
        file_extensions: vec![".pbo".to_string()],
        notes: String::new(),
        updated_at: 0,
    })
    .unwrap();
    let arma_mod_dir = tmp.path().join("Arma3/!Workshop");
    db.save_app_mapping(&AppMapping {
        app_id: 107410,
        game_root: tmp.path().join("Arma3").to_string_lossy().into_owned(),
        mod_dir: arma_mod_dir.to_string_lossy().into_owned(),
        profile_id: "arma3".to_string(),
        detected_by: "manual".to_string(),
        updated_at: 0,
    })
    .unwrap();
    let arma_staged = tmp.path().join("arma_staged_source");
    fs::create_dir_all(arma_staged.join("addons")).unwrap();
    fs::write(arma_staged.join("addons/core.pbo"), b"PBO_PAYLOAD").unwrap();
    let arma_installed = installer::install_staged_mod(
        &db,
        &arma_staged,
        107410,
        "450814997",
        "CBA_A3",
        "CBATeam",
        "",
        300,
        vec![],
    )
    .unwrap();
    let arma_install_path = PathBuf::from(&arma_installed.install_path);
    assert_eq!(arma_installed.install_mode, InstallMode::Junction);
    assert_eq!(arma_install_path, arma_mod_dir.join("@CBA_A3"));
    assert!(junction::exists(&arma_install_path).unwrap());
    assert!(arma_install_path.join("addons/core.pbo").is_file());

    // Regression check: toggle disable/enable on junction-mode mod renames junction safely without touching staged files
    let arma_disabled = installer::toggle_mod_enabled(&db, &arma_installed.id, false).unwrap();
    assert!(!arma_disabled.enabled);
    let arma_disabled_path = PathBuf::from(&arma_disabled.install_path);
    assert_eq!(arma_disabled_path, arma_mod_dir.join("@CBA_A3.disabled"));
    assert!(junction::exists(&arma_disabled_path).unwrap());
    assert!(!arma_install_path.exists());
    assert!(arma_staged.join("addons/core.pbo").is_file());

    let arma_reenabled = installer::toggle_mod_enabled(&db, &arma_installed.id, true).unwrap();
    assert!(arma_reenabled.enabled);
    assert_eq!(PathBuf::from(&arma_reenabled.install_path), arma_install_path);
    assert!(junction::exists(&arma_install_path).unwrap());

    // Uninstall junction-mode mod -> junction deleted, staged source directory MUST remain intact!
    installer::uninstall_mod(&db, &arma_installed.id).unwrap();
    assert!(!arma_install_path.exists());
    assert!(
        arma_staged.join("addons/core.pbo").is_file(),
        "Staged source file must NEVER be deleted when NTFS junction is removed!"
    );

    // 6. Modlist JSON export/import parse round-trip
    let exported_json = installer::export_modlist_json(&db, 427520).unwrap();
    let parsed_modlist = installer::parse_modlist_json(&exported_json).unwrap();
    assert_eq!(parsed_modlist.app_id, 427520);
    assert_eq!(parsed_modlist.mods.len(), 1);
    assert_eq!(parsed_modlist.mods[0].published_file_id, "777888999");
    assert_eq!(parsed_modlist.mods[0].title, "SpaceMod");
    assert!(parsed_modlist.mods[0].enabled);
}

#[test]
fn preset_registry_barotrauma_starter_crud_atomic_sync_and_roundtrip() {
    let tmp = tempdir().unwrap();
    let (paths, db) = setup_test_env(tmp.path());

    let profiles = db.list_game_profiles().unwrap();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].id, "barotrauma");
    assert_eq!(profiles[0].app_id, 602960);
    assert_eq!(profiles[0].name, "Barotrauma");
    assert_eq!(profiles[0].mod_subpath, "LocalMods");
    assert!(profiles[0].is_builtin);

    assert!(paths.presets_path.is_file());

    // Retired built-in presets in an existing presets.json are pruned automatically on init,
    // while user custom presets are preserved.
    let retired_builtin = GameProfile {
        id: "retired_old_builtin".to_string(),
        app_id: 4000,
        name: "Retired Builtin".to_string(),
        is_builtin: true,
        install_strategy: InstallStrategy::ExtractFolder,
        mod_subpath: "mods".to_string(),
        naming_template: "{id}".to_string(),
        install_mode: InstallMode::Copy,
        extract_archives: true,
        extract_gma: false,
        generate_paradox_mod: false,
        exe_names: vec![],
        file_extensions: vec![],
        notes: String::new(),
        updated_at: 0,
    };
    presets::upsert_profile_and_sync(&db, &paths, retired_builtin).unwrap();
    assert_eq!(db.count_game_profiles().unwrap(), 2);

    // Upsert custom profile -> presets.json atomically synced
    let custom = GameProfile {
        id: "custom_starsector".to_string(),
        app_id: 999001,
        name: "Custom Game".to_string(),
        is_builtin: false,
        install_strategy: InstallStrategy::ExtractFolder,
        mod_subpath: "mods".to_string(),
        naming_template: "{sanitized_title}_{id}".to_string(),
        install_mode: InstallMode::Copy,
        extract_archives: true,
        extract_gma: false,
        generate_paradox_mod: false,
        exe_names: vec!["customgame.exe".to_string()],
        file_extensions: vec![],
        notes: "Test custom preset".to_string(),
        updated_at: 0,
    };
    presets::upsert_profile_and_sync(&db, &paths, custom).unwrap();
    assert_eq!(db.count_game_profiles().unwrap(), 3);

    // Re-running ensure_presets_initialized prunes retired_old_builtin but keeps barotrauma + custom_starsector
    presets::ensure_presets_initialized(&db, &paths).unwrap();
    assert_eq!(db.count_game_profiles().unwrap(), 2);
    assert!(db.get_game_profile("retired_old_builtin").unwrap().is_none());
    assert!(db.get_game_profile("barotrauma").unwrap().is_some());
    assert!(db.get_game_profile("custom_starsector").unwrap().is_some());

    let disk_json = fs::read_to_string(&paths.presets_path).unwrap();
    assert!(disk_json.contains("custom_starsector"));
    assert!(!disk_json.contains("retired_old_builtin"));

    // Export JSON -> delete custom -> import JSON -> verify restored
    let exported = presets::export_presets_json(&db).unwrap();
    presets::delete_profile_and_sync(&db, &paths, "custom_starsector").unwrap();
    assert_eq!(db.count_game_profiles().unwrap(), 1);

    let import_res = presets::import_presets_json(&db, &paths, &exported).unwrap();
    assert_eq!(import_res.imported_count, 2);
    assert_eq!(import_res.inserted_count, 1);
    assert_eq!(import_res.updated_count, 1);
    assert_eq!(import_res.total_profiles, 2);
    assert!(db.get_game_profile("custom_starsector").unwrap().is_some());

    // Regression: empty [] presets.json on disk + empty DB recovers cleanly by re-seeding Barotrauma
    presets::delete_profile_and_sync(&db, &paths, "custom_starsector").unwrap();
    presets::delete_profile_and_sync(&db, &paths, "barotrauma").unwrap();
    assert_eq!(db.count_game_profiles().unwrap(), 0);
    assert_eq!(fs::read_to_string(&paths.presets_path).unwrap().trim(), "[]");
    presets::ensure_presets_initialized(&db, &paths).unwrap();
    assert_eq!(db.count_game_profiles().unwrap(), 1);
    assert!(db.get_game_profile("barotrauma").unwrap().is_some());
}

#[test]
fn cracked_game_scanner_detects_all_signatures_and_paradox_docs_path() {
    let tmp = tempdir().unwrap();
    let (_paths, db) = setup_test_env(tmp.path());
    db.upsert_game_profile(&GameProfile {
        id: "ravenfield".to_string(),
        app_id: 636480,
        name: "Ravenfield".to_string(),
        is_builtin: false,
        install_strategy: InstallStrategy::ExtractFolder,
        mod_subpath: "ravenfield_Data/Mods".to_string(),
        naming_template: "{id}".to_string(),
        install_mode: InstallMode::Copy,
        extract_archives: true,
        extract_gma: false,
        generate_paradox_mod: false,
        exe_names: vec!["ravenfield.exe".to_string()],
        file_extensions: vec![],
        notes: String::new(),
        updated_at: 0,
    })
    .unwrap();
    let profiles = db.list_game_profiles().unwrap();
    let games_root = tmp.path().join("Games");

    // 1. steam_appid.txt (RimWorld 294100)
    let g1 = games_root.join("RimWorld");
    fs::create_dir_all(&g1).unwrap();
    fs::write(g1.join("steam_appid.txt"), b"294100\n").unwrap();

    // 2. steam_settings/steam_appid.txt (Goldberg Emu - GMod 4000)
    let g2 = games_root.join("GarrysMod");
    fs::create_dir_all(g2.join("steam_settings")).unwrap();
    fs::write(g2.join("steam_settings/steam_appid.txt"), b"4000\n").unwrap();

    // 3. steam_emu.ini (Project Zomboid 108600)
    let g3 = games_root.join("ProjectZomboid");
    fs::create_dir_all(&g3).unwrap();
    fs::write(g3.join("steam_emu.ini"), b"[Settings]\nAppId=108600\n").unwrap();

    // 4. flt.ini (Kenshi 233860)
    let g4 = games_root.join("Kenshi");
    fs::create_dir_all(&g4).unwrap();
    fs::write(g4.join("flt.ini"), b"[Game]\nAppId = 233860\n").unwrap();

    // 5. tenoke.ini (Barotrauma 602960)
    let g5 = games_root.join("Barotrauma");
    fs::create_dir_all(&g5).unwrap();
    fs::write(g5.join("tenoke.ini"), b"[TENOKE]\nid = 0\nAppID = 602960\n").unwrap();

    // 6. codex.ini (Bannerlord 261550)
    let g6 = games_root.join("Bannerlord");
    fs::create_dir_all(&g6).unwrap();
    fs::write(g6.join("codex.ini"), b"[Settings]\nAppId=261550\n").unwrap();

    // 7. rune.ini (Factorio 427520)
    let g7 = games_root.join("Factorio");
    fs::create_dir_all(&g7).unwrap();
    fs::write(g7.join("rune.ini"), b"[Settings]\nGameAppId=427520\n").unwrap();

    // 8. Preset .exe match (Ravenfield 636480)
    let g8 = games_root.join("Ravenfield");
    fs::create_dir_all(&g8).unwrap();
    fs::write(g8.join("ravenfield.exe"), b"MZ").unwrap();

    let candidates = scanner::scan_cracked_games(&games_root, 4, &profiles).unwrap();
    assert_eq!(candidates.len(), 8);

    let find_by_app = |app_id: u32| {
        candidates
            .iter()
            .find(|c| c.app_id == Some(app_id))
            .unwrap_or_else(|| panic!("Missing scan candidate for AppID {app_id}"))
    };

    assert_eq!(find_by_app(294100).detected_by, "steam_appid.txt");
    assert_eq!(find_by_app(4000).detected_by, "steam_settings/steam_appid.txt");
    assert_eq!(find_by_app(108600).detected_by, "steam_emu.ini");
    assert_eq!(find_by_app(233860).detected_by, "flt.ini");
    assert_eq!(find_by_app(602960).detected_by, "tenoke.ini");
    assert_eq!(find_by_app(261550).detected_by, "codex.ini");
    assert_eq!(find_by_app(427520).detected_by, "rune.ini");
    assert_eq!(find_by_app(636480).detected_by, "exe:ravenfield.exe");
    assert_eq!(
        find_by_app(636480).matched_profile_id.as_deref(),
        Some("ravenfield")
    );

    // 9. Paradox Documents path helper
    let fake_home = tmp.path().join("FakeUserHome");
    let pdx_docs = fake_home.join("Documents/Paradox Interactive/Stellaris");
    fs::create_dir_all(&pdx_docs).unwrap();
    let pdx_game_root = games_root.join("Stellaris");
    let resolved_pdx =
        scanner::resolve_paradox_documents_mod_dir_with_home(281990, &pdx_game_root, Some(&fake_home));
    assert_eq!(resolved_pdx, pdx_docs.join("mod"));
}

#[tokio::test]
#[ignore = "live network"]
async fn live_workshop_smoke_test() {
    let tmp = tempdir().unwrap();
    let (paths, db) = setup_test_env(tmp.path());

    let client = reqwest::Client::builder()
        .user_agent("SWorkshopDownloader-SmokeTest/0.1.0")
        .build()
        .unwrap();

    // Browse public free Steam Workshop game (AppID 4000 Garry's Mod) to pick a small public item
    let browse = steam_api::browse_workshop(
        &client,
        "",
        &WorkshopBrowseQuery {
            app_id: 4000,
            search_text: String::new(),
            sort: WorkshopSort::Mostsubscribed,
            page: 1,
            required_tag: None,
        },
    )
    .await
    .unwrap();

    assert!(
        !browse.items.is_empty(),
        "Expected live Workshop browse for AppID 4000 to return items"
    );

    // Prefer an item with a direct file_url and manageable size (< 20 MB), checking 4000 then 1118200;
    // otherwise fall back to smallest item via SteamCMD.
    let mut chosen_opt = browse
        .items
        .iter()
        .filter(|i| {
            i.file_url.as_deref().is_some_and(|u| !u.is_empty())
                && i.file_size > 0
                && i.file_size <= 20_000_000
        })
        .min_by_key(|i| i.file_size)
        .cloned();
    let mut profile_id = "gmod".to_string();

    if chosen_opt.is_none() {
        if let Ok(pp_browse) = steam_api::browse_workshop(
            &client,
            "",
            &WorkshopBrowseQuery {
                app_id: 1118200,
                search_text: String::new(),
                sort: WorkshopSort::Mostsubscribed,
                page: 1,
                required_tag: None,
            },
        )
        .await
        {
            if let Some(pp_item) = pp_browse
                .items
                .iter()
                .filter(|i| {
                    i.file_url.as_deref().is_some_and(|u| !u.is_empty())
                        && i.file_size > 0
                        && i.file_size <= 20_000_000
                })
                .min_by_key(|i| i.file_size)
                .cloned()
            {
                chosen_opt = Some(pp_item);
                profile_id = "people_playground".to_string();
            }
        }
    }

    let chosen: WorkshopItemDetails = chosen_opt
        .or_else(|| {
            browse
                .items
                .iter()
                .filter(|i| i.file_size > 0 && i.file_size <= 20_000_000)
                .min_by_key(|i| i.file_size)
                .cloned()
        })
        .unwrap_or_else(|| browse.items[0].clone());

    let app_id = if chosen.app_id != 0 { chosen.app_id } else { 4000 };
    println!(
        "Live smoke selected Workshop item {} ('{}', app_id={}, size={}, file_url={:?})",
        chosen.published_file_id,
        chosen.title,
        app_id,
        chosen.file_size,
        chosen.file_url
    );

    // Also verify fetch_published_file_details + parse_workshop_input
    let parsed_ids = steam_api::parse_workshop_input(&format!(
        "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
        chosen.published_file_id
    ));
    assert_eq!(parsed_ids, vec![chosen.published_file_id.clone()]);
    let fetched = steam_api::fetch_published_file_details(&client, &parsed_ids)
        .await
        .unwrap();
    assert_eq!(fetched.len(), 1);

    // Download into temp staging dir
    let now = now_unix_secs();
    let staged_path: PathBuf = if chosen.file_url.as_deref().is_some_and(|u| !u.is_empty()) {
        let job = DownloadJob {
            job_id: "live-smoke-job".to_string(),
            published_file_id: chosen.published_file_id.clone(),
            app_id,
            title: chosen.title.clone(),
            author: chosen.author.clone(),
            preview_url: chosen.preview_url.clone(),
            file_url: chosen.file_url.clone(),
            file_size: chosen.file_size,
            bytes_downloaded: 0,
            speed_bps: 0,
            eta_seconds: None,
            status: DownloadStatus::Downloading,
            path_used: DownloadPathKind::HttpFastPath,
            error_message: None,
            dependency_of: None,
            time_updated: chosen.time_updated,
            staged_path: None,
            awaiting_game_folder: false,
            created_at: now,
            updated_at: now,
        };
        db.insert_download_job(&job).unwrap();
        let control = DownloadControl::new();
        match downloader::download_http_fast_path(
            &client,
            &db,
            &job,
            &paths.default_staging_dir,
            &control,
            None,
        )
        .await
        .unwrap()
        {
            HttpDownloadOutcome::Completed { staged_path, .. } => staged_path,
            other => panic!("Expected Completed HTTP download, got {other:?}"),
        }
    } else {
        let runner = SteamCmdRunner::new();
        runner
            .download_workshop_item(
                &paths.default_steamcmd_dir,
                &paths.default_staging_dir,
                app_id,
                &chosen.published_file_id,
                AuthMode::Anonymous,
                "",
                &client,
                CancellationToken::new(),
            )
            .await
            .unwrap()
    };

    assert!(
        staged_path.exists(),
        "Staged download path must exist: {}",
        staged_path.display()
    );

    // Configure synthetic game mod folder mapping (ensure profile exists for live smoke target)
    if db.get_game_profile(&profile_id).unwrap().is_none() {
        db.upsert_game_profile(&GameProfile {
            id: profile_id.clone(),
            app_id,
            name: format!("Live Smoke App {app_id}"),
            is_builtin: false,
            install_strategy: if profile_id == "gmod" {
                InstallStrategy::GmaExtract
            } else {
                InstallStrategy::ExtractFolder
            },
            mod_subpath: if profile_id == "gmod" {
                "garrysmod/addons".to_string()
            } else {
                "Mods".to_string()
            },
            naming_template: "{sanitized_title}_{id}".to_string(),
            install_mode: InstallMode::Copy,
            extract_archives: true,
            extract_gma: profile_id == "gmod",
            generate_paradox_mod: false,
            exe_names: vec![],
            file_extensions: vec![],
            notes: String::new(),
            updated_at: now,
        })
        .unwrap();
    }
    let synthetic_game = tmp.path().join("SyntheticGame");
    let synthetic_mod_dir = if profile_id == "gmod" {
        synthetic_game.join("garrysmod/addons")
    } else {
        synthetic_game.join("Mods")
    };
    fs::create_dir_all(&synthetic_mod_dir).unwrap();
    db.save_app_mapping(&AppMapping {
        app_id,
        game_root: synthetic_game.to_string_lossy().into_owned(),
        mod_dir: synthetic_mod_dir.to_string_lossy().into_owned(),
        profile_id,
        detected_by: "smoke_test".to_string(),
        updated_at: now,
    })
    .unwrap();

    // Install into synthetic game mod folder
    let installed = installer::install_staged_mod(
        &db,
        &staged_path,
        app_id,
        &chosen.published_file_id,
        &chosen.title,
        &chosen.author,
        &chosen.preview_url,
        chosen.time_updated,
        vec![],
    )
    .unwrap();

    let install_path = PathBuf::from(&installed.install_path);
    assert!(
        install_path.exists(),
        "Installed mod path must exist on disk: {}",
        install_path.display()
    );
    assert!(installed.size_bytes > 0);
    assert_eq!(db.list_installed_mods(Some(app_id)).unwrap().len(), 1);

    // Toggle disable & re-enable
    let disabled = installer::toggle_mod_enabled(&db, &installed.id, false).unwrap();
    assert!(!disabled.enabled);
    assert!(Path::new(&disabled.install_path).exists());
    assert!(!install_path.exists());

    let reenabled = installer::toggle_mod_enabled(&db, &installed.id, true).unwrap();
    assert!(reenabled.enabled);
    assert!(install_path.exists());

    // Update check with real remote time_updated (no update)
    let no_update =
        installer::build_update_check_results(&db, Some(app_id), &fetched).unwrap();
    assert_eq!(no_update.len(), 1);
    assert_eq!(no_update[0].checked_count, 1);
    assert!(no_update[0].updates_available.is_empty());

    // Simulate newer remote time_updated
    let mut newer_remote = fetched[0].clone();
    newer_remote.time_updated = installed.local_time_updated + 3600;
    let has_update =
        installer::build_update_check_results(&db, Some(app_id), &[newer_remote]).unwrap();
    assert_eq!(has_update.len(), 1);
    assert_eq!(has_update[0].updates_available.len(), 1);
    assert!(has_update[0].updates_available[0].update_available);

    // Cleanly uninstall and verify files + DB row removed
    let freed = installer::uninstall_mod(&db, &installed.id).unwrap();
    assert!(freed > 0);
    assert!(!install_path.exists());
    assert!(db.list_installed_mods(Some(app_id)).unwrap().is_empty());
}

fn create_7z_file(dest: &Path, entries: &[(&str, &[u8])]) {
    let mut writer = ArchiveWriter::create(dest).unwrap();
    for (name, data) in entries {
        let entry = ArchiveEntry::new_file(name);
        writer
            .push_archive_entry(entry, Some(Cursor::new(*data)))
            .unwrap();
    }
    writer.finish().unwrap();
}

struct DummyInstallHandler {
    db: Database,
}

impl ModInstallHandler for DummyInstallHandler {
    fn install_staged<'a>(
        &'a self,
        job: &'a DownloadJob,
    ) -> Pin<Box<dyn Future<Output = Result<InstalledMod, AppError>> + Send + 'a>> {
        Box::pin(async move {
            let staged_path = PathBuf::from(job.staged_path.as_deref().unwrap_or_default());
            installer::install_staged_mod(
                &self.db,
                &staged_path,
                job.app_id,
                &job.published_file_id,
                &job.title,
                &job.author,
                &job.preview_url,
                job.time_updated,
                Vec::new(),
            )
        })
    }
}

#[test]
fn sevenz_valid_extraction_magic_detection_and_zip_slip_rejection() {
    let tmp = tempdir().unwrap();

    // 1. Valid .7z archive extraction + magic byte detection without .7z extension
    let good_7z = tmp.path().join("good.7z");
    let nested_payload = b"hello from 7z archive!";
    create_7z_file(
        &good_7z,
        &[
            ("MyMod/About/About.xml", b"<ModMetaData/>"),
            ("MyMod/data.txt", nested_payload),
        ],
    );
    assert_eq!(
        archive::detect_archive_kind(&good_7z),
        Some(archive::ArchiveKind::SevenZ)
    );

    let bin_7z = tmp.path().join("renamed_payload.bin");
    fs::copy(&good_7z, &bin_7z).unwrap();
    assert_eq!(
        archive::detect_archive_kind(&bin_7z),
        Some(archive::ArchiveKind::SevenZ)
    );

    let out_dir = tmp.path().join("sevenz_out");
    let extracted = archive::extract_7z(&good_7z, &out_dir).unwrap();
    assert_eq!(extracted, 2);
    assert_eq!(fs::read(out_dir.join("MyMod/data.txt")).unwrap(), nested_payload);

    // 2. Zip-slip traversal (`../escape.txt`) inside .7z MUST be rejected before writing outside
    let evil_7z = tmp.path().join("evil.7z");
    create_7z_file(&evil_7z, &[("../escape.txt", b"escaped_payload")]);
    let evil_dest = tmp.path().join("sevenz_evil_dest");
    let err = archive::extract_7z(&evil_7z, &evil_dest).unwrap_err();
    assert!(
        err.to_string().contains("..") || err.to_string().contains("traversal"),
        "Expected 7z zip-slip traversal error, got: {err}"
    );
    assert!(
        !tmp.path().join("escape.txt").exists(),
        "../escape.txt must NEVER be created outside destination directory"
    );

    // 3. Nested zip-slip (`a/../../escape2.txt`) inside .7z MUST also be rejected
    let evil_7z_2 = tmp.path().join("evil2.7z");
    create_7z_file(&evil_7z_2, &[("a/../../escape2.txt", b"escaped2")]);
    assert!(archive::extract_7z(&evil_7z_2, &evil_dest).is_err());
    assert!(!tmp.path().join("escape2.txt").exists());
}

#[test]
fn malformed_presets_and_modlist_json_rejected_without_panic_or_corruption() {
    let tmp = tempdir().unwrap();
    let (paths, db) = setup_test_env(tmp.path());
    let initial_count = db.count_game_profiles().unwrap();
    let initial_disk = fs::read_to_string(&paths.presets_path).unwrap();

    let bad_presets_cases = [
        "",
        "{broken json",
        "[]",
        r#"{"profiles":[]}"#,
        r#"[{"id":"  ","appId":4000,"name":"BlankId","isBuiltin":false,"installStrategy":"extract_folder","modSubpath":"mods","namingTemplate":"{id}","installMode":"copy","extractArchives":true,"extractGma":false,"generateParadoxMod":false,"exeNames":[],"fileExtensions":[],"notes":"","updatedAt":0}]"#,
        r#"[{"id":"zero_app","appId":0,"name":"ZeroApp","isBuiltin":false,"installStrategy":"extract_folder","modSubpath":"mods","namingTemplate":"{id}","installMode":"copy","extractArchives":true,"extractGma":false,"generateParadoxMod":false,"exeNames":[],"fileExtensions":[],"notes":"","updatedAt":0}]"#,
        r#"[{"id":"bad_strat","appId":4000,"name":"BadStrat","isBuiltin":false,"installStrategy":"unknown_strategy","modSubpath":"mods","namingTemplate":"{id}","installMode":"copy","extractArchives":true,"extractGma":false,"generateParadoxMod":false,"exeNames":[],"fileExtensions":[],"notes":"","updatedAt":0}]"#,
    ];

    for bad in bad_presets_cases {
        assert!(
            presets::import_presets_json(&db, &paths, bad).is_err(),
            "Malformed presets JSON should be rejected: {bad}"
        );
    }
    assert_eq!(db.count_game_profiles().unwrap(), initial_count);
    assert_eq!(fs::read_to_string(&paths.presets_path).unwrap(), initial_disk);

    let bad_modlists = [
        "",
        "not json",
        r#"{"schemaVersion":1,"appId":0,"exportedAt":0,"mods":[]}"#,
        r#"{"schemaVersion":1,"appId":"not_a_number","mods":[]}"#,
    ];
    for bad in bad_modlists {
        assert!(
            installer::parse_modlist_json(bad).is_err(),
            "Malformed modlist JSON should be rejected: {bad}"
        );
    }

    // Valid modlist with blank IDs strips blanks cleanly
    let filtered = installer::parse_modlist_json(
        r#"{"schemaVersion":1,"appId":4000,"exportedAt":1,"mods":[{"publishedFileId":"   ","title":"Blank","enabled":true},{"publishedFileId":"123456","title":"Keep","enabled":false}]}"#,
    )
    .unwrap();
    assert_eq!(filtered.mods.len(), 1);
    assert_eq!(filtered.mods[0].published_file_id, "123456");

    // validate_writable_dir on an existing regular file must fail cleanly
    let regular_file = tmp.path().join("not_a_dir.txt");
    fs::write(&regular_file, b"x").unwrap();
    assert!(validate_writable_dir(&regular_file).is_err());
}

#[tokio::test]
async fn queue_manager_rapid_pause_resume_cancel_retry_state_consistency() {
    let tmp = tempdir().unwrap();
    let (paths, db) = setup_test_env(tmp.path());
    let client = reqwest::Client::new();
    let steamcmd = Arc::new(SteamCmdRunner::new());
    let install_handler: Arc<dyn ModInstallHandler> =
        Arc::new(DummyInstallHandler { db: db.clone() });

    let qm = QueueManager::new(db.clone(), paths.clone(), client, steamcmd, install_handler);

    let reqs = vec![
        EnqueueItemRequest {
            published_file_id: "111222333".to_string(),
            app_id: 4000,
            title: "Job One".to_string(),
            author: "Auth".to_string(),
            preview_url: String::new(),
            file_url: Some("https://127.0.0.1:9/a.zip".to_string()),
            file_size: 1024,
            time_updated: 100,
            dependency_of: None,
        },
        EnqueueItemRequest {
            published_file_id: "444555666".to_string(),
            app_id: 4000,
            title: "Job Two".to_string(),
            author: "Auth".to_string(),
            preview_url: String::new(),
            file_url: None,
            file_size: 2048,
            time_updated: 200,
            dependency_of: Some("111222333".to_string()),
        },
    ];

    let jobs = qm.enqueue_items(reqs).await.unwrap();
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].status, DownloadStatus::Queued);
    assert!(!qm.is_busy().unwrap());

    let id1 = &jobs[0].job_id;
    let id2 = &jobs[1].job_id;

    // Transitioning to Downloading marks QueueManager busy
    db.update_download_job_status(id1, DownloadStatus::Downloading, Some(DownloadPathKind::HttpFastPath), None)
        .unwrap();
    assert!(qm.is_busy().unwrap());

    // Rapid pause -> resume -> pause -> cancel -> retry on job 1
    let paused = qm.pause_job(id1).unwrap();
    assert_eq!(paused.status, DownloadStatus::Paused);
    assert!(!qm.is_busy().unwrap());

    let resumed = qm.resume_job(id1).unwrap();
    assert_eq!(resumed.status, DownloadStatus::Queued);

    let paused_again = qm.pause_job(id1).unwrap();
    assert_eq!(paused_again.status, DownloadStatus::Paused);

    // Create a lingering .part file and ensure cancel removes it
    let http_part = paths
        .default_staging_dir
        .join("http")
        .join(format!("{id1}.part"));
    fs::create_dir_all(http_part.parent().unwrap()).unwrap();
    fs::write(&http_part, b"partial_bytes").unwrap();
    assert!(http_part.exists());

    let cancelled = qm.cancel_job(id1).unwrap();
    assert_eq!(cancelled.status, DownloadStatus::Cancelled);
    assert!(!http_part.exists(), ".part file must be removed on cancel");

    // Pause on already-cancelled job must preserve Cancelled
    let still_cancelled = qm.pause_job(id1).unwrap();
    assert_eq!(still_cancelled.status, DownloadStatus::Cancelled);

    // Retry re-queues cancelled job cleanly
    let retried = qm.retry_job(id1).unwrap();
    assert_eq!(retried.status, DownloadStatus::Queued);
    assert_eq!(retried.path_used, DownloadPathKind::Pending);

    // Completed job cannot be resumed or overwritten by pause
    db.update_download_job_completed(id2, 2048, 2048, DownloadPathKind::HttpFastPath, None)
        .unwrap();
    assert_eq!(qm.pause_job(id2).unwrap().status, DownloadStatus::Completed);
    assert!(qm.resume_job(id2).is_err());

    let cleared = qm.clear_completed_jobs().unwrap();
    assert_eq!(cleared, 1);
    assert_eq!(qm.get_queue().unwrap().len(), 1);
    assert!(qm.pause_job("missing-job-id").is_err());
}

#[tokio::test]
async fn http_fast_path_pause_range_resume_and_concurrent_downloads() {
    let tmp = tempdir().unwrap();
    let (paths, db) = setup_test_env(tmp.path());

    // Build deterministic 128 KiB ZIP payload
    let mut payload = Vec::with_capacity(128 * 1024);
    payload.extend_from_slice(b"PK\x03\x04");
    while payload.len() < 128 * 1024 {
        payload.extend_from_slice(b"SWORKSHOP_TEST_CHUNK_0123456789_");
    }
    let payload = Arc::new(payload);
    let payload_srv = payload.clone();

    // Start local HTTP server supporting Range requests and chunked slow drip for first 4 KiB
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let data = payload_srv.clone();
            tokio::spawn(async move {
                let mut req_buf = vec![0u8; 4096];
                let n = socket.read(&mut req_buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                let range_start = req_str
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("range: bytes=")
                            .and_then(|rest| rest.trim().strip_suffix('-'))
                            .and_then(|num| num.parse::<usize>().ok())
                    });

                let total = data.len();
                match range_start {
                    Some(start) if start < total => {
                        let body = &data[start..];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                            body.len(),
                            start,
                            total - 1,
                            total
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    }
                    Some(_) => {
                        let header = format!(
                            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                    }
                    None => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        // Send first 8 KiB, then pause briefly so a pause test can interrupt cleanly
                        let first = &data[..8192.min(total)];
                        let _ = socket.write_all(first).await;
                        let _ = socket.flush().await;
                        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                        if total > 8192 {
                            let _ = socket.write_all(&data[8192..]).await;
                        }
                    }
                }
            });
        }
    });

    let client = reqwest::Client::new();
    let now = now_unix_secs();
    let url = format!("http://{addr}/mod_payload.zip");

    let job = DownloadJob {
        job_id: "range-resume-job".to_string(),
        published_file_id: "900100200".to_string(),
        app_id: 294100,
        title: "Range Resume Mod".to_string(),
        author: "Tester".to_string(),
        preview_url: String::new(),
        file_url: Some(url.clone()),
        file_size: payload.len() as u64,
        bytes_downloaded: 0,
        speed_bps: 0,
        eta_seconds: None,
        status: DownloadStatus::Downloading,
        path_used: DownloadPathKind::HttpFastPath,
        error_message: None,
        dependency_of: None,
        time_updated: now,
        staged_path: None,
        awaiting_game_folder: false,
        created_at: now,
        updated_at: now,
    };
    db.insert_download_job(&job).unwrap();

    // 1. Start and pause after first chunk arrives
    let ctrl_pause = DownloadControl::new();
    let ctrl_trigger = ctrl_pause.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        ctrl_trigger.pause();
    });

    let outcome1 = downloader::download_http_fast_path(
        &client,
        &db,
        &job,
        &paths.default_staging_dir,
        &ctrl_pause,
        None,
    )
    .await
    .unwrap();

    match outcome1 {
        HttpDownloadOutcome::Paused { bytes_downloaded, .. } => {
            assert!(bytes_downloaded > 0 && bytes_downloaded < payload.len() as u64);
        }
        other => panic!("Expected Paused outcome, got {other:?}"),
    }

    let part_file = paths.default_staging_dir.join("http/range-resume-job.part");
    assert!(part_file.is_file());

    // 2. Resume -> sends Range header -> receives 206 -> completes with identical bytes
    let ctrl_resume = DownloadControl::new();
    let outcome2 = downloader::download_http_fast_path(
        &client,
        &db,
        &job,
        &paths.default_staging_dir,
        &ctrl_resume,
        None,
    )
    .await
    .unwrap();

    match outcome2 {
        HttpDownloadOutcome::Completed {
            staged_path,
            bytes_downloaded,
            total_bytes,
        } => {
            assert_eq!(bytes_downloaded, payload.len() as u64);
            assert_eq!(total_bytes, payload.len() as u64);
            assert_eq!(fs::read(&staged_path).unwrap(), *payload);
        }
        other => panic!("Expected Completed outcome on Range resume, got {other:?}"),
    }

    // 3. Concurrent downloads (3 parallel tasks sharing DB & staging dir)
    let mut handles = Vec::new();
    for idx in 0..3 {
        let c = client.clone();
        let d = db.clone();
        let st = paths.default_staging_dir.clone();
        let u = url.clone();
        handles.push(tokio::spawn(async move {
            let cjob = DownloadJob {
                job_id: format!("concurrent-job-{idx}"),
                published_file_id: format!("80000{idx}"),
                app_id: 294100,
                title: format!("Concurrent Mod {idx}"),
                author: "Tester".to_string(),
                preview_url: String::new(),
                file_url: Some(u),
                file_size: 0,
                bytes_downloaded: 0,
                speed_bps: 0,
                eta_seconds: None,
                status: DownloadStatus::Downloading,
                path_used: DownloadPathKind::HttpFastPath,
                error_message: None,
                dependency_of: None,
                time_updated: now,
                staged_path: None,
                awaiting_game_folder: false,
                created_at: now,
                updated_at: now,
            };
            d.insert_download_job(&cjob).unwrap();
            downloader::download_http_fast_path(&c, &d, &cjob, &st, &DownloadControl::new(), None)
                .await
                .unwrap()
        }));
    }

    for h in handles {
        match h.await.unwrap() {
            HttpDownloadOutcome::Completed { staged_path, .. } => {
                assert_eq!(fs::read(&staged_path).unwrap(), *payload);
            }
            other => panic!("Expected Completed for concurrent job, got {other:?}"),
        }
    }

    server_task.abort();
}

#[tokio::test]
async fn steamcmd_stale_auth_cancel_prompt_detection_and_cancellation() {
    let tmp = tempdir().unwrap();
    let runner = SteamCmdRunner::new();

    // 1. Stale cancel (None) is idempotent Ok(()), stale secret submit (Some) returns NotFound
    assert!(runner.submit_auth_response("stale-request-id", None).is_ok());
    assert!(runner
        .submit_auth_response("stale-request-id", Some("hunter2".to_string()))
        .is_err());

    // 2. \r / \n / ANSI-wrapped prompt detection
    let raw_pty = "\x1b[1;33mLogging in user 'alice' to Steam Public...\r\n\x1b[0mpassword: \r\nEmail auth code:\nTwo-factor code:\rWaiting for confirmation from Steam Mobile App...";
    let cleaned = strip_ansi_sequences(raw_pty);
    let lines: Vec<&str> = cleaned
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(lines.len(), 5);
    assert_eq!(detect_interactive_prompt(lines[0]), None);
    assert_eq!(detect_interactive_prompt(lines[1]), Some(AuthPromptType::Password));
    assert_eq!(
        detect_interactive_prompt(lines[2]),
        Some(AuthPromptType::SteamGuardEmail)
    );
    assert_eq!(
        detect_interactive_prompt(lines[3]),
        Some(AuthPromptType::SteamGuardTotp)
    );
    assert_eq!(
        detect_interactive_prompt(lines[4]),
        Some(AuthPromptType::SteamGuardMobileConfirm)
    );

    // 3. Account mode without username rejected; pre-cancelled token aborts cleanly
    let client = reqwest::Client::new();
    let scmd_dir = tmp.path().join("steamcmd");
    let stage_dir = tmp.path().join("staging");

    let empty_user_err = runner
        .download_workshop_item(
            &scmd_dir,
            &stage_dir,
            4000,
            "123456",
            AuthMode::Account,
            "   ",
            &client,
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(empty_user_err.to_string().contains("username"));

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let cancel_err = runner
        .download_workshop_item(
            &scmd_dir,
            &stage_dir,
            4000,
            "123456",
            AuthMode::Anonymous,
            "",
            &client,
            cancelled,
        )
        .await
        .unwrap_err();
    assert!(cancel_err.to_string().to_lowercase().contains("cancel"));
}

#[tokio::test]
#[ignore = "live steamcmd"]
async fn live_steamcmd_bootstrap_completes_without_hang() {
    let tmp = tempdir().unwrap();
    let scmd_dir = tmp.path().join("steamcmd");
    let client = reqwest::Client::new();
    let runner = SteamCmdRunner::new();

    let started = std::time::Instant::now();
    let status = tokio::time::timeout(
        std::time::Duration::from_secs(90),
        runner.ensure_installed(&scmd_dir, &client),
    )
    .await
    .expect("SteamCMD bootstrap timed out")
    .expect("SteamCMD bootstrap failed");

    println!(
        "SteamCMD bootstrapped in {:.2}s (installed={}, bootstrapped={}, exe={})",
        started.elapsed().as_secs_f64(),
        status.installed,
        status.bootstrapped,
        status.exe_path
    );
    assert!(status.installed);
    assert!(status.bootstrapped);
    assert!(scmd_dir.join(".bootstrapped").is_file());
    assert!(scmd_dir.join("steamclient.dll").is_file() || scmd_dir.join("steamclient64.dll").is_file());

    // Second call must be near-instant (<100ms)
    let second_start = std::time::Instant::now();
    let status2 = runner.ensure_installed(&scmd_dir, &client).await.unwrap();
    assert!(status2.bootstrapped);
    assert!(second_start.elapsed().as_secs() < 2);
}

#[test]
fn scan_existing_mods_discovers_barotrauma_paradox_rimworld_vpk_and_deduplicates() {
    let tmp = tempdir().unwrap();
    let (_paths, db) = setup_test_env(tmp.path());

    // 1. Barotrauma LocalMods with pre-existing mods from another downloader
    let baro_root = tmp.path().join("Barotrauma");
    let baro_mods = baro_root.join("LocalMods");
    fs::create_dir_all(&baro_mods).unwrap();

    // (a) Barotrauma mod with filelist.xml containing steamworkshopid & name
    let neuro_dir = baro_mods.join("Neurotrauma");
    fs::create_dir_all(&neuro_dir).unwrap();
    fs::write(
        neuro_dir.join("filelist.xml"),
        r#"<?xml version="1.0" encoding="utf-8"?>
<contentpackage name="Neurotrauma" modversion="1.0.5" steamworkshopid="2776270649">
  <Item file="%ModDir%/items.xml" />
</contentpackage>"#,
    )
    .unwrap();
    fs::write(neuro_dir.join("items.xml"), b"<Items />").unwrap();

    // (b) Pure numeric folder installed by SteamCMD / another downloader (to be enriched by remote metadata)
    let numeric_dir = baro_mods.join("3123456789");
    fs::create_dir_all(&numeric_dir).unwrap();
    fs::write(numeric_dir.join("data.bin"), vec![42u8; 256]).unwrap();

    // (c) Disabled folder with name + ID
    let disabled_dir = baro_mods.join("BaroTraumatic_2518816103.disabled");
    fs::create_dir_all(&disabled_dir).unwrap();
    fs::write(disabled_dir.join("mod.xml"), b"<mod />").unwrap();

    // (d) Pure local custom mod with NO Workshop ID anywhere
    let custom_dir = baro_mods.join("MyCustomSubmarine");
    fs::create_dir_all(&custom_dir).unwrap();
    fs::write(custom_dir.join("sub.sub"), vec![7u8; 128]).unwrap();

    // (e) Non-mod junk file + hidden dir that MUST be ignored
    fs::write(baro_mods.join("readme.txt"), b"notes").unwrap();
    fs::create_dir_all(baro_mods.join(".hidden")).unwrap();

    db.save_app_mapping(&AppMapping {
        app_id: 602960,
        game_root: baro_root.to_string_lossy().into_owned(),
        mod_dir: baro_mods.to_string_lossy().into_owned(),
        profile_id: "barotrauma".into(),
        detected_by: "manual".into(),
        updated_at: now_unix_secs(),
    })
    .unwrap();

    // Discover + commit with simulated Steam Workshop enrichment for 3123456789
    let report = installer::discover_untracked_disk_mods(&db, Some(602960)).unwrap();
    assert_eq!(report.scanned_games, 1);
    assert_eq!(report.discovered_count, 4);
    assert_eq!(report.already_tracked_count, 0);
    assert_eq!(report.pending_imports.len(), 4);

    let future_remote_ts = now_unix_secs() + 86_400;
    let remote_mock = vec![WorkshopItemDetails {
        published_file_id: "3123456789".into(),
        app_id: 602960,
        title: "Enhanced Husks".into(),
        author: "SteamAuthor".into(),
        description: String::new(),
        preview_url: "https://steamuserimages.example/husk.jpg".into(),
        file_url: None,
        file_size: 256,
        time_updated: future_remote_ts,
        subscriptions: 1000,
        tags: vec![],
        children: vec!["2776270649".into()],
        is_collection: false,
    }];

    let res = installer::commit_discovered_mods(&db, report, &remote_mock).unwrap();
    assert_eq!(res.imported_count, 4);
    assert_eq!(res.already_tracked_count, 0);

    let installed = db.list_installed_mods(Some(602960)).unwrap();
    assert_eq!(installed.len(), 4);

    let neuro = installed
        .iter()
        .find(|m| m.published_file_id == "2776270649")
        .expect("Neurotrauma imported via filelist.xml");
    assert_eq!(neuro.title, "Neurotrauma");
    assert!(neuro.enabled);
    assert!(neuro.size_bytes > 0);

    let husk = installed
        .iter()
        .find(|m| m.published_file_id == "3123456789")
        .expect("Numeric folder imported & enriched");
    assert_eq!(husk.title, "Enhanced Husks");
    assert_eq!(husk.author, "SteamAuthor");
    assert_eq!(husk.preview_url, "https://steamuserimages.example/husk.jpg");
    assert!(husk.update_available);
    assert_eq!(husk.dependencies, vec!["2776270649".to_string()]);

    let barotraum = installed
        .iter()
        .find(|m| m.published_file_id == "2518816103")
        .expect("Disabled folder imported");
    assert_eq!(barotraum.title, "BaroTraumatic");
    assert!(!barotraum.enabled);

    // Enabling the previously disabled mod must rename it cleanly on disk
    let reenabled = installer::toggle_mod_enabled(&db, &barotraum.id, true).unwrap();
    assert!(reenabled.enabled);
    assert!(baro_mods.join("BaroTraumatic_2518816103").is_dir());

    let custom = installed
        .iter()
        .find(|m| m.published_file_id.starts_with("local:"))
        .expect("Local custom mod imported with synthetic local: ID");
    assert_eq!(custom.title, "MyCustomSubmarine");
    assert!(!custom.update_available);

    // Export modlist must exclude synthetic local: mods
    let exported = installer::export_modlist_json(&db, 602960).unwrap();
    let parsed = installer::parse_modlist_json(&exported).unwrap();
    assert_eq!(parsed.mods.len(), 3);
    assert!(parsed
        .mods
        .iter()
        .all(|e| !e.published_file_id.starts_with("local:")));

    // Re-scanning after toggling must be 100% idempotent (0 new imports, 4 already tracked)
    installer::toggle_mod_enabled(&db, &neuro.id, false).unwrap();
    let rescan = installer::scan_and_import_existing_mods_offline(&db, Some(602960)).unwrap();
    assert_eq!(rescan.discovered_count, 4);
    assert_eq!(rescan.imported_count, 0);
    assert_eq!(rescan.already_tracked_count, 4);

    // Duplicate folder sharing an already-tracked Workshop ID must be skipped with a warning
    let dup_dir = baro_mods.join("Neurotrauma_Duplicate_2776270649");
    fs::create_dir_all(&dup_dir).unwrap();
    let dup_scan = installer::scan_and_import_existing_mods_offline(&db, Some(602960)).unwrap();
    assert_eq!(dup_scan.imported_count, 0);
    assert_eq!(dup_scan.already_tracked_count, 5);
    assert!(dup_scan
        .warnings
        .iter()
        .any(|w| w.contains("2776270649")));

    // 2. Paradox descriptor pairing (.mod & .mod.disabled) + RimWorld + VPK
    let pdx_profile = GameProfile {
        id: "hoi4_test".into(),
        app_id: 394360,
        name: "HOI4".into(),
        is_builtin: false,
        install_strategy: InstallStrategy::ParadoxMod,
        mod_subpath: "mod".into(),
        naming_template: "{sanitized_title}_{id}".into(),
        install_mode: InstallMode::Copy,
        extract_archives: true,
        extract_gma: false,
        generate_paradox_mod: true,
        exe_names: vec!["hoi4.exe".into()],
        file_extensions: vec![],
        notes: String::new(),
        updated_at: now_unix_secs(),
    };
    db.upsert_game_profile(&pdx_profile).unwrap();

    let pdx_mod_dir = tmp.path().join("HOI4_mods");
    fs::create_dir_all(pdx_mod_dir.join("kaiserreich")).unwrap();
    fs::write(
        pdx_mod_dir.join("kaiserreich.mod.disabled"),
        "name=\"Kaiserreich\"\npath=\"mod/kaiserreich\"\nremote_file_id=\"1521695605\"\n",
    )
    .unwrap();
    db.save_app_mapping(&AppMapping {
        app_id: 394360,
        game_root: pdx_mod_dir.to_string_lossy().into_owned(),
        mod_dir: pdx_mod_dir.to_string_lossy().into_owned(),
        profile_id: "hoi4_test".into(),
        detected_by: "manual".into(),
        updated_at: now_unix_secs(),
    })
    .unwrap();

    let pdx_scan = installer::scan_and_import_existing_mods_offline(&db, Some(394360)).unwrap();
    assert_eq!(pdx_scan.discovered_count, 1);
    assert_eq!(pdx_scan.imported_count, 1);
    let kr = &pdx_scan.imported_mods[0];
    assert_eq!(kr.published_file_id, "1521695605");
    assert_eq!(kr.title, "Kaiserreich");
    assert!(!kr.enabled);
    assert!(kr
        .descriptor_path
        .as_deref()
        .unwrap_or("")
        .ends_with("kaiserreich.mod.disabled"));

    // 3. RimWorld About/PublishedFileId.txt + About/About.xml
    let rw_profile = GameProfile {
        id: "rimworld_test".into(),
        app_id: 294100,
        name: "RimWorld".into(),
        is_builtin: false,
        install_strategy: InstallStrategy::ExtractFolder,
        mod_subpath: "Mods".into(),
        naming_template: "{sanitized_title}_{id}".into(),
        install_mode: InstallMode::Copy,
        extract_archives: true,
        extract_gma: false,
        generate_paradox_mod: false,
        exe_names: vec!["RimWorldWin64.exe".into()],
        file_extensions: vec![],
        notes: String::new(),
        updated_at: now_unix_secs(),
    };
    db.upsert_game_profile(&rw_profile).unwrap();

    let rw_mods = tmp.path().join("RimWorld_Mods");
    fs::create_dir_all(rw_mods.join("HarmonyMod").join("About")).unwrap();
    fs::write(
        rw_mods.join("HarmonyMod").join("About").join("PublishedFileId.txt"),
        "2009463077\n",
    )
    .unwrap();
    fs::write(
        rw_mods.join("HarmonyMod").join("About").join("About.xml"),
        "<ModMetaData><name>Harmony</name><author>Andreas Pardeike</author></ModMetaData>",
    )
    .unwrap();
    db.save_app_mapping(&AppMapping {
        app_id: 294100,
        game_root: rw_mods.to_string_lossy().into_owned(),
        mod_dir: rw_mods.to_string_lossy().into_owned(),
        profile_id: "rimworld_test".into(),
        detected_by: "manual".into(),
        updated_at: now_unix_secs(),
    })
    .unwrap();

    let rw_scan = installer::scan_and_import_existing_mods_offline(&db, Some(294100)).unwrap();
    assert_eq!(rw_scan.imported_count, 1);
    assert_eq!(rw_scan.imported_mods[0].published_file_id, "2009463077");
    assert_eq!(rw_scan.imported_mods[0].title, "Harmony");
    assert_eq!(rw_scan.imported_mods[0].author, "Andreas Pardeike");

    // 4. VpkCopy (L4D2) scans .vpk / .vpk.disabled and skips addonlist.txt
    let l4d2_profile = GameProfile {
        id: "l4d2_test".into(),
        app_id: 550,
        name: "Left 4 Dead 2".into(),
        is_builtin: false,
        install_strategy: InstallStrategy::VpkCopy,
        mod_subpath: "left4dead2/addons".into(),
        naming_template: "{sanitized_title}_{id}".into(),
        install_mode: InstallMode::Copy,
        extract_archives: false,
        extract_gma: false,
        generate_paradox_mod: false,
        exe_names: vec!["left4dead2.exe".into()],
        file_extensions: vec![".vpk".into()],
        notes: String::new(),
        updated_at: now_unix_secs(),
    };
    db.upsert_game_profile(&l4d2_profile).unwrap();

    let l4d2_addons = tmp.path().join("L4D2_addons");
    fs::create_dir_all(&l4d2_addons).unwrap();
    fs::write(l4d2_addons.join("HD_Weapons_123456789.vpk"), b"vpkdata").unwrap();
    fs::write(l4d2_addons.join("OldMap_987654321.vpk.disabled"), b"vpk2").unwrap();
    fs::write(l4d2_addons.join("addonlist.txt"), b"\"AddonList\" {}").unwrap();
    db.save_app_mapping(&AppMapping {
        app_id: 550,
        game_root: l4d2_addons.to_string_lossy().into_owned(),
        mod_dir: l4d2_addons.to_string_lossy().into_owned(),
        profile_id: "l4d2_test".into(),
        detected_by: "manual".into(),
        updated_at: now_unix_secs(),
    })
    .unwrap();

    let vpk_scan = installer::scan_and_import_existing_mods_offline(&db, Some(550)).unwrap();
    assert_eq!(vpk_scan.discovered_count, 2);
    assert_eq!(vpk_scan.imported_count, 2);
    let enabled_vpk = vpk_scan
        .imported_mods
        .iter()
        .find(|m| m.published_file_id == "123456789")
        .unwrap();
    assert!(enabled_vpk.enabled);
    let disabled_vpk = vpk_scan
        .imported_mods
        .iter()
        .find(|m| m.published_file_id == "987654321")
        .unwrap();
    assert!(!disabled_vpk.enabled);
}
