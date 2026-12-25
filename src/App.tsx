import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import { ArrowDownToLine, ClipboardCheck, Loader2, Sparkles, X } from 'lucide-react';
import { SPRING_SMOOTH, SPRING_SNAPPY } from './lib/motion';
import { useApplyAppearance } from './lib/theme';
import { useAppUpdater } from './lib/updater';import { CollectionModal } from './components/CollectionModal';
import { ProfileEditorModal } from './components/ProfileEditorModal';
import { Sidebar } from './components/Sidebar';
import { SteamAuthModal } from './components/SteamAuthModal';
import { TelemetryDrawer } from './components/TelemetryDrawer';
import { LogsDrawer } from './components/LogsDrawer';
import { FavoritesView } from './views/FavoritesView';
import { SourcesView } from './views/SourcesView';
import { TitleBar } from './components/TitleBar';
import { formatTemplate, I18nProvider, useI18n } from './i18n';
import {
  clearCompletedJobs,
  cancelJob,
  checkModUpdates,
  deleteAppMapping,
  deleteGameProfile,
  enqueueWorkshopItems,
  ensureSteamcmdInstalled,
  exportModlistJson,
  exportPresetsJson,
  formatBytes,
  formatErrorMessage,
  getAppInfo,
  getQueue,
  getSettings,
  getSteamcmdStatus,
  importModlistJson,
  importPresetsJson,
  installStagedJob,
  isTauriRuntime,
  logFrontendEvent,
  listAppMappings,
  listGameProfiles,
  listInstalledMods,
  onClipboardWorkshopDetected,
  onDownloadProgress,
  onModLibraryUpdated,
  onQueueUpdated,
  onSteamAuthPrompt,
  onSteamCmdLog,
  parseAndResolveInputs,
  pauseJob,
  resolveCollection,
  resumeJob,
  retryJob,
  saveAppMapping,
  scanInstalledMods,
  submitSteamAuthResponse,
  toggleModEnabled,
  uninstallMod,
  updateSettings,
  upsertGameProfile,
} from './lib/tauri';
import type {
  ActiveTab,
  AppInfo,
  AppMapping,
  AppSettings,
  ClipboardWorkshopDetectedEvent,
  DownloadJob,
  EnqueueItemRequest,
  GameProfile,
  InstalledMod,
  Language,
  SteamAuthPromptEvent,
  SteamCmdStatus,
  TelemetryEntry,
  ToastNotification,
  UpdateSettingsPayload,
  WorkshopItemDetails,
  ResolvedWorkshopBatch,
} from './types/contracts';
import { BrowserView } from './views/BrowserView';
import { GamesView } from './views/GamesView';
import { LibraryView } from './views/LibraryView';
import { MyGamesView } from './views/MyGamesView';
import { QueueView } from './views/QueueView';
import { SettingsView } from './views/SettingsView';

const MAX_TELEMETRY_LINES = 500;

