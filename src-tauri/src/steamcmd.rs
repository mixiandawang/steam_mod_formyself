use crate::error::AppError;
use crate::models::{
    now_unix_millis, AuthMode, AuthPromptType, LogLevel, SteamAuthPromptEvent, SteamCmdLogEvent,
    SteamCmdStatus,
};
use futures_util::StreamExt;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use regex::Regex;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

const STEAMCMD_ZIP_URL: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd.zip";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

enum ActiveProcessHandle {
    Pty(Box<dyn portable_pty::ChildKiller + Send + Sync>),
    Pid(u32),
}

impl ActiveProcessHandle {
    fn kill(self) {
        match self {
            ActiveProcessHandle::Pty(mut killer) => {
                let _ = killer.kill();
            }
            ActiveProcessHandle::Pid(pid) => {
                kill_pid_tree(pid);
            }
        }
    }
}

fn kill_pid_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
}

fn has_bootstrapped_artifacts(steamcmd_dir: &Path) -> bool {
    let marker_path = steamcmd_dir.join(".bootstrapped");
    if marker_path.is_file() {
        return true;
    }
    let exe_path = steamcmd_dir.join("steamcmd.exe");
    let has_dll = steamcmd_dir.join("steamclient.dll").is_file()
        || steamcmd_dir.join("steamclient64.dll").is_file();
    let updated_exe = std::fs::metadata(&exe_path)
        .map(|m| m.len() > 2_000_000)
        .unwrap_or(false);
    has_dll && updated_exe
}

#[derive(Clone)]
pub struct SteamCmdRunner {
    run_lock: Arc<tokio::sync::Mutex<()>>,
    active_killer: Arc<Mutex<Option<ActiveProcessHandle>>>,
    pending_auth: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<Option<String>>>>>,
    app_handle: Arc<Mutex<Option<AppHandle>>>,
}

