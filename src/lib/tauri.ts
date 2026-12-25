import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { openPath, openUrl, revealItemInDir } from '@tauri-apps/plugin-opener';
import type {
  AppErrorPayload,
  AppInfo,
  AppLogEntry,
  AppMapping,
  AppSettings,
  ClipboardWorkshopDetectedEvent,
  DownloadJob,
  DownloadProgressEvent,
  EnqueueItemRequest,
  FavoriteEntry,
  GameProfile,
  GameSearchHit,
  GenericDownloadEvent,
  GenericDownloadResult,
  ImportModlistResult,
  ImportPresetsResult,
  InstalledMod,
  LoaderTemplate,
  ModLibraryUpdatedEvent,
  ModUpdateCheckResult,
  NewFavoritePayload,
  NetworkAutofixEvent,
  NetworkAutofixReport,
  NetworkDiagnostics,
  NexusGame,
  QueueUpdatedEvent,
  ResolvedWorkshopBatch,
  ScanCandidate,
  ScanInstalledModsResult,
  SourceItem,
  SteamAuthPromptEvent,
  SteamCmdLogEvent,
  SteamCmdStatus,
  SteamDiscovery,
  ThunderstoreCommunity,
  ThunderstoreInstallResult,
  UpdateSettingsPayload,
  WorkshopBrowseQuery,
  WorkshopBrowseResult,
  WorkshopItemDetails,
} from '../types/contracts';

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

function assertTauri<T>(fallback?: T): T | undefined {
  if (!isTauriRuntime()) {
    if (fallback !== undefined) {
      return fallback;
    }
    throw new Error('Tauri runtime is not available in browser preview mode.');
  }
  return undefined;
}

async function safeInvoke<T>(cmd: string, args?: Record<string, unknown>, browserFallback?: T): Promise<T> {
  if (!isTauriRuntime()) {
    if (browserFallback !== undefined) {
      return browserFallback;
    }
    throw new Error(`Tauri IPC unavailable for command "${cmd}".`);
  }
  return invoke<T>(cmd, args);
}

async function safeListen<T>(
  eventName: string,
  handler: (payload: T) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<T>(eventName, (event) => {
    handler(event.payload);
  });
}

// --- Settings & Paths ---

export function getSettings(): Promise<AppSettings> {
  return safeInvoke<AppSettings>('get_settings');
}

export function updateSettings(payload: UpdateSettingsPayload): Promise<AppSettings> {
  return safeInvoke<AppSettings>('update_settings', { payload });
}

export function getAppInfo(): Promise<AppInfo> {
  return safeInvoke<AppInfo>('get_app_info');
}

// --- Workshop API & Resolution ---

export function parseAndResolveInputs(rawInput: string): Promise<ResolvedWorkshopBatch> {
  return safeInvoke<ResolvedWorkshopBatch>('parse_and_resolve_inputs', { rawInput });
}

export function resolveCollection(collectionId: string): Promise<ResolvedWorkshopBatch> {
  return safeInvoke<ResolvedWorkshopBatch>('resolve_collection', { collectionId });
}

export function browseWorkshop(query: WorkshopBrowseQuery): Promise<WorkshopBrowseResult> {
  return safeInvoke<WorkshopBrowseResult>('browse_workshop', { query });
}

/** Long description and metadata for one item (the browse list only has the blurb). */
export function workshopItemDetails(publishedFileId: string): Promise<WorkshopItemDetails> {
  return safeInvoke<WorkshopItemDetails>('workshop_item_details', { publishedFileId });
}

export function searchGames(term: string): Promise<GameSearchHit[]> {
  return safeInvoke<GameSearchHit[]>('search_games', { term }, []);
}

export function translateText(text: string, target = 'zh-CN'): Promise<string> {
  return safeInvoke<string>('translate_text', { text, target }, '');
}

export function getAppLogs(limit = 400): Promise<AppLogEntry[]> {
  return safeInvoke<AppLogEntry[]>('get_app_logs', { limit }, []);
}

export function clearAppLogs(): Promise<void> {
  return safeInvoke<void>('clear_app_logs', undefined, undefined);
}

export function logFrontendEvent(level: string, message: string): void {
  void safeInvoke<void>('log_frontend_event', { level, message });
}

export function getAppLogPath(): Promise<string> {
  return safeInvoke<string>('get_app_log_path', undefined, '');
}

