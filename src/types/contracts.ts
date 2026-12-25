export type Language = 'en' | 'vi' | 'zh';

export type AuthMode = 'anonymous' | 'account';

export type InstallMode = 'copy' | 'move' | 'hardlink' | 'junction';

export type InstallStrategy =
  | 'extract_folder'
  | 'gma_extract'
  | 'vpk_copy'
  | 'paradox_mod'
  | 'single_file'
  | 'arma_at_mod';

export type DownloadStatus =
  | 'queued'
  | 'resolving'
  | 'downloading'
  | 'paused'
  | 'installing'
  | 'completed'
  | 'failed'
  | 'cancelled';

export type DownloadPathKind = 'pending' | 'http_fast_path' | 'steamcmd';

export type AuthPromptType =
  | 'password'
  | 'steam_guard_email'
  | 'steam_guard_totp'
  | 'steam_guard_mobile_confirm';

export type WorkshopSort = 'trend' | 'mostrecent' | 'toprated' | 'mostsubscribed';

export type LogLevel = 'info' | 'warn' | 'error' | 'cmd';

export interface AppInfo {
  version: string;
  isPortable: boolean;
  dataLocation: 'portable' | 'roaming' | 'custom' | string;
  exeDir: string;
  dataDir: string;
  dbPath: string;
  presetsPath: string;
}

export interface AppSettings {
  stagingDir: string;
  steamcmdDir: string;
  effectiveStagingDir: string;
  effectiveSteamcmdDir: string;
  isPortable: boolean;
  dataDir: string;
  concurrency: number;
  language: Language;
  clipboardWatch: boolean;
  authMode: AuthMode;
  steamUsername: string;
  steamWebApiKey: string;
  nexusApiKey: string;
  networkMode: string;
  proxyUrl: string;
  translateEngine: string;
  accentColor: string;
  customBgEnabled: boolean;
  customBgPath: string;
  customBgOpacity: number;
}

export interface UpdateSettingsPayload {
  stagingDir: string;
  steamcmdDir: string;
  concurrency: number;
  language: Language;
  clipboardWatch: boolean;
  authMode: AuthMode;
  steamUsername: string;
  steamWebApiKey: string;
  nexusApiKey: string;
  networkMode: string;
  proxyUrl: string;
  translateEngine: string;
  accentColor: string;
  customBgEnabled: boolean;
  customBgPath: string;
  customBgOpacity: number;
}

export interface SteamCmdStatus {
  installed: boolean;
  exePath: string;
  bootstrapped: boolean;
  activeProcess: boolean;
}

export interface GameProfile {
  id: string;
  appId: number;
  name: string;
  isBuiltin: boolean;
  installStrategy: InstallStrategy;
  modSubpath: string;
  namingTemplate: string;
  installMode: InstallMode;
  extractArchives: boolean;
  extractGma: boolean;
  generateParadoxMod: boolean;
  exeNames: string[];
  fileExtensions: string[];
  notes: string;
  updatedAt: number;
}

export interface AppMapping {
  appId: number;
  gameRoot: string;
  modDir: string;
  profileId: string;
  detectedBy: string;
  updatedAt: number;
}

export interface AppLogEntry {
  timestampMs: number;
  level: 'info' | 'warn' | 'error' | string;
  target: string;
  message: string;
}

export interface GameSearchHit {
  appId: number;
  name: string;
}

export interface WorkshopItemDetails {
  publishedFileId: string;
  appId: number;
  title: string;
  author: string;
  description: string;
  previewUrl: string;
  previewUrls: string[];
  fileUrl: string | null;
  fileSize: number;
  timeUpdated: number;
  subscriptions: number;
  tags: string[];
  children: string[];
  isCollection: boolean;
}

export interface DependencyNode {
  publishedFileId: string;
  title: string;
  appId: number;
  fileSize: number;
  fileUrl: string | null;
  previewUrl: string;
  alreadyInstalled: boolean;
  children: string[];
}

export interface ResolvedWorkshopBatch {
  rootItems: WorkshopItemDetails[];
  allItems: DependencyNode[];
  collectionTitle: string | null;
  warnings: string[];
}