impl Default for SteamCmdRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl SteamCmdRunner {
    pub fn new() -> Self {
        Self {
            run_lock: Arc::new(tokio::sync::Mutex::new(())),
            active_killer: Arc::new(Mutex::new(None)),
            pending_auth: Arc::new(Mutex::new(HashMap::new())),
            app_handle: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_app_handle(&self, handle: AppHandle) {
        if let Ok(mut guard) = self.app_handle.lock() {
            *guard = Some(handle);
        }
    }

    fn emit_log(&self, level: LogLevel, line: impl Into<String>) {
        let line = line.into();
        if line.trim().is_empty() {
            return;
        }
        if let Ok(guard) = self.app_handle.lock() {
            if let Some(handle) = guard.as_ref() {
                let _ = handle.emit(
                    "steamcmd-log",
                    SteamCmdLogEvent {
                        timestamp: now_unix_millis(),
                        level,
                        line,
                    },
                );
            }
        }
    }

    fn emit_auth_prompt(&self, event: SteamAuthPromptEvent) {
        if let Ok(guard) = self.app_handle.lock() {
            if let Some(handle) = guard.as_ref() {
                let _ = handle.emit("steam-auth-prompt", event);
            }
        }
    }

    pub fn get_status(&self, steamcmd_dir: &Path) -> SteamCmdStatus {
        let exe_path = steamcmd_dir.join("steamcmd.exe");
        let active_process = self
            .active_killer
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);

        SteamCmdStatus {
            installed: exe_path.is_file(),
            exe_path: exe_path.to_string_lossy().into_owned(),
            bootstrapped: exe_path.is_file() && has_bootstrapped_artifacts(steamcmd_dir),
            active_process,
        }
    }

    pub async fn ensure_installed(
        &self,
        steamcmd_dir: &Path,
        client: &reqwest::Client,
    ) -> Result<SteamCmdStatus, AppError> {
        let _guard = self.run_lock.lock().await;
        self.ensure_installed_locked(steamcmd_dir, client).await
    }

    async fn ensure_installed_locked(
        &self,
        steamcmd_dir: &Path,
        client: &reqwest::Client,
    ) -> Result<SteamCmdStatus, AppError> {
        tokio::fs::create_dir_all(steamcmd_dir).await?;
        let exe_path = steamcmd_dir.join("steamcmd.exe");
        let marker_path = steamcmd_dir.join(".bootstrapped");

        if !exe_path.is_file() {
            self.emit_log(
                LogLevel::Info,
                format!("Downloading SteamCMD archive to {}...", steamcmd_dir.display()),
            );

            let resp = client.get(STEAMCMD_ZIP_URL).send().await?;
            if !resp.status().is_success() {
                return Err(AppError::SteamCmd(format!(
                    "Failed to download steamcmd.zip: HTTP {}",
                    resp.status()
                )));
            }

            let zip_path = steamcmd_dir.join("steamcmd.zip");
            let mut zip_file = tokio::fs::File::create(&zip_path).await?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let bytes = chunk?;
                zip_file.write_all(&bytes).await?;
            }
            zip_file.flush().await?;
            drop(zip_file);

            let steamcmd_dir_owned = steamcmd_dir.to_path_buf();
            let zip_path_owned = zip_path.clone();
            tokio::task::spawn_blocking(move || {
                extract_steamcmd_zip(&zip_path_owned, &steamcmd_dir_owned)
            })
            .await??;

            let _ = tokio::fs::remove_file(&zip_path).await;

            if !exe_path.is_file() {
                return Err(AppError::SteamCmd(
                    "steamcmd.exe was not found after extracting steamcmd.zip".into(),
                ));
            }
        }

        if has_bootstrapped_artifacts(steamcmd_dir) {
            if !marker_path.is_file() {
                let _ = tokio::fs::write(&marker_path, b"bootstrapped\n").await;
            }
            return Ok(self.get_status(steamcmd_dir));
        }

        if !marker_path.is_file() {
            self.emit_log(
                LogLevel::Info,
                "Running one-time SteamCMD self-update bootstrap (+quit)...",
            );
            let args = vec!["+quit".to_string()];
            let exit_code = self
                .run_piped_command(&exe_path, steamcmd_dir, &args, CancellationToken::new())
                .await?;

            // Valve's SteamCMD returns 0 or 7 after its first self-update bootstrap
            if exit_code != 0 && exit_code != 7 && !has_bootstrapped_artifacts(steamcmd_dir) {
                return Err(AppError::SteamCmd(format!(
                    "SteamCMD bootstrap exited with unexpected code {exit_code}"
                )));
            }

            tokio::fs::write(&marker_path, b"bootstrapped\n").await?;
            self.emit_log(LogLevel::Info, "SteamCMD bootstrap complete.");
        }

        Ok(self.get_status(steamcmd_dir))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_workshop_item(
        &self,
        steamcmd_dir: &Path,
        staging_dir: &Path,
        app_id: u32,
        published_file_id: &str,
        auth_mode: AuthMode,
        steam_username: &str,
        client: &reqwest::Client,
        cancel_token: CancellationToken,
    ) -> Result<PathBuf, AppError> {
        if auth_mode == AuthMode::Account && steam_username.trim().is_empty() {
            return Err(AppError::InvalidInput(
                "Steam username is required when authMode is 'account'".into(),
            ));
        }

        let _lock_guard = tokio::select! {
            _ = cancel_token.cancelled() => {
                return Err(AppError::SteamCmd("SteamCMD job cancelled before start".into()));
            }
            guard = self.run_lock.lock() => guard,
        };

        if cancel_token.is_cancelled() {
            return Err(AppError::SteamCmd("SteamCMD job cancelled".into()));
        }

        let status = self.get_status(steamcmd_dir);
        if !status.installed || !status.bootstrapped {
            self.ensure_installed_locked(steamcmd_dir, client).await?;
        }

        let exe_path = steamcmd_dir.join("steamcmd.exe");
        let steamcmd_stage = staging_dir.join("steamcmd_stage");
        tokio::fs::create_dir_all(&steamcmd_stage).await?;

        let stage_str = steamcmd_stage.to_string_lossy().into_owned();
        let mut args = vec!["+@ShutdownOnFailedCommand".to_string(), "1".to_string()];
        match auth_mode {
            AuthMode::Anonymous => {
                args.push("+@NoPromptForPassword".to_string());
                args.push("1".to_string());
                args.push("+force_install_dir".to_string());
                args.push(stage_str);
                args.push("+login".to_string());
                args.push("anonymous".to_string());
            }
            AuthMode::Account => {
                args.push("+@NoPromptForPassword".to_string());
                args.push("0".to_string());
                args.push("+force_install_dir".to_string());
                args.push(stage_str);
                args.push("+login".to_string());
                args.push(steam_username.trim().to_string());
            }
        }
        args.push("+workshop_download_item".to_string());
        args.push(app_id.to_string());
        args.push(published_file_id.trim().to_string());
        args.push("validate".to_string());
        args.push("+quit".to_string());

        self.emit_log(
            LogLevel::Cmd,
            format!(
                "steamcmd.exe +force_install_dir \"{}\" +login {} +workshop_download_item {} {} validate +quit",
                steamcmd_stage.display(),
                if auth_mode == AuthMode::Anonymous {
                    "anonymous"
                } else {
                    steam_username.trim()
                },
                app_id,
                published_file_id.trim()
            ),
        );

        // Anonymous downloads require no interactive prompts -> use fast, deadlock-free piped runner.
        // Account logins may prompt for password / Steam Guard -> use interactive ConPTY runner.
        let exit_code = match auth_mode {
            AuthMode::Anonymous => {
                self.run_piped_command(&exe_path, steamcmd_dir, &args, cancel_token.clone())
                    .await?
            }
            AuthMode::Account => {
                self.run_pty_command(
                    &exe_path,
                    steamcmd_dir,
                    &args,
                    steam_username.trim(),
                    cancel_token.clone(),
                )
                .await?
            }
        };

        if cancel_token.is_cancelled() {
            return Err(AppError::SteamCmd("SteamCMD download interrupted".into()));
        }

        let output_dir = steamcmd_stage
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(app_id.to_string())
            .join(published_file_id.trim());

        if exit_code != 0 && !output_dir.is_dir() {
            return Err(AppError::SteamCmd(format!(
                "SteamCMD exited with code {exit_code} and did not produce workshop item {published_file_id}"
            )));
        }

        if !output_dir.is_dir() {
            return Err(AppError::SteamCmd(format!(
                "SteamCMD finished (code {exit_code}) but output directory '{}' was not created. \
                 Anonymous login can only download Workshop items that are open to anonymous \
                 accounts; for a paid game switch Settings → Steam account to a real login \
                 (or subscribe the item in the Steam client first). 匿名登录只能下载对匿名开放的工坊物品，\
                 付费游戏的物品需要改用 Steam 账号登录，或先在 Steam 客户端订阅。",
                output_dir.display()
            )));
        }

        Ok(output_dir)
    }

    async fn run_piped_command(
        &self,
        exe_path: &Path,
        working_dir: &Path,
        args: &[String],
        cancel_token: CancellationToken,
    ) -> Result<u32, AppError> {
        let mut cmd = tokio::process::Command::new(exe_path);
        cmd.current_dir(working_dir)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| AppError::SteamCmd(format!("Failed to spawn steamcmd.exe: {e}")))?;

        let pid = child.id();
        if let Some(pid_val) = pid {
            if let Ok(mut guard) = self.active_killer.lock() {
                *guard = Some(ActiveProcessHandle::Pid(pid_val));
            }
        }

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let runner_out = self.clone();
        let out_task = tokio::spawn(async move {
            if let Some(stream) = stdout {
                pump_async_pipe(runner_out, stream).await;
            }
        });

        let runner_err = self.clone();
        let err_task = tokio::spawn(async move {
            if let Some(stream) = stderr {
                pump_async_pipe(runner_err, stream).await;
            }
        });

        let status = tokio::select! {
            _ = cancel_token.cancelled() => {
                self.kill_active_process();
                let _ = child.kill().await;
                child.wait().await
            }
            res = child.wait() => res,
        };

        if let Ok(mut guard) = self.active_killer.lock() {
            *guard = None;
        }

        // Wait briefly for remaining buffered log lines to flush (never hang if a detached helper inherits a pipe)
        let _ = tokio::time::timeout(Duration::from_secs(2), out_task).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), err_task).await;

        let exit_status =
            status.map_err(|e| AppError::SteamCmd(format!("Failed waiting for steamcmd.exe: {e}")))?;

        Ok(exit_status.code().unwrap_or(0) as u32)
    }

    async fn run_pty_command(
        &self,
        exe_path: &Path,
        working_dir: &Path,
        args: &[String],
        username: &str,
        cancel_token: CancellationToken,
    ) -> Result<u32, AppError> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 30,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::SteamCmd(format!("Failed to open ConPTY: {e}")))?;

        let mut cmd = CommandBuilder::new(exe_path);
        cmd.cwd(working_dir);
        for arg in args {
            cmd.arg(arg);
        }

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| AppError::SteamCmd(format!("Failed to spawn steamcmd.exe: {e}")))?;

        // Drop slave side immediately so ConPTY EOF propagates cleanly when child exits
        drop(pair.slave);

        let killer = child.clone_killer();
        if let Ok(mut guard) = self.active_killer.lock() {
            *guard = Some(ActiveProcessHandle::Pty(killer));
        }

        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| AppError::SteamCmd(format!("Failed to clone PTY reader: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| AppError::SteamCmd(format!("Failed to take PTY writer: {e}")))?;

        let runner_clone = self.clone();
        let username_owned = username.to_string();
        let reader_cancel = cancel_token.clone();

        let reader_handle = std::thread::spawn(move || {
            pump_pty_output(runner_clone, reader, writer, &username_owned, reader_cancel);
        });

        let wait_handle = tokio::task::spawn_blocking(move || child.wait());
        tokio::pin!(wait_handle);

        let exit_result = tokio::select! {
            _ = cancel_token.cancelled() => {
                self.kill_active_process();
                (&mut wait_handle).await
            }
            res = &mut wait_handle => res,
        };

        // Drop master PTY handle so reader thread gets EOF if not already closed
        drop(pair.master);

        if let Ok(mut guard) = self.active_killer.lock() {
            *guard = None;
        }
        self.clear_pending_auth();

        // Bounded drain so ConPTY pipe handles can never deadlock after child exit
        let join_task = tokio::task::spawn_blocking(move || {
            let _ = reader_handle.join();
        });
        let _ = tokio::time::timeout(Duration::from_secs(2), join_task).await;

        let exit_status = exit_result?
            .map_err(|e| AppError::SteamCmd(format!("Failed waiting for steamcmd.exe: {e}")))?;

        Ok(exit_status.exit_code())
    }

    pub fn submit_auth_response(
        &self,
        request_id: &str,
        secret: Option<String>,
    ) -> Result<(), AppError> {
        let sender = {
            let mut guard = self
                .pending_auth
                .lock()
                .map_err(|e| AppError::Internal(format!("Auth mutex poisoned: {e}")))?;
            guard.remove(request_id)
        };

        let is_cancel = secret.is_none();

        if let Some(tx) = sender {
            if is_cancel {
                self.kill_active_process();
            }
            let _ = tx.send(secret);
            Ok(())
        } else if is_cancel {
            Ok(())
        } else {
            Err(AppError::NotFound(format!(
                "No pending Steam auth request '{request_id}'"
            )))
        }
    }

    pub fn kill_active_process(&self) {
        if let Ok(mut guard) = self.active_killer.lock() {
            if let Some(handle) = guard.take() {
                handle.kill();
            }
        }
        self.clear_pending_auth();
    }

    fn clear_pending_auth(&self) {
        if let Ok(mut guard) = self.pending_auth.lock() {
            for (_, tx) in guard.drain() {
                let _ = tx.send(None);
            }
        }
    }
}