// --- Favorites ---

export function listFavorites(): Promise<FavoriteEntry[]> {
  return safeInvoke<FavoriteEntry[]>('list_favorites', undefined, []);
}

export function addFavorite(payload: NewFavoritePayload): Promise<FavoriteEntry> {
  return invoke<FavoriteEntry>('add_favorite', { payload });
}

export function removeFavorite(id: string): Promise<void> {
  return safeInvoke<void>('remove_favorite', { id }, undefined);
}

export function updateFavoriteNote(id: string, note: string): Promise<FavoriteEntry> {
  return invoke<FavoriteEntry>('update_favorite_note', { id, note });
}

// --- Third-party Sources (Thunderstore / GitHub / Nexus) ---

export function thunderstoreCommunities(): Promise<ThunderstoreCommunity[]> {
  return safeInvoke<ThunderstoreCommunity[]>('thunderstore_communities', undefined, []);
}

export function thunderstoreSearch(
  community: string,
  query = '',
  limit = 30,
  refresh = false,
): Promise<SourceItem[]> {
  return safeInvoke<SourceItem[]>(
    'thunderstore_search',
    { community, query, limit, refresh },
    [],
  );
}

export function thunderstoreInstall(
  packageName: string,
  downloadUrl: string,
  targetDir: string,
): Promise<ThunderstoreInstallResult> {
  return invoke<ThunderstoreInstallResult>('thunderstore_install', {
    packageName,
    downloadUrl,
    targetDir,
  });
}

export function githubSearch(query: string, limit = 24): Promise<SourceItem[]> {
  return safeInvoke<SourceItem[]>('github_search', { query, limit }, []);
}

export function nexusGames(): Promise<NexusGame[]> {
  return safeInvoke<NexusGame[]>('nexus_games', undefined, []);
}

export function nexusFeed(game: string, mode = 'latest'): Promise<SourceItem[]> {
  return safeInvoke<SourceItem[]>('nexus_feed', { game, mode }, []);
}

export function moddbSearch(query: string, limit = 24): Promise<SourceItem[]> {
  return safeInvoke<SourceItem[]>('moddb_search', { query, limit }, []);
}

export function networkDiagnostics(): Promise<NetworkDiagnostics> {
  return invoke<NetworkDiagnostics>('network_diagnostics');
}

export function networkAutofix(
  targetStreak = 3,
  maxAttempts = 12,
): Promise<NetworkAutofixReport> {
  return invoke<NetworkAutofixReport>('network_autofix', { targetStreak, maxAttempts });
}

export function onNetworkAutofix(
  handler: (payload: NetworkAutofixEvent) => void,
): Promise<UnlistenFn> {
  return safeListen<NetworkAutofixEvent>('network-autofix', handler);
}

// --- Generic (any link) multi-connection downloader ---

export function genericDownload(
  taskId: string,
  url: string,
  targetDir: string,
  filename?: string | null,
  connections = 6,
): Promise<GenericDownloadResult> {
  return invoke<GenericDownloadResult>('generic_download', {
    taskId,
    url,
    targetDir,
    filename: filename ?? null,
    connections,
  });
}

export function genericDownloadCancel(taskId: string): Promise<boolean> {
  return safeInvoke<boolean>('generic_download_cancel', { taskId }, false);
}

export function onGenericDownload(
  handler: (payload: GenericDownloadEvent) => void,
): Promise<UnlistenFn> {
  return safeListen<GenericDownloadEvent>('generic-download', handler);
}

export function discoverSteamGames(): Promise<SteamDiscovery> {
  return safeInvoke<SteamDiscovery>(
    'discover_steam_games',
    undefined,
    { steamRoot: '', libraries: [], games: [] },
  );
}

export function loaderTemplates(): Promise<LoaderTemplate[]> {
  return safeInvoke<LoaderTemplate[]>('loader_templates', undefined, []);
}

// --- Queue, Downloads & Staged Install ---

export function enqueueWorkshopItems(items: EnqueueItemRequest[]): Promise<DownloadJob[]> {
  return safeInvoke<DownloadJob[]>('enqueue_workshop_items', { items });
}

export function getQueue(): Promise<DownloadJob[]> {
  return safeInvoke<DownloadJob[]>('get_queue', undefined, []);
}

export function pauseJob(jobId: string): Promise<DownloadJob> {
  return safeInvoke<DownloadJob>('pause_job', { jobId });
}