export interface EnqueueItemRequest {
  publishedFileId: string;
  appId: number;
  title: string;
  author: string;
  previewUrl: string;
  fileUrl: string | null;
  fileSize: number;
  timeUpdated: number;
  dependencyOf: string | null;
}

export interface WorkshopBrowseQuery {
  appId: number;
  searchText: string;
  sort: WorkshopSort;
  page: number;
  requiredTag: string | null;
}

export interface WorkshopBrowseResult {
  items: WorkshopItemDetails[];
  page: number;
  hasNextPage: boolean;
  usedApiKey: boolean;
}

export interface DownloadJob {
  jobId: string;
  publishedFileId: string;
  appId: number;
  title: string;
  author: string;
  previewUrl: string;
  fileUrl: string | null;
  fileSize: number;
  bytesDownloaded: number;
  speedBps: number;
  etaSeconds: number | null;
  status: DownloadStatus;
  pathUsed: DownloadPathKind;
  errorMessage: string | null;
  dependencyOf: string | null;
  timeUpdated: number;
  stagedPath: string | null;
  awaitingGameFolder: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface InstalledMod {
  id: string;
  publishedFileId: string;
  appId: number;
  title: string;
  author: string;
  previewUrl: string;
  installedVersion: number;
  localTimeUpdated: number;
  remoteTimeUpdated: number;
  updateAvailable: boolean;
  installPath: string;
  installMode: InstallMode;
  enabled: boolean;
  sizeBytes: number;
  dependencies: string[];
  descriptorPath: string | null;
  installedAt: number;
}

export interface ScanCandidate {
  appId: number | null;
  gameRoot: string;
  suggestedModDir: string;
  matchedProfileId: string | null;
  matchedProfileName: string | null;
  detectedBy: string;
  evidencePath: string;
}

export interface ModUpdateCheckResult {
  appId: number;
  checkedCount: number;
  updatesAvailable: InstalledMod[];
}

export interface ScanInstalledModsResult {
  scannedGames: number;
  discoveredCount: number;
  importedCount: number;
  alreadyTrackedCount: number;
  importedMods: InstalledMod[];
  warnings: string[];
}

export interface ModlistEntry {
  publishedFileId: string;
  title: string;
  enabled: boolean;
}

export interface ModlistExport {
  schemaVersion: number;
  appId: number;
  exportedAt: number;
  mods: ModlistEntry[];
}

export interface ImportModlistResult {
  appId: number;
  totalInList: number;
  enqueuedJobs: DownloadJob[];
  syncedStates: number;
  skippedAlreadyInstalled: number;
  warnings: string[];
}

export interface ImportPresetsResult {
  importedCount: number;
  insertedCount: number;
  updatedCount: number;
  totalProfiles: number;
}

// --- Frontend Event Payloads ---

export interface QueueUpdatedEvent {
  jobs: DownloadJob[];
}

export interface DownloadProgressEvent {
  jobId: string;
  bytesDownloaded: number;
  totalBytes: number;
  speedBps: number;
  etaSeconds: number | null;
  status: DownloadStatus;
  pathUsed: DownloadPathKind;
}

export interface SteamCmdLogEvent {
  timestamp: number;
  level: LogLevel;
  line: string;
}

export interface SteamAuthPromptEvent {
  requestId: string;
  promptType: AuthPromptType;
  username: string;
  message: string;
}

export interface ClipboardWorkshopDetectedEvent {
  rawUrl: string;
  ids: string[];
}

export interface ModLibraryUpdatedEvent {
  appId: number;
}

// --- UI & App Chrome Types ---

export interface AppErrorPayload {
  code: string;
  message: string;
}

export type ActiveTab =
  | 'queue'
  | 'browser'
  | 'sources'
  | 'favorites'
  | 'library'
  | 'mygames'
  | 'games'
  | 'settings';

export type SourceKind = 'steam' | 'thunderstore' | 'github' | 'nexus' | 'local';

export interface SourceItem {
  source: string;
  externalId: string;
  title: string;
  author: string;
  gameName: string;
  summary: string;
  previewUrl: string;
  pageUrl: string;
  downloadUrl: string;
  version: string;
  downloads: number;
  updatedAt: string;
  tags: string[];
}

export interface ThunderstoreCommunity {
  identifier: string;
  name: string;
}

export interface ThunderstoreInstallResult {
  targetDir: string;
  archivePath: string;
  files: number;
  bytes: number;
}

export interface NexusGame {
  domain: string;
  name: string;
}

export interface SteamLibraryGame {
  appId: number;
  name: string;
  libraryPath: string;
  installDir: string;
  workshopDir: string;
  modCount: number;
  hasAcf: boolean;
}

export interface SteamDiscovery {
  steamRoot: string;
  libraries: string[];
  games: SteamLibraryGame[];
}

export interface NetworkProbe {
  target: string;
  url: string;
  ok: boolean;
  status: number;
  elapsedMs: number;
  detail: string;
}

export interface NetworkDiagnostics {
  mode: string;
  proxyUrl: string;
  systemProxy: string;
  localProxyPorts: number[];
  steamHostsOverride: boolean;
  hostsEntries: string[];
  hintCode: string;
  probes: NetworkProbe[];
}

export interface NetworkAutofixEvent {
  attempt: number;
  targetStreak: number;
  streak: number;
  route: string;
  ok: boolean;
  level: string;
  message: string;
}

export interface NetworkAutofixReport {
  success: boolean;
  attempts: number;
  streak: number;
  route: string;
  switched: boolean;
  level: string;
  detail: string;
}

export interface LoaderTemplate {
  id: string;
  name: string;
  modSubpath: string;
  namingTemplate: string;
  extractArchives: boolean;
  installMode: string;
  notes: string;
}

export interface GenericDownloadEvent {
  taskId: string;
  bytesDownloaded: number;
  totalBytes: number;
  speedBps: number;
  etaSeconds: number | null;
  connections: number;
  status: string;
  message: string;
}

export interface GenericDownloadResult {
  taskId: string;
  path: string;
  bytes: number;
  totalBytes: number;
  connections: number;
  ranged: boolean;
  elapsedMs: number;
}

export interface FavoriteEntry {
  id: string;
  source: string;
  externalId: string;
  appId: number;
  gameName: string;
  title: string;
  author: string;
  previewUrl: string;
  pageUrl: string;
  tags: string[];
  note: string;
  remoteTimeUpdated: number;
  createdAt: number;
  updatedAt: number;
}

export interface NewFavoritePayload {
  source: string;
  externalId: string;
  appId?: number;
  gameName?: string;
  title: string;
  author?: string;
  previewUrl?: string;
  pageUrl?: string;
  tags?: string[];
  note?: string;
  remoteTimeUpdated?: number;
}

export interface TelemetryEntry {
  id: string;
  timestamp: number;
  level: LogLevel;
  line: string;
}

export type StatusBadgeValue =
  | DownloadStatus
  | DownloadPathKind
  | 'enabled'
  | 'disabled'
  | 'update_available'
  | 'awaiting_game_folder';

export interface ToastNotification {
  id: string;
  kind: 'info' | 'success' | 'warning' | 'error';
  title: string;
  detail?: string;
}

// --- View Prop Contracts (Implemented by M6 in src/views/*) ---

export interface QueueViewProps {
  jobs: DownloadJob[];
  profiles: GameProfile[];
  appMappings: AppMapping[];
  steamcmdStatus: SteamCmdStatus | null;
  onResolveAndQueue: (rawInput: string) => Promise<void>;
  onPauseJob: (jobId: string) => Promise<void>;
  onResumeJob: (jobId: string) => Promise<void>;
  onCancelJob: (jobId: string) => Promise<void>;
  onRetryJob: (jobId: string) => Promise<void>;
  onClearCompleted: () => Promise<void>;
  onInstallStagedJob: (jobId: string) => Promise<void>;
  onOpenMapGame: (appId: number) => void;
  onEnsureSteamcmd: () => Promise<void>;
  onNotify: (kind: ToastNotification['kind'], title: string, detail?: string) => void;
}

export interface BrowserViewProps {
  profiles: GameProfile[];
  appMappings: AppMapping[];
  installedMods: InstalledMod[];
  /** Set from the games tab: open this appid and search immediately. */
  pendingGame: { appId: number; name: string } | null;
  onPendingGameConsumed: () => void;
  onQueueItem: (item: WorkshopItemDetails) => Promise<void>;
  onOpenCollection: (collectionId: string) => Promise<void>;
  /** Queue only the dependency items confirmed in the dependency picker. */
  onQueueDependencies: (items: EnqueueItemRequest[]) => Promise<void>;
  /** Empty Workshop results: offer the same game on Thunderstore / GitHub instead. */
  onSearchInSources: (gameName: string) => void;
  onNotify: (kind: ToastNotification['kind'], title: string, detail?: string) => void;
}

export interface SourcesViewProps {
  installedMods: InstalledMod[];
  /** Game name pushed from the Workshop tab when no MOD was found there. */
  pendingGameQuery: string | null;
  onPendingGameQueryConsumed: () => void;
  onNotify: (kind: ToastNotification['kind'], title: string, detail?: string) => void;
  onOpenSettings: () => void;
}

export interface LibraryViewProps {
  mods: InstalledMod[];
  profiles: GameProfile[];
  appMappings: AppMapping[];
  onRefreshMods: (appId?: number | null) => Promise<void>;
  onScanInstalledMods: (appId?: number | null) => Promise<ScanInstalledModsResult>;
  onOpenGamesTab: () => void;
  onToggleModEnabled: (modId: string, enabled: boolean) => Promise<void>;
  onUninstallMod: (modId: string) => Promise<void>;
  onCheckUpdates: (appId?: number | null) => Promise<ModUpdateCheckResult[]>;
  onUpdateMod: (mod: InstalledMod) => Promise<void>;
  onUpdateAllMods: (mods: InstalledMod[]) => Promise<void>;
  onExportModlist: (appId: number) => Promise<string>;
  onImportModlist: (jsonStr: string) => Promise<ImportModlistResult>;
  onNotify: (kind: ToastNotification['kind'], title: string, detail?: string) => void;
}

export interface GamesViewProps {
  profiles: GameProfile[];
  appMappings: AppMapping[];
  stagedUnmappedAppIds: number[];
  initialFocusAppId: number | null;
  onClearFocusAppId: () => void;
  onSaveMapping: (mapping: AppMapping) => Promise<void>;
  onDeleteMapping: (appId: number) => Promise<void>;
  onScanExistingMods: (appId: number) => Promise<ScanInstalledModsResult>;
  onOpenProfileEditor: (profile: GameProfile | null) => void;
  onDeleteProfile: (profileId: string) => Promise<void>;
  onExportPresets: () => Promise<string>;
  onImportPresets: (jsonStr: string) => Promise<ImportPresetsResult>;
  onInstallStagedForApp: (appId: number) => Promise<void>;
  /** Jump to the workshop browser with this game preselected and searched. */
  onSearchGameMods: (appId: number, gameName: string) => void;
  onNotify: (kind: ToastNotification['kind'], title: string, detail?: string) => void;
}

export type AppUpdateStatus =
  | 'idle'
  | 'checking'
  | 'up_to_date'
  | 'available'
  | 'downloading'
  | 'installing'
  | 'error';

export interface AppUpdateState {
  status: AppUpdateStatus;
  availableVersion: string | null;
  releaseNotes: string | null;
  releaseDate: string | null;
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
  errorMessage: string | null;
  bannerDismissed: boolean;
}

export interface SettingsViewProps {
  settings: AppSettings | null;
  appInfo: AppInfo | null;
  steamcmdStatus: SteamCmdStatus | null;
  hasActiveDownloads: boolean;
  appUpdate: AppUpdateState;
  onCheckAppUpdate: () => Promise<void>;
  onInstallAppUpdate: () => Promise<void>;
  onUpdateSettings: (payload: UpdateSettingsPayload) => Promise<AppSettings>;
  onEnsureSteamcmd: () => Promise<void>;
  onRefreshSteamcmdStatus: () => Promise<void>;
  onNotify: (kind: ToastNotification['kind'], title: string, detail?: string) => void;
}