async fn pump_async_pipe<R: AsyncRead + Unpin>(runner: SteamCmdRunner, mut reader: R) {
    let mut buf = [0u8; 4096];
    let mut text_buffer = String::new();

    loop {
        match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                let raw_chunk = String::from_utf8_lossy(&buf[..n]);
                let clean = strip_ansi_sequences(&raw_chunk);
                if clean.is_empty() {
                    continue;
                }
                text_buffer.push_str(&clean);

                while let Some(pos) = text_buffer.find(&['\n', '\r'][..]) {
                    let line = text_buffer[..pos].trim().to_string();
                    let skip_len = if text_buffer[pos..].starts_with("\r\n") {
                        2
                    } else {
                        1
                    };
                    text_buffer.drain(..pos + skip_len);

                    if !line.is_empty() {
                        let level = classify_log_level(&line);
                        runner.emit_log(level, &line);
                    }
                }
            }
            Err(_) => break,
        }
    }

    let remaining = text_buffer.trim();
    if !remaining.is_empty() {
        let level = classify_log_level(remaining);
        runner.emit_log(level, remaining.to_string());
    }
}

fn pump_pty_output(
    runner: SteamCmdRunner,
    mut reader: Box<dyn Read + Send>,
    mut writer: Box<dyn Write + Send>,
    username: &str,
    cancel_token: CancellationToken,
) {
    let mut buf = [0u8; 4096];
    let mut text_buffer = String::new();
    let mut last_mobile_prompt_emitted = false;

    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let raw_chunk = String::from_utf8_lossy(&buf[..n]);
                // Respond to ConPTY Device Status Report (DSR) cursor query so ConPTY never stalls
                if raw_chunk.contains("\x1b[6n") {
                    let _ = writer.write_all(b"\x1b[1;1R");
                    let _ = writer.flush();
                }

                let clean = strip_ansi_sequences(&raw_chunk);
                if clean.is_empty() {
                    continue;
                }
                text_buffer.push_str(&clean);

                // Emit complete lines as telemetry logs and check for newline-terminated prompts
                let mut aborted = false;
                while let Some(pos) = text_buffer.find(&['\n', '\r'][..]) {
                    let line = text_buffer[..pos].trim().to_string();
                    let skip_len = if text_buffer[pos..].starts_with("\r\n") {
                        2
                    } else {
                        1
                    };
                    text_buffer.drain(..pos + skip_len);

                    if !line.is_empty() {
                        let level = classify_log_level(&line);
                        runner.emit_log(level, &line);

                        if let Some(prompt_type) = detect_interactive_prompt(&line) {
                            if !dispatch_auth_prompt(
                                &runner,
                                &mut writer,
                                username,
                                prompt_type,
                                line,
                                &cancel_token,
                                &mut last_mobile_prompt_emitted,
                            ) {
                                aborted = true;
                                break;
                            }
                        }
                    }
                }
                if aborted {
                    break;
                }

                // Check partial line tail for interactive blocking prompts (no trailing newline)
                let tail = text_buffer.trim();
                if let Some(prompt_type) = detect_interactive_prompt(tail) {
                    let prompt_msg = tail.to_string();
                    text_buffer.clear();
                    runner.emit_log(LogLevel::Info, &prompt_msg);

                    if !dispatch_auth_prompt(
                        &runner,
                        &mut writer,
                        username,
                        prompt_type,
                        prompt_msg,
                        &cancel_token,
                        &mut last_mobile_prompt_emitted,
                    ) {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }

    let remaining = text_buffer.trim();
    if !remaining.is_empty() {
        let level = classify_log_level(remaining);
        runner.emit_log(level, remaining.to_string());
    }
}

fn dispatch_auth_prompt(
    runner: &SteamCmdRunner,
    writer: &mut Box<dyn Write + Send>,
    username: &str,
    prompt_type: AuthPromptType,
    prompt_msg: String,
    cancel_token: &CancellationToken,
    last_mobile_prompt_emitted: &mut bool,
) -> bool {
    if prompt_type == AuthPromptType::SteamGuardMobileConfirm {
        if !*last_mobile_prompt_emitted {
            *last_mobile_prompt_emitted = true;
            let request_id = uuid::Uuid::new_v4().to_string();
            let (tx, _rx) = tokio::sync::oneshot::channel::<Option<String>>();
            if let Ok(mut guard) = runner.pending_auth.lock() {
                guard.insert(request_id.clone(), tx);
            }
            runner.emit_auth_prompt(SteamAuthPromptEvent {
                request_id,
                prompt_type,
                username: username.to_string(),
                message: prompt_msg,
            });
        }
        return true;
    }

    let request_id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = tokio::sync::oneshot::channel::<Option<String>>();
    if let Ok(mut guard) = runner.pending_auth.lock() {
        guard.insert(request_id.clone(), tx);
    }

    runner.emit_auth_prompt(SteamAuthPromptEvent {
        request_id,
        prompt_type,
        username: username.to_string(),
        message: prompt_msg,
    });

    if cancel_token.is_cancelled() {
        runner.kill_active_process();
        return false;
    }

    match rx.blocking_recv() {
        Ok(Some(mut secret)) => {
            let mut payload = Vec::with_capacity(secret.len() + 2);
            payload.extend_from_slice(secret.as_bytes());
            payload.extend_from_slice(b"\r\n");
            let _ = writer.write_all(&payload);
            let _ = writer.flush();
            secret.clear();
            drop(secret);
            payload.fill(0);
            true
        }
        _ => {
            runner.kill_active_process();
            false
        }
    }
}

fn classify_log_level(line: &str) -> LogLevel {
    let lower = line.to_ascii_lowercase();
    if lower.contains("error") || lower.contains("failed") || lower.contains("fatal") {
        LogLevel::Error
    } else if lower.contains("warning") || lower.contains("retry") || lower.contains("timeout") {
        LogLevel::Warn
    } else {
        LogLevel::Info
    }
}

fn matches_mobile_confirm(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("waiting for confirmation") || lower.contains("steam mobile app")
}

pub fn detect_interactive_prompt(tail: &str) -> Option<AuthPromptType> {
    if tail.is_empty() {
        return None;
    }
    let lower = tail.to_ascii_lowercase();
    if lower.ends_with("password:") || lower.contains("password:") {
        Some(AuthPromptType::Password)
    } else if lower.contains("two-factor code:") {
        Some(AuthPromptType::SteamGuardTotp)
    } else if lower.contains("steam guard code:") || lower.contains("email auth code:") {
        Some(AuthPromptType::SteamGuardEmail)
    } else if matches_mobile_confirm(tail) {
        Some(AuthPromptType::SteamGuardMobileConfirm)
    } else {
        None
    }
}

pub fn strip_ansi_sequences(input: &str) -> String {
    static ANSI_RE: OnceLock<Regex> = OnceLock::new();
    let re = ANSI_RE.get_or_init(|| {
        Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-?]*[ -/]*[@-~]|\x1b[@-Z\\-_]")
            .expect("valid ANSI regex")
    });
    re.replace_all(input, "").into_owned()
}