export function resumeJob(jobId: string): Promise<DownloadJob> {
  return safeInvoke<DownloadJob>('resume_job', { jobId });
}

export function cancelJob(jobId: string): Promise<DownloadJob> {
  return safeInvoke<DownloadJob>('cancel_job', { jobId });
}

export function retryJob(jobId: string): Promise<DownloadJob> {
  return safeInvoke<DownloadJob>('retry_job', { jobId });
}

export function clearCompletedJobs(): Promise<number> {
  return safeInvoke<number>('clear_completed_jobs', undefined, 0);
}

export function installStagedJob(jobId: string): Promise<InstalledMod> {
  return safeInvoke<InstalledMod>('install_staged_job', { jobId });
}

export function submitSteamAuthResponse(requestId: string, secret: string | null): Promise<void> {
  return safeInvoke<void>('submit_steam_auth_response', { requestId, secret });
}

// --- SteamCMD ---

export function ensureSteamcmdInstalled(): Promise<SteamCmdStatus> {
  return safeInvoke<SteamCmdStatus>('ensure_steamcmd_installed');
}

export function getSteamcmdStatus(): Promise<SteamCmdStatus> {
  return safeInvoke<SteamCmdStatus>('get_steamcmd_status');
}

// --- Installed Library & Updates ---

export function listInstalledMods(appId: number | null = null): Promise<InstalledMod[]> {
  return safeInvoke<InstalledMod[]>('list_installed_mods', { appId }, []);
}

export function scanInstalledMods(appId: number | null = null): Promise<ScanInstalledModsResult> {
  return safeInvoke<ScanInstalledModsResult>('scan_installed_mods', { appId });
}

export function toggleModEnabled(modId: string, enabled: boolean): Promise<InstalledMod> {
  return safeInvoke<InstalledMod>('toggle_mod_enabled', { modId, enabled });
}

export function uninstallMod(modId: string): Promise<number> {
  return safeInvoke<number>('uninstall_mod', { modId });
}

export function checkModUpdates(appId: number | null = null): Promise<ModUpdateCheckResult[]> {
  return safeInvoke<ModUpdateCheckResult[]>('check_mod_updates', { appId });
}

export function exportModlistJson(appId: number): Promise<string> {
  return safeInvoke<string>('export_modlist_json', { appId });
}

export function importModlistJson(jsonStr: string): Promise<ImportModlistResult> {
  return safeInvoke<ImportModlistResult>('import_modlist_json', { jsonStr });
}

// --- Profiles, Presets & Cracked Scanner ---

export function listGameProfiles(): Promise<GameProfile[]> {
  return safeInvoke<GameProfile[]>('list_game_profiles', undefined, []);
}

export function upsertGameProfile(profile: GameProfile): Promise<GameProfile> {
  return safeInvoke<GameProfile>('upsert_game_profile', { profile });
}

export function deleteGameProfile(profileId: string): Promise<void> {
  return safeInvoke<void>('delete_game_profile', { profileId });
}

export function exportPresetsJson(): Promise<string> {
  return safeInvoke<string>('export_presets_json');
}

export function importPresetsJson(jsonStr: string): Promise<ImportPresetsResult> {
  return safeInvoke<ImportPresetsResult>('import_presets_json', { jsonStr });
}

export function listAppMappings(): Promise<AppMapping[]> {
  return safeInvoke<AppMapping[]>('list_app_mappings', undefined, []);
}

export function saveAppMapping(mapping: AppMapping): Promise<AppMapping> {
  return safeInvoke<AppMapping>('save_app_mapping', { mapping });
}

export function deleteAppMapping(appId: number): Promise<void> {
  return safeInvoke<void>('delete_app_mapping', { appId });
}

export function scanCrackedGames(
  rootDir: string,
  maxDepth: number | null = 4,
): Promise<ScanCandidate[]> {
  return safeInvoke<ScanCandidate[]>('scan_cracked_games', { rootDir, maxDepth });
}

// --- Typed Event Listeners ---

export function onQueueUpdated(handler: (payload: QueueUpdatedEvent) => void): Promise<UnlistenFn> {
  return safeListen<QueueUpdatedEvent>('queue-updated', handler);
}

export function onDownloadProgress(
  handler: (payload: DownloadProgressEvent) => void,
): Promise<UnlistenFn> {
  return safeListen<DownloadProgressEvent>('download-progress', handler);
}