function AppContent({
  onPersistLang,
  onHydrateLang,
  onRegisterLangPersister,
}: {
  onPersistLang: (next: Language) => void;
  onHydrateLang: (loaded: Language) => void;
  onRegisterLangPersister: (fn: (next: Language) => void) => void;
}) {
  const { t } = useI18n();

  const [activeTab, setActiveTab] = useState<ActiveTab>('queue');
  const [settings, setSettings] = useState<AppSettings | null>(null);
  useApplyAppearance(
    settings
      ? {
          accentColor: settings.accentColor,
          customBgEnabled: settings.customBgEnabled,
          customBgPath: settings.customBgPath,
          customBgOpacity: settings.customBgOpacity,
        }
      : null,
  );
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [steamcmdStatus, setSteamcmdStatus] = useState<SteamCmdStatus | null>(null);
  const [jobs, setJobs] = useState<DownloadJob[]>([]);
  const [profiles, setProfiles] = useState<GameProfile[]>([]);
  const [appMappings, setAppMappings] = useState<AppMapping[]>([]);
  const [installedMods, setInstalledMods] = useState<InstalledMod[]>([]);

  const [telemetryLogs, setTelemetryLogs] = useState<TelemetryEntry[]>([]);
  const [telemetryExpanded, setTelemetryExpanded] = useState(false);

  const [authPrompt, setAuthPrompt] = useState<SteamAuthPromptEvent | null>(null);
  const [collectionBatch, setCollectionBatch] = useState<ResolvedWorkshopBatch | null>(null);
  const [profileEditorOpen, setProfileEditorOpen] = useState(false);
  const [editingProfile, setEditingProfile] = useState<GameProfile | null>(null);
  const [clipboardAlert, setClipboardAlert] = useState<ClipboardWorkshopDetectedEvent | null>(null);
  const [focusGameAppId, setFocusGameAppId] = useState<number | null>(null);
  // Set from the games tab so the workshop browser opens that game and searches it.
  const [browserGameRequest, setBrowserGameRequest] = useState<{
    appId: number;
    name: string;
  } | null>(null);
  // Set from the workshop tab when that game has no workshop MODs.
  const [sourcesGameQuery, setSourcesGameQuery] = useState<string | null>(null);
  const [toasts, setToasts] = useState<ToastNotification[]>([]);
  const [logsOpen, setLogsOpen] = useState(false);
  const {
    state: appUpdate,
    checkForUpdate: checkAppUpdateRaw,
    installUpdate: installAppUpdateRaw,
    dismissBanner: dismissAppUpdateBanner,
  } = useAppUpdater();

  const toastTimersRef = useRef<Map<string, number>>(new Map());
  const seqRef = useRef(0);

  // Forward renderer-side failures into the runtime log so they are visible to the user.
  useEffect(() => {
    const handleError = (event: ErrorEvent) => {
      logFrontendEvent('error', `${event.message} @ ${event.filename}:${event.lineno}`);
    };
    const handleRejection = (event: PromiseRejectionEvent) => {
      const reason =
        event.reason instanceof Error ? event.reason.message : String(event.reason ?? 'unknown');
      logFrontendEvent('error', `unhandled rejection: ${reason}`);
    };
    window.addEventListener('error', handleError);
    window.addEventListener('unhandledrejection', handleRejection);
    return () => {
      window.removeEventListener('error', handleError);
      window.removeEventListener('unhandledrejection', handleRejection);
    };
  }, []);
  const startupScanCheckedRef = useRef(false);
  const startupUpdateCheckedRef = useRef(false);
  const tRef = useRef(t);
  tRef.current = t;
  const tabPaneRefs = useRef<Partial<Record<ActiveTab, HTMLDivElement | null>>>({});
  const tabScrollTopsRef = useRef<Record<ActiveTab, number>>({
    queue: 0,
    browser: 0,
    sources: 0,
    favorites: 0,
    library: 0,
    mygames: 0,
    games: 0,
    settings: 0,
  });

  const switchTab = useCallback((nextTab: ActiveTab) => {
    setActiveTab((prevTab) => {
      if (prevTab !== nextTab) {
        const prevEl = tabPaneRefs.current[prevTab];
        if (prevEl) {
          tabScrollTopsRef.current[prevTab] = prevEl.scrollTop;
        }
      }
      return nextTab;
    });
  }, []);

  useEffect(() => {
    const targetScroll = tabScrollTopsRef.current[activeTab] ?? 0;
    const rafId = window.requestAnimationFrame(() => {
      const el = tabPaneRefs.current[activeTab];
      if (el) {
        el.scrollTop = targetScroll;
      }
    });
    return () => window.cancelAnimationFrame(rafId);
  }, [activeTab]);

  const nextId = () => {
    seqRef.current += 1;
    return `${Date.now()}-${seqRef.current}`;
  };

  const dismissToast = useCallback((id: string) => {
    const timer = toastTimersRef.current.get(id);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      toastTimersRef.current.delete(id);
    }
    setToasts((prev) => prev.filter((item) => item.id !== id));
  }, []);

  const notify = useCallback(
    (kind: ToastNotification['kind'], title: string, detail?: string) => {
      const id = nextId();
      setToasts((prev) => [...prev.slice(-4), { id, kind, title, detail }]);
      const timer = window.setTimeout(() => {
        dismissToast(id);
      }, 4500);
      toastTimersRef.current.set(id, timer);
    },
    [dismissToast],
  );

  useEffect(() => {
    return () => {
      for (const timer of toastTimersRef.current.values()) {
        window.clearTimeout(timer);
      }
      toastTimersRef.current.clear();
    };
  }, []);

  const refreshInstalledMods = useCallback(async (appId: number | null = null) => {
    const list = await listInstalledMods(appId);
    setInstalledMods(list);
  }, []);

  const refreshSteamcmdStatus = useCallback(async () => {
    if (!isTauriRuntime()) return;
    const status = await getSteamcmdStatus();
    setSteamcmdStatus(status);
  }, []);

  // Bootstrap initial application state
  useEffect(() => {
    if (!isTauriRuntime()) {
      return;
    }

    let cancelled = false;

    const loadInitial = async () => {
      const [
        settingsRes,
        infoRes,
        steamcmdRes,
        queueRes,
        profilesRes,
        mappingsRes,
        modsRes,
      ] = await Promise.allSettled([
        getSettings(),
        getAppInfo(),
        getSteamcmdStatus(),
        getQueue(),
        listGameProfiles(),
        listAppMappings(),
        listInstalledMods(null),
      ]);

      if (cancelled) return;

      if (settingsRes.status === 'fulfilled') {
        setSettings(settingsRes.value);
        onHydrateLang(settingsRes.value.language);
      }
      if (infoRes.status === 'fulfilled') {
        setAppInfo(infoRes.value);
      }
      if (steamcmdRes.status === 'fulfilled') {
        setSteamcmdStatus(steamcmdRes.value);
      }
      if (queueRes.status === 'fulfilled') {
        setJobs(queueRes.value);
      }
      if (profilesRes.status === 'fulfilled') {
        setProfiles(profilesRes.value);
      }
      const loadedMappings = mappingsRes.status === 'fulfilled' ? mappingsRes.value : [];
      const loadedMods = modsRes.status === 'fulfilled' ? modsRes.value : [];

      if (mappingsRes.status === 'fulfilled') {
        setAppMappings(loadedMappings);
      }
      if (modsRes.status === 'fulfilled') {
        setInstalledMods(loadedMods);
      }

      // Auto-discover any pre-existing mods inside mapped game folders, then check Workshop updates
      void (async () => {
        let totalModsCount = loadedMods.length;

        if (loadedMappings.length > 0 && !startupScanCheckedRef.current) {
          startupScanCheckedRef.current = true;
          try {
            const scanRes = await scanInstalledMods(null);
            if (cancelled) return;
            if (scanRes.importedCount > 0) {
              const refreshedAfterScan = await listInstalledMods(null);
              if (cancelled) return;
              setInstalledMods(refreshedAfterScan);
              totalModsCount = refreshedAfterScan.length;
              notify(
                'success',
                formatTemplate(tRef.current.library.scanImportedToast, {
                  imported: scanRes.importedCount,
                  tracked: scanRes.alreadyTrackedCount,
                }),
              );
            }
          } catch {
            // Fail silently on startup scan if a mapped directory is temporarily offline
          }
        }

        if (totalModsCount > 0 && !startupUpdateCheckedRef.current) {
          startupUpdateCheckedRef.current = true;
          try {
            const results = await checkModUpdates(null);
            if (cancelled) return;
            const totalUpdates = results.reduce((sum, r) => sum + r.updatesAvailable.length, 0);
            const refreshed = await listInstalledMods(null);
            if (cancelled) return;
            setInstalledMods(refreshed);
            if (totalUpdates > 0) {
              notify('info', formatTemplate(tRef.current.library.updatesFound, { count: totalUpdates }));
            }
          } catch {
            // Fail silently on startup if offline or Steam API unavailable
          }
        }
      })();
    };

    loadInitial().catch((err) => {
      if (!cancelled) {
        notify('error', tRef.current.toasts.errorPrefix, formatErrorMessage(err));
      }
    });

    return () => {
      cancelled = true;
    };
  }, [onHydrateLang, notify]);

  // Silent GitHub Releases app auto-update check once after launch
  useEffect(() => {
    if (!isTauriRuntime()) return;
    const timer = window.setTimeout(() => {
      void checkAppUpdateRaw(true);
    }, 2500);
    return () => window.clearTimeout(timer);
  }, [checkAppUpdateRaw]);

  const handleCheckAppUpdate = useCallback(async () => {
    const res = await checkAppUpdateRaw(false);
    if (res.found && res.version) {
      notify(
        'info',
        formatTemplate(tRef.current.settings.appUpdateBannerTitle, { version: res.version }),
      );
    } else if (!res.error) {
      notify('success', tRef.current.settings.appUpdateNoneToast);
    }
  }, [checkAppUpdateRaw, notify]);

  const handleInstallAppUpdate = useCallback(async () => {
    const res = await installAppUpdateRaw();
    if (!res.ok && res.error) {
      notify('error', tRef.current.toasts.errorPrefix, res.error);
    }
  }, [installAppUpdateRaw, notify]);

  // Subscribe to all 6 backend Tauri events
  useEffect(() => {
    if (!isTauriRuntime()) {
      return;
    }

    let disposed = false;
    const unlisteners: Array<() => void> = [];

    const subscribe = async () => {
      const subs = await Promise.all([
        onQueueUpdated((payload) => {
          setJobs(payload.jobs);
          getSteamcmdStatus()
            .then((status) => {
              if (!disposed) setSteamcmdStatus(status);
            })
            .catch(() => {});
        }),
        onDownloadProgress((payload) => {
          setJobs((prev) =>
            prev.map((job) =>
              job.jobId === payload.jobId
                ? {
                    ...job,
                    bytesDownloaded: payload.bytesDownloaded,
                    fileSize: payload.totalBytes > 0 ? payload.totalBytes : job.fileSize,
                    speedBps: payload.speedBps,
                    etaSeconds: payload.etaSeconds,
                    status: payload.status,
                    pathUsed: payload.pathUsed,
                  }
                : job,
            ),
          );
        }),
        onSteamCmdLog((payload) => {
          const entry: TelemetryEntry = {
            id: nextId(),
            timestamp: payload.timestamp,
            level: payload.level,
            line: payload.line,
          };
          setTelemetryLogs((prev) => {
            const next = [...prev, entry];
            return next.length > MAX_TELEMETRY_LINES
              ? next.slice(next.length - MAX_TELEMETRY_LINES)
              : next;
          });
        }),
        onSteamAuthPrompt((payload) => {
          setAuthPrompt(payload);
        }),
        onClipboardWorkshopDetected((payload) => {
          setClipboardAlert(payload);
        }),
        onModLibraryUpdated(() => {
          listInstalledMods(null)
            .then((list) => {
              if (!disposed) setInstalledMods(list);
            })
            .catch(() => {});
        }),
      ]);

      if (disposed) {
        subs.forEach((fn) => fn());
      } else {
        unlisteners.push(...subs);
      }
    };

    subscribe().catch(() => {});

    return () => {
      disposed = true;
      unlisteners.forEach((fn) => fn());
    };
  }, []);

  // Keep AppContent settings synced when language is switched via TitleBar or SettingsView
  const settingsRef = useRef<AppSettings | null>(null);
  settingsRef.current = settings;

  const persistLangChange = useCallback(
    async (nextLang: Language) => {
      onPersistLang(nextLang);
      const current = settingsRef.current;
      if (!current) return;
      const optimistic: AppSettings = { ...current, language: nextLang };
      setSettings(optimistic);
      if (!isTauriRuntime()) return;
      try {
        const updated = await updateSettings({
          stagingDir: current.stagingDir,
          steamcmdDir: current.steamcmdDir,
          concurrency: current.concurrency,
          language: nextLang,
          clipboardWatch: current.clipboardWatch,
          authMode: current.authMode,
          steamUsername: current.steamUsername,
          steamWebApiKey: current.steamWebApiKey,
          nexusApiKey: current.nexusApiKey,
          networkMode: current.networkMode,
          proxyUrl: current.proxyUrl,
          translateEngine: current.translateEngine,
          accentColor: current.accentColor,
          customBgEnabled: current.customBgEnabled,
          customBgPath: current.customBgPath,
          customBgOpacity: current.customBgOpacity,
        });
        setSettings(updated);
      } catch (err) {
        notify('error', t.toasts.errorPrefix, formatErrorMessage(err));
      }
    },
    [onPersistLang, notify, t.toasts.errorPrefix],
  );

  useEffect(() => {
    onRegisterLangPersister(persistLangChange);
  }, [onRegisterLangPersister, persistLangChange]);

  // Derived counters
  const activeJobsCount = useMemo(
    () =>
      jobs.filter(
        (j) =>
          j.status === 'queued' ||
          j.status === 'resolving' ||
          j.status === 'downloading' ||
          j.status === 'installing',
      ).length,
    [jobs],
  );

  const hasActiveDownloads = useMemo(
    () =>
      jobs.some(
        (j) =>
          j.status === 'resolving' || j.status === 'downloading' || j.status === 'installing',
      ),
    [jobs],
  );

  const updatesAvailableCount = useMemo(
    () => installedMods.filter((m) => m.updateAvailable).length,
    [installedMods],
  );

  const stagedUnmappedAppIds = useMemo(() => {
    const mappedSet = new Set(appMappings.map((m) => m.appId));
    const appIds = new Set<number>();
    for (const job of jobs) {
      if (job.status === 'completed' && job.awaitingGameFolder && !mappedSet.has(job.appId)) {
        appIds.add(job.appId);
      }
    }
    return Array.from(appIds);
  }, [jobs, appMappings]);

  // --- Shared Action Handlers ---

  const enqueueRequests = useCallback(
    async (items: EnqueueItemRequest[]) => {
      const added = await enqueueWorkshopItems(items);
      const latestQueue = await getQueue();
      setJobs(latestQueue);
      notify('success', formatTemplate(t.toasts.queuedCount, { count: added.length }));
    },
    [notify, t.toasts.queuedCount],
  );

  const handleResolveAndQueue = useCallback(
    async (rawInput: string) => {
      const batch = await parseAndResolveInputs(rawInput);
      const isSingleDirect =
        batch.rootItems.length === 1 &&
        batch.allItems.length === 1 &&
        !batch.rootItems[0].isCollection &&
        batch.warnings.length === 0;

      if (isSingleDirect) {
        const item = batch.rootItems[0];
        await enqueueRequests([
          {
            publishedFileId: item.publishedFileId,
            appId: item.appId,
            title: item.title,
            author: item.author,
            previewUrl: item.previewUrl,
            fileUrl: item.fileUrl,
            fileSize: item.fileSize,
            timeUpdated: item.timeUpdated,
            dependencyOf: null,
          },
        ]);
      } else {
        setCollectionBatch(batch);
      }
    },
    [enqueueRequests],
  );

  const handleQueueBrowserItem = useCallback(
    async (item: WorkshopItemDetails) => {
      if (item.isCollection) {
        const batch = await resolveCollection(item.publishedFileId);
        setCollectionBatch(batch);
        return;
      }
      await handleResolveAndQueue(item.publishedFileId);
    },
    [handleResolveAndQueue],
  );

  const handleOpenCollection = useCallback(async (collectionId: string) => {
    const batch = await resolveCollection(collectionId);
    setCollectionBatch(batch);
  }, []);

  // Dependency picker: queue exactly the items the user kept checked.
  const handleQueueDependencies = useCallback(
    async (items: EnqueueItemRequest[]) => {
      if (items.length === 0) return;
      await enqueueRequests(items);
    },
    [enqueueRequests],
  );

  const handleConfirmCollectionQueue = useCallback(
    async (items: EnqueueItemRequest[]) => {
      try {
        await enqueueRequests(items);
        setCollectionBatch(null);
        switchTab('queue');
      } catch (err) {
        notify('error', t.toasts.errorPrefix, formatErrorMessage(err));
      }
    },
    [enqueueRequests, notify, switchTab, t.toasts.errorPrefix],
  );

  const handlePauseJob = useCallback(async (jobId: string) => {
    const updated = await pauseJob(jobId);
    setJobs((prev) => prev.map((j) => (j.jobId === jobId ? updated : j)));
  }, []);

  const handleResumeJob = useCallback(async (jobId: string) => {
    const updated = await resumeJob(jobId);
    setJobs((prev) => prev.map((j) => (j.jobId === jobId ? updated : j)));
  }, []);

  const handleCancelJob = useCallback(async (jobId: string) => {
    const updated = await cancelJob(jobId);
    setJobs((prev) => prev.map((j) => (j.jobId === jobId ? updated : j)));
  }, []);

  const handleRetryJob = useCallback(async (jobId: string) => {
    const updated = await retryJob(jobId);
    setJobs((prev) => prev.map((j) => (j.jobId === jobId ? updated : j)));
  }, []);

  const handleClearCompleted = useCallback(async () => {
    await clearCompletedJobs();
    const latest = await getQueue();
    setJobs(latest);
  }, []);

  const handleInstallStagedJob = useCallback(
    async (jobId: string) => {
      const installed = await installStagedJob(jobId);
      const [latestQueue, latestMods] = await Promise.all([
        getQueue(),
        listInstalledMods(null),
      ]);
      setJobs(latestQueue);
      setInstalledMods(latestMods);
      notify('success', formatTemplate(t.toasts.stagedInstalled, { title: installed.title }));
    },
    [notify, t.toasts.stagedInstalled],
  );

  const handleInstallStagedForApp = useCallback(
    async (appId: number) => {
      const pending = jobs.filter(
        (j) => j.status === 'completed' && j.awaitingGameFolder && j.appId === appId,
      );
      for (const job of pending) {
        const installed = await installStagedJob(job.jobId);
        notify('success', formatTemplate(t.toasts.stagedInstalled, { title: installed.title }));
      }
      const [latestQueue, latestMods] = await Promise.all([
        getQueue(),
        listInstalledMods(null),
      ]);
      setJobs(latestQueue);
      setInstalledMods(latestMods);
    },
    [jobs, notify, t.toasts.stagedInstalled],
  );

  const handleEnsureSteamcmd = useCallback(async () => {
    setTelemetryExpanded(true);
    const status = await ensureSteamcmdInstalled();
    setSteamcmdStatus(status);
    notify('success', t.toasts.steamcmdReady);
  }, [notify, t.toasts.steamcmdReady]);

  const handleToggleModEnabled = useCallback(async (modId: string, enabled: boolean) => {
    const updated = await toggleModEnabled(modId, enabled);
    setInstalledMods((prev) => prev.map((m) => (m.id === modId ? updated : m)));
  }, []);

  const handleUninstallMod = useCallback(
    async (modId: string) => {
      const freedBytes = await uninstallMod(modId);
      setInstalledMods((prev) => prev.filter((m) => m.id !== modId));
      notify(
        'info',
        formatTemplate(t.toasts.modUninstalled, { size: formatBytes(freedBytes) }),
      );
    },
    [notify, t.toasts.modUninstalled],
  );

  const handleCheckUpdates = useCallback(async (appId: number | null = null) => {
    const results = await checkModUpdates(appId);
    const latestMods = await listInstalledMods(null);
    setInstalledMods(latestMods);
    return results;
  }, []);

  const handleScanInstalledMods = useCallback(async (appId: number | null = null) => {
    const result = await scanInstalledMods(appId);
    if (result.importedCount > 0) {
      const latestMods = await listInstalledMods(null);
      setInstalledMods(latestMods);
    }
    return result;
  }, []);

  const handleUpdateMod = useCallback(
    async (mod: InstalledMod) => {
      await handleResolveAndQueue(mod.publishedFileId);
    },
    [handleResolveAndQueue],
  );

  const handleUpdateAllMods = useCallback(
    async (modsToUpdate: InstalledMod[]) => {
      if (modsToUpdate.length === 0) return;
      const requests: EnqueueItemRequest[] = modsToUpdate.map((mod) => ({
        publishedFileId: mod.publishedFileId,
        appId: mod.appId,
        title: mod.title,
        author: mod.author,
        previewUrl: mod.previewUrl,
        fileUrl: null,
        fileSize: mod.sizeBytes,
        timeUpdated: 0,
        dependencyOf: null,
      }));
      await enqueueRequests(requests);
      switchTab('queue');
    },
    [enqueueRequests, switchTab],
  );

  const handleImportModlist = useCallback(
    async (jsonStr: string) => {
      const result = await importModlistJson(jsonStr);
      const [latestQueue, latestMods] = await Promise.all([
        getQueue(),
        listInstalledMods(null),
      ]);
      setJobs(latestQueue);
      setInstalledMods(latestMods);
      return result;
    },
    [],
  );

  const handleSaveMapping = useCallback(async (mapping: AppMapping) => {
    const saved = await saveAppMapping(mapping);
    setAppMappings((prev) => {
      const exists = prev.some((m) => m.appId === saved.appId);
      return exists ? prev.map((m) => (m.appId === saved.appId ? saved : m)) : [...prev, saved];
    });
  }, []);

  const handleDeleteMapping = useCallback(async (appId: number) => {
    await deleteAppMapping(appId);
    setAppMappings((prev) => prev.filter((m) => m.appId !== appId));
  }, []);

  const handleSaveProfile = useCallback(
    async (profile: GameProfile) => {
      const saved = await upsertGameProfile(profile);
      setProfiles((prev) => {
        const exists = prev.some((p) => p.id === saved.id);
        return exists ? prev.map((p) => (p.id === saved.id ? saved : p)) : [...prev, saved];
      });
      notify('success', formatTemplate(t.toasts.profileSaved, { name: saved.name }));
    },
    [notify, t.toasts.profileSaved],
  );

  const handleDeleteProfile = useCallback(
    async (profileId: string) => {
      await deleteGameProfile(profileId);
      setProfiles((prev) => prev.filter((p) => p.id !== profileId));
      notify('info', t.toasts.profileDeleted);
    },
    [notify, t.toasts.profileDeleted],
  );

  const handleImportPresets = useCallback(async (jsonStr: string) => {
    const result = await importPresetsJson(jsonStr);
    const latest = await listGameProfiles();
    setProfiles(latest);
    return result;
  }, []);

  const handleUpdateSettings = useCallback(
    async (payload: UpdateSettingsPayload) => {
      const updated = await updateSettings(payload);
      setSettings(updated);
      onHydrateLang(updated.language);
      const status = await getSteamcmdStatus();
      setSteamcmdStatus(status);
      return updated;
    },
    [onHydrateLang],
  );

  const handleAuthSubmit = useCallback(
    async (requestId: string, secret: string) => {
      try {
        await submitSteamAuthResponse(requestId, secret);
        setAuthPrompt(null);
        notify('info', t.toasts.authSubmitted);
      } catch (err) {
        notify('error', t.toasts.errorPrefix, formatErrorMessage(err));
      }
    },
    [notify, t.toasts.authSubmitted, t.toasts.errorPrefix],
  );

  const handleAuthCancel = useCallback(
    async (requestId: string) => {
      try {
        await submitSteamAuthResponse(requestId, null);
        setAuthPrompt(null);
        notify('warning', t.toasts.authCancelled);
      } catch (err) {
        setAuthPrompt(null);
        notify('error', t.toasts.errorPrefix, formatErrorMessage(err));
      }
    },
    [notify, t.toasts.authCancelled, t.toasts.errorPrefix],
  );

  const handleClipboardResolve = async () => {
    if (!clipboardAlert) return;
    const raw = clipboardAlert.rawUrl;
    setClipboardAlert(null);
    try {
      await handleResolveAndQueue(raw);
      switchTab('queue');
    } catch (err) {
      notify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  return (
    <div className="app-shell">
      <TitleBar
        isPortable={appInfo?.isPortable ?? settings?.isPortable ?? false}
        authMode={settings?.authMode ?? 'anonymous'}
        steamUsername={settings?.steamUsername ?? ''}
      />

      <div className="app-body">
        <Sidebar
          activeTab={activeTab}
          onSelectTab={switchTab}
          activeJobsCount={activeJobsCount}
          installedModsCount={installedMods.length}
          updatesAvailableCount={updatesAvailableCount}
          unmappedCount={stagedUnmappedAppIds.length}
          steamcmdStatus={steamcmdStatus}
          authMode={settings?.authMode ?? 'anonymous'}
          steamUsername={settings?.steamUsername ?? ''}
          onOpenLogs={() => setLogsOpen(true)}
        />

        <div className="workspace-column">
          <AnimatePresence>
            {!appUpdate.bannerDismissed &&
              (appUpdate.status === 'available' ||
                appUpdate.status === 'downloading' ||
                appUpdate.status === 'installing') && (
                <motion.div
                  className="clipboard-banner"
                  role="status"
                  initial={{ opacity: 0, y: -12 }}
                  animate={{ opacity: 1, y: 0 }}
                  exit={{ opacity: 0, y: -12 }}
                  transition={SPRING_SNAPPY}
                >
                  <div className="clipboard-banner-left" style={{ flex: 1 }}>
                    <Sparkles size={15} style={{ color: 'var(--accent-steel)', flexShrink: 0 }} />
                    <span style={{ fontWeight: 600 }}>
                      {appUpdate.status === 'downloading'
                        ? formatTemplate(t.settings.appUpdateDownloading, { percent: appUpdate.percent })
                        : appUpdate.status === 'installing'
                          ? t.settings.appUpdateInstalling
                          : formatTemplate(t.settings.appUpdateBannerTitle, {
                              version: appUpdate.availableVersion ?? '',
                            })}
                    </span>
                    {appUpdate.status === 'downloading' && (
                      <div style={{ width: 160 }}>
                        <div className="progress-track">
                          <div className="progress-fill active" style={{ width: `${appUpdate.percent}%` }} />
                        </div>
                      </div>
                    )}
                  </div>

                  <div className="clipboard-banner-actions">
                    {appUpdate.status === 'available' && (
                      <button
                        type="button"
                        className="btn btn-xs btn-primary"
                        onClick={() => {
                          void handleInstallAppUpdate();
                        }}
                      >
                        <ArrowDownToLine size={12} />
                        <span>{t.settings.appUpdateInstallBtn}</span>
                      </button>
                    )}
                    {(appUpdate.status === 'downloading' || appUpdate.status === 'installing') && (
                      <Loader2 size={14} className="spin" style={{ color: 'var(--accent-steel)' }} />
                    )}
                    {appUpdate.status === 'available' && (
                      <button
                        type="button"
                        className="btn btn-xs btn-ghost"
                        onClick={dismissAppUpdateBanner}
                      >
                        {t.clipboard.dismiss}
                      </button>
                    )}
                  </div>
                </motion.div>
              )}
          </AnimatePresence>

          <AnimatePresence>
            {clipboardAlert && (
              <motion.div
                className="clipboard-banner"
                role="status"
                initial={{ opacity: 0, y: -12 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -12 }}
                transition={SPRING_SNAPPY}
              >
                <div className="clipboard-banner-left">
                  <ClipboardCheck size={15} style={{ color: 'var(--accent-steel)', flexShrink: 0 }} />
                  <span style={{ fontWeight: 600 }}>{t.clipboard.detectedTitle}</span>
                  <span className="badge badge-accent font-mono">
                    {formatTemplate(t.clipboard.itemsCount, { count: clipboardAlert.ids.length })}
                  </span>
                  <span className="font-mono text-secondary truncate" style={{ maxWidth: 360 }}>
                    {clipboardAlert.rawUrl}
                  </span>
                </div>

                <div className="clipboard-banner-actions">
                  <button
                    type="button"
                    className="btn btn-xs btn-primary"
                    onClick={handleClipboardResolve}
                  >
                    {t.clipboard.resolveAndQueue}
                  </button>
                  <button
                    type="button"
                    className="btn btn-xs btn-ghost"
                    onClick={() => setClipboardAlert(null)}
                  >
                    {t.clipboard.dismiss}
                  </button>
                </div>
              </motion.div>
            )}
          </AnimatePresence>

          <main className="workspace-main">
            <div
              ref={(el) => {
                tabPaneRefs.current.queue = el;
              }}
              className={`tab-pane ${activeTab === 'queue' ? 'active' : ''}`}
              aria-hidden={activeTab !== 'queue'}
            >
              <QueueView
                jobs={jobs}
                profiles={profiles}
                appMappings={appMappings}
                steamcmdStatus={steamcmdStatus}
                onResolveAndQueue={handleResolveAndQueue}
                onPauseJob={handlePauseJob}
                onResumeJob={handleResumeJob}
                onCancelJob={handleCancelJob}
                onRetryJob={handleRetryJob}
                onClearCompleted={handleClearCompleted}
                onInstallStagedJob={handleInstallStagedJob}
                onOpenMapGame={(appId: number) => {
                  setFocusGameAppId(appId);
                  switchTab('games');
                }}
                onEnsureSteamcmd={handleEnsureSteamcmd}
                onNotify={notify}
              />
            </div>

            <div
              ref={(el) => {
                tabPaneRefs.current.browser = el;
              }}
              className={`tab-pane ${activeTab === 'browser' ? 'active' : ''}`}
              aria-hidden={activeTab !== 'browser'}
            >
              <BrowserView
                profiles={profiles}
                appMappings={appMappings}
                installedMods={installedMods}
                pendingGame={browserGameRequest}
                onPendingGameConsumed={() => setBrowserGameRequest(null)}
                onQueueItem={handleQueueBrowserItem}
                onOpenCollection={handleOpenCollection}
                onQueueDependencies={handleQueueDependencies}
                onSearchInSources={(gameName) => {
                  setSourcesGameQuery(gameName);
                  switchTab('sources');
                }}
                onNotify={notify}
              />
            </div>

            <div
              ref={(el) => {
                tabPaneRefs.current.library = el;
              }}
              className={`tab-pane ${activeTab === 'library' ? 'active' : ''}`}
              aria-hidden={activeTab !== 'library'}
            >
              <LibraryView
                mods={installedMods}
                profiles={profiles}
                appMappings={appMappings}
                onRefreshMods={refreshInstalledMods}
                onScanInstalledMods={handleScanInstalledMods}
                onOpenGamesTab={() => switchTab('games')}
                onToggleModEnabled={handleToggleModEnabled}
                onUninstallMod={handleUninstallMod}
                onCheckUpdates={handleCheckUpdates}
                onUpdateMod={handleUpdateMod}
                onUpdateAllMods={handleUpdateAllMods}
                onExportModlist={exportModlistJson}
                onImportModlist={handleImportModlist}
                onNotify={notify}
              />
            </div>

            <div
              ref={(el) => {
                tabPaneRefs.current.mygames = el;
              }}
              className={`tab-pane ${activeTab === 'mygames' ? 'active' : ''}`}
              aria-hidden={activeTab !== 'mygames'}
            >
              <MyGamesView
                appMappings={appMappings}
                profiles={profiles}
                installedMods={installedMods}
                onSearchGameMods={(appId, gameName) => {
                  setBrowserGameRequest({ appId, name: gameName });
                  switchTab('browser');
                }}
                onScanMods={handleScanInstalledMods}
                onDeleteMapping={handleDeleteMapping}
                onNotify={notify}
              />
            </div>

            <div
              ref={(el) => {
                tabPaneRefs.current.sources = el;
              }}
              className={`tab-pane ${activeTab === 'sources' ? 'active' : ''}`}
              aria-hidden={activeTab !== 'sources'}
            >
              <SourcesView
                onNotify={notify}
                onOpenSettings={() => switchTab('settings')}
                installedMods={installedMods}
                pendingGameQuery={sourcesGameQuery}
                onPendingGameQueryConsumed={() => setSourcesGameQuery(null)}
              />
            </div>

            <div
              ref={(el) => {
                tabPaneRefs.current.favorites = el;
              }}
              className={`tab-pane ${activeTab === 'favorites' ? 'active' : ''}`}
              aria-hidden={activeTab !== 'favorites'}
            >
              <FavoritesView
                onNotify={notify}
                active={activeTab === 'favorites'}
              />
            </div>

            <div
              ref={(el) => {
                tabPaneRefs.current.games = el;
              }}
              className={`tab-pane ${activeTab === 'games' ? 'active' : ''}`}
              aria-hidden={activeTab !== 'games'}
            >
              <GamesView
                profiles={profiles}
                appMappings={appMappings}
                stagedUnmappedAppIds={stagedUnmappedAppIds}
                initialFocusAppId={focusGameAppId}
                onClearFocusAppId={() => setFocusGameAppId(null)}
                onSaveMapping={handleSaveMapping}
                onDeleteMapping={handleDeleteMapping}
                onScanExistingMods={handleScanInstalledMods}
                onOpenProfileEditor={(profile: GameProfile | null) => {
                  setEditingProfile(profile);
                  setProfileEditorOpen(true);
                }}
                onDeleteProfile={handleDeleteProfile}
                onExportPresets={exportPresetsJson}
                onImportPresets={handleImportPresets}
                onInstallStagedForApp={handleInstallStagedForApp}
                onSearchGameMods={(appId, gameName) => {
                  setBrowserGameRequest({ appId, name: gameName });
                  switchTab('browser');
                }}
                onNotify={notify}
              />
            </div>

            <div
              ref={(el) => {
                tabPaneRefs.current.settings = el;
              }}
              className={`tab-pane ${activeTab === 'settings' ? 'active' : ''}`}
              aria-hidden={activeTab !== 'settings'}
            >
              <SettingsView
                settings={settings}
                appInfo={appInfo}
                steamcmdStatus={steamcmdStatus}
                hasActiveDownloads={hasActiveDownloads}
                appUpdate={appUpdate}
                onCheckAppUpdate={handleCheckAppUpdate}
                onInstallAppUpdate={handleInstallAppUpdate}
                onUpdateSettings={handleUpdateSettings}
                onEnsureSteamcmd={handleEnsureSteamcmd}
                onRefreshSteamcmdStatus={refreshSteamcmdStatus}
                onNotify={notify}
              />
            </div>
          </main>

          <TelemetryDrawer
            entries={telemetryLogs}
            expanded={telemetryExpanded}
            onToggleExpanded={() => setTelemetryExpanded((prev) => !prev)}
            onClear={() => setTelemetryLogs([])}
          />
        </div>
      </div>

      <SteamAuthModal
        prompt={authPrompt}
        onSubmit={handleAuthSubmit}
        onCancel={handleAuthCancel}
      />

      <CollectionModal
        batch={collectionBatch}
        onClose={() => setCollectionBatch(null)}
        onConfirmQueue={handleConfirmCollectionQueue}
      />

      <ProfileEditorModal
        open={profileEditorOpen}
        profile={editingProfile}
        onClose={() => {
          setProfileEditorOpen(false);
          setEditingProfile(null);
        }}
        onSave={handleSaveProfile}
      />

      <LogsDrawer
        open={logsOpen}
        onClose={() => setLogsOpen(false)}
        onNotify={(kind, title, detail) => notify(kind, title, detail)}
      />

      <div className="toast-stack" aria-live="polite">
        <AnimatePresence mode="popLayout">
          {toasts.map((toast) => (
            <motion.div
              key={toast.id}
              layout
              initial={{ opacity: 0, x: 24, scale: 0.94 }}
              animate={{ opacity: 1, x: 0, scale: 1 }}
              exit={{ opacity: 0, x: 28, scale: 0.94 }}
              transition={SPRING_SMOOTH}
              className={`toast-item ${toast.kind}`}
            >
              <div style={{ minWidth: 0 }}>
                <div style={{ fontWeight: 600, color: 'var(--text-primary)' }}>{toast.title}</div>
                {toast.detail && (
                  <div
                    className="text-secondary"
                    style={{ fontSize: 12, marginTop: 2, wordBreak: 'break-word' }}
                  >
                    {toast.detail}
                  </div>
                )}
              </div>
              <button
                type="button"
                className="btn btn-xs btn-ghost"
                onClick={() => dismissToast(toast.id)}
                aria-label={t.app.closeBtn}
              >
                <X size={13} />
              </button>
            </motion.div>
          ))}
        </AnimatePresence>
      </div>
    </div>
  );
}

export function App() {
  const [lang, setLang] = useState<Language>('en');
  const persistRef = useRef<((next: Language) => void) | null>(null);

  const registerLangPersister = useCallback((fn: (next: Language) => void) => {
    persistRef.current = fn;
  }, []);

  const handleSetLang = useCallback((next: Language) => {
    setLang(next);
    if (persistRef.current) {
      persistRef.current(next);
    }
  }, []);

  return (
    <I18nProvider lang={lang} setLang={handleSetLang}>
      <AppContent
        onPersistLang={setLang}
        onHydrateLang={setLang}
        onRegisterLangPersister={registerLangPersister}
      />
    </I18nProvider>
  );
}

export default App;