fn extract_steamcmd_zip(zip_path: &Path, target_dir: &Path) -> Result<(), AppError> {
    let file = File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let raw_name = entry.name().replace('\\', "/");
        let rel_path = Path::new(&raw_name);

        let mut safe_components = PathBuf::new();
        let mut valid = true;
        for comp in rel_path.components() {
            match comp {
                Component::Normal(part) => safe_components.push(part),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    valid = false;
                    break;
                }
            }
        }

        if !valid || safe_components.as_os_str().is_empty() {
            return Err(AppError::Archive(format!(
                "Unsafe path inside steamcmd.zip: {}",
                entry.name()
            )));
        }

        let dest = target_dir.join(&safe_components);
        if entry.is_dir() {
            std::fs::create_dir_all(&dest)?;
        } else {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_ansi_removes_csi_and_osc_sequences() {
        let raw = "\x1b]0;SteamCMD\x07\x1b[1;32mSuccess!\x1b[0m \x1b[2KDownloaded item";
        assert_eq!(strip_ansi_sequences(raw), "Success! Downloaded item");
    }

    #[test]
    fn detect_interactive_prompt_identifies_all_types() {
        assert_eq!(
            detect_interactive_prompt("password:"),
            Some(AuthPromptType::Password)
        );
        assert_eq!(
            detect_interactive_prompt("Steam Guard code:"),
            Some(AuthPromptType::SteamGuardEmail)
        );
        assert_eq!(
            detect_interactive_prompt("Two-factor code:"),
            Some(AuthPromptType::SteamGuardTotp)
        );
        assert_eq!(
            detect_interactive_prompt("Waiting for confirmation from Steam Mobile App..."),
            Some(AuthPromptType::SteamGuardMobileConfirm)
        );
        assert_eq!(detect_interactive_prompt("Downloading item 12345..."), None);
    }
}