export function onSteamCmdLog(handler: (payload: SteamCmdLogEvent) => void): Promise<UnlistenFn> {
  return safeListen<SteamCmdLogEvent>('steamcmd-log', handler);
}

export function onSteamAuthPrompt(
  handler: (payload: SteamAuthPromptEvent) => void,
): Promise<UnlistenFn> {
  return safeListen<SteamAuthPromptEvent>('steam-auth-prompt', handler);
}

export function onClipboardWorkshopDetected(
  handler: (payload: ClipboardWorkshopDetectedEvent) => void,
): Promise<UnlistenFn> {
  return safeListen<ClipboardWorkshopDetectedEvent>('clipboard-workshop-detected', handler);
}

export function onModLibraryUpdated(
  handler: (payload: ModLibraryUpdatedEvent) => void,
): Promise<UnlistenFn> {
  return safeListen<ModLibraryUpdatedEvent>('mod-library-updated', handler);
}

// --- Native Dialog & Opener Helpers ---

export async function pickDirectory(title?: string, defaultPath?: string): Promise<string | null> {
  assertTauri();
  const selected = await openDialog({
    directory: true,
    multiple: false,
    title,
    defaultPath: defaultPath || undefined,
  });
  return typeof selected === 'string' ? selected : null;
}

export async function pickImageFile(title?: string, defaultPath?: string): Promise<string | null> {
  assertTauri();
  const selected = await openDialog({
    directory: false,
    multiple: false,
    title,
    defaultPath: defaultPath || undefined,
    filters: [
      { name: 'Images', extensions: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp'] },
    ],
  });
  return typeof selected === 'string' ? selected : null;
}

export function setDataLocation(mode: 'portable' | 'roaming' | 'custom', customPath?: string): Promise<string> {
  return invoke<string>('set_data_location', { mode, customPath: customPath ?? null });
}

export function importThemeBackground(sourcePath: string): Promise<string> {
  return invoke<string>('import_theme_background', { sourcePath });
}

/** Icon files (ico/png) found inside a game folder — the last resort before the initial letter. */
export function listGameIconFiles(gameRoot: string): Promise<string[]> {
  return safeInvoke<string[]>('list_game_icon_files', { gameRoot }, []);
}

export async function openExternalUrl(url: string): Promise<void> {
  if (!isTauriRuntime()) {
    window.open(url, '_blank', 'noopener,noreferrer');
    return;
  }
  await openUrl(url);
}

export async function openDirectoryPath(path: string): Promise<void> {
  assertTauri();
  await openPath(path);
}

export async function revealPathInExplorer(path: string): Promise<void> {
  assertTauri();
  await revealItemInDir(path);
}

// --- Formatting & Error Helpers ---

export function formatErrorMessage(err: unknown): string {
  if (typeof err === 'string') {
    return err;
  }
  if (err && typeof err === 'object') {
    const maybe = err as Partial<AppErrorPayload>;
    if (typeof maybe.message === 'string' && maybe.message.length > 0) {
      return maybe.code ? `[${maybe.code}] ${maybe.message}` : maybe.message;
    }
    if (err instanceof Error) {
      return err.message;
    }
  }
  return 'Unexpected error occurred.';
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return '0 B';
  }
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** exp;
  return `${value >= 100 || exp === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[exp]}`;
}

export function formatSpeed(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) {
    return '0 B/s';
  }
  return `${formatBytes(bps)}/s`;
}

export function formatEta(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) {
    return '--';
  }
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) {
    return `${h}h ${String(m).padStart(2, '0')}m`;
  }
  if (m > 0) {
    return `${m}m ${String(s).padStart(2, '0')}s`;
  }
  return `${s}s`;
}

export function formatUnixTime(timestampSecs: number): string {
  if (!timestampSecs || timestampSecs <= 0) {
    return '--';
  }
  const ms = timestampSecs > 1_000_000_000_000 ? timestampSecs : timestampSecs * 1000;
  return new Date(ms).toLocaleDateString(undefined, {
    year: 'numeric',
    month: 'short',
    day: '2-digit',
  });
}

export function formatLogTime(timestampMs: number): string {
  const ms = timestampMs > 1_000_000_000_000 ? timestampMs : timestampMs * 1000;
  return new Date(ms).toLocaleTimeString(undefined, {
    hour12: false,
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
}
