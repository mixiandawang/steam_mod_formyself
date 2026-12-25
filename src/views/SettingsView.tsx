import { useEffect, useRef, useState, type FormEvent } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import {
  Activity,
  AlertTriangle,
  ArrowDownToLine,
  Cpu,
  ExternalLink,
  FolderCog,
  FolderOpen,
  HardDrive,
  Image as ImageIcon,
  Info,
  Languages,
  Loader2,
  Network,
  Palette,
  RefreshCw,
  RotateCcw,
  Save,
  ShieldCheck,
  Sliders,
  Sparkles,
} from 'lucide-react';
import { relaunch } from '@tauri-apps/plugin-process';
import { formatTemplate, useI18n } from '../i18n';
import { SPRING_SMOOTH, SPRING_SNAPPY } from '../lib/motion';
import { applyAppearance, applyThemeToDocument, useTheme } from '../lib/theme';
import { GITHUB_RELEASES_URL, GITHUB_REPO_SLUG } from '../lib/updater';
import {
  formatBytes,
  formatErrorMessage,
  formatEta,
  formatSpeed,
  importThemeBackground,
  genericDownload,
  genericDownloadCancel,
  networkAutofix,
  networkDiagnostics,
  onGenericDownload,
  onNetworkAutofix,
  openDirectoryPath,
  openExternalUrl,
  pickDirectory,
  pickImageFile,
  setDataLocation,
} from '../lib/tauri';
import type {
  AuthMode,
  GenericDownloadEvent,
  Language,
  NetworkAutofixEvent,
  NetworkDiagnostics,
  SettingsViewProps,
  UpdateSettingsPayload,
} from '../types/contracts';

export function SettingsView({
  settings,
  appInfo,
  steamcmdStatus,
  hasActiveDownloads,
  appUpdate,
  onCheckAppUpdate,
  onInstallAppUpdate,
  onUpdateSettings,
  onEnsureSteamcmd,
  onRefreshSteamcmdStatus,
  onNotify,
}: SettingsViewProps) {
  const { lang, setLang, t } = useI18n();
  const { theme, setTheme } = useTheme();

  const [stagingDir, setStagingDir] = useState('');
  const [steamcmdDir, setSteamcmdDir] = useState('');
  const [concurrency, setConcurrency] = useState(3);
  const [clipboardWatch, setClipboardWatch] = useState(false);
  const [authMode, setAuthMode] = useState<AuthMode>('anonymous');
  const [steamUsername, setSteamUsername] = useState('');
  const [steamWebApiKey, setSteamWebApiKey] = useState('');
  const [nexusApiKey, setNexusApiKey] = useState('');
  const [networkMode, setNetworkMode] = useState('auto');
  const [proxyUrl, setProxyUrl] = useState('');
  const [translateEngine, setTranslateEngine] = useState('auto');
  const [diagnostics, setDiagnostics] = useState<NetworkDiagnostics | null>(null);
  const [diagnosing, setDiagnosing] = useState(false);
  const [autofixing, setAutofixing] = useState(false);
  const [autofixEvent, setAutofixEvent] = useState<NetworkAutofixEvent | null>(null);
  const [genericUrl, setGenericUrl] = useState('');
  const [genericDir, setGenericDir] = useState('');
  const [genericConnections, setGenericConnections] = useState(6);
  const [genericBusy, setGenericBusy] = useState(false);
  const [genericProgress, setGenericProgress] = useState<GenericDownloadEvent | null>(null);
  const [genericSavedPath, setGenericSavedPath] = useState('');
  const genericTaskRef = useRef<string | null>(null);
  const genericCancelRef = useRef(false);
  const [accentColor, setAccentColor] = useState('');
  const [customBgEnabled, setCustomBgEnabled] = useState(false);
  const [customBgPath, setCustomBgPath] = useState('');
  const [customBgOpacity, setCustomBgOpacity] = useState(56);
  const [locationBusy, setLocationBusy] = useState(false);
  const [restartPending, setRestartPending] = useState(false);
  const [importingBg, setImportingBg] = useState(false);

  const [saving, setSaving] = useState(false);
  const [bootstrapping, setBootstrapping] = useState(false);

  useEffect(() => {
    if (!settings) return;
    setStagingDir(settings.stagingDir);
    setSteamcmdDir(settings.steamcmdDir);
    setConcurrency(settings.concurrency);
    setClipboardWatch(settings.clipboardWatch);
    setAuthMode(settings.authMode);
    setSteamUsername(settings.steamUsername);
    setSteamWebApiKey(settings.steamWebApiKey);
    setNexusApiKey(settings.nexusApiKey ?? '');
    setNetworkMode(settings.networkMode || 'auto');
    setProxyUrl(settings.proxyUrl ?? '');
    setTranslateEngine(settings.translateEngine || 'auto');
    setAccentColor(settings.accentColor ?? '');
    setCustomBgEnabled(settings.customBgEnabled ?? false);
    setCustomBgPath(settings.customBgPath ?? '');
    setCustomBgOpacity(settings.customBgOpacity ?? 56);
  }, [settings]);

  // Live preview of appearance changes before the user saves.
  useEffect(() => {
    applyThemeToDocument(theme);
    applyAppearance({
      accentColor,
      customBgEnabled,
      customBgPath,
      customBgOpacity,
    });
  }, [theme, accentColor, customBgEnabled, customBgPath, customBgOpacity]);

  const handleRunDiagnostics = async () => {
    if (diagnosing) return;
    setDiagnosing(true);
    try {
      setDiagnostics(await networkDiagnostics());
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setDiagnosing(false);
    }
  };

  // Live progress from the backend self-check loop (attempt / streak / route).
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let disposed = false;
    void onNetworkAutofix((payload) => setAutofixEvent(payload)).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Live progress for the any-link downloader.
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let disposed = false;
    void onGenericDownload((payload) => {
      if (payload.taskId === genericTaskRef.current) {
        setGenericProgress(payload);
      }
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Default the "save to" folder to the staging directory until the user edits it.
  useEffect(() => {
    if (!settings) return;
    setGenericDir((current) => current || settings.effectiveStagingDir);
  }, [settings]);

  const handleGenericDownload = async () => {
    const url = genericUrl.trim();
    if (!url || genericBusy) return;
    const dir = genericDir.trim() || settings?.effectiveStagingDir || '';
    if (!dir) {
      onNotify('warning', t.settings.genericFailed, t.settings.genericDirLabel);
      return;
    }
    const taskId = `dl-${Date.now()}`;
    genericTaskRef.current = taskId;
    genericCancelRef.current = false;
    setGenericBusy(true);
    setGenericSavedPath('');
    setGenericProgress(null);
    try {
      const result = await genericDownload(taskId, url, dir, null, genericConnections);
      setGenericSavedPath(result.path);
      const detail = result.ranged
        ? `${formatBytes(result.bytes)} · ${result.connections} × Range · ${formatEta(Math.round(result.elapsedMs / 1000))}`
        : `${formatBytes(result.bytes)} · single stream · ${formatEta(Math.round(result.elapsedMs / 1000))}`;
      onNotify('success', t.settings.genericDone, detail);
    } catch (err) {
      if (genericCancelRef.current) {
        onNotify('info', t.settings.genericCancelled);
      } else {
        onNotify('error', t.settings.genericFailed, formatErrorMessage(err));
      }
    } finally {
      genericTaskRef.current = null;
      genericCancelRef.current = false;
      setGenericBusy(false);
    }
  };

  const handleGenericCancel = () => {
    const taskId = genericTaskRef.current;
    if (!taskId) return;
    genericCancelRef.current = true;
    void genericDownloadCancel(taskId);
  };

  const handlePickGenericDir = async () => {
    try {
      const picked = await pickDirectory(
        t.settings.genericDirLabel,
        genericDir || settings?.effectiveStagingDir || undefined,
      );
      if (picked) setGenericDir(picked);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handleAutofix = async () => {
    if (autofixing) return;
    setAutofixing(true);
    setAutofixEvent(null);
    try {
      const report = await networkAutofix(3, 12);
      const summary = formatTemplate(t.settings.autofixProgress, {
        attempt: report.attempts,
        streak: report.streak,
        target: 3,
        route: report.route,
      });
      if (report.success) {
        setNetworkMode(report.route);
        if (report.level === 'usable') {
          onNotify('warning', t.settings.autofixUsable, `${summary} · ${t.settings.autofixUsableNote}`);
        } else {
          onNotify(
            'success',
            t.settings.autofixDone,
            report.switched ? `${summary} · ${t.settings.autofixSwitched}` : summary,
          );
        }
        try {
          setDiagnostics(await networkDiagnostics());
        } catch {
          setDiagnostics(null);
        }
      } else {
        onNotify('error', t.settings.autofixFailed, `${summary} · ${report.detail}`);
      }
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setAutofixing(false);
      setAutofixEvent(null);
    }
  };

  const diagnosticsHint = !diagnostics
    ? ''
    : diagnostics.hintCode === 'steampp_bypassed'
      ? t.settings.diagHintSteamppBypassed
      : diagnostics.hintCode === 'steampp_active'
        ? t.settings.diagHintSteamppActive
        : diagnostics.hintCode === 'steampp_inactive'
          ? t.settings.diagHintSteamppInactive
          : diagnostics.hintCode === 'failing'
            ? t.settings.diagHintFailing
            : t.settings.diagHintOk;

  const buildPayload = (overrideLang?: Language): UpdateSettingsPayload => ({
    stagingDir: stagingDir.trim(),
    steamcmdDir: steamcmdDir.trim(),
    concurrency: Math.min(8, Math.max(1, concurrency)),
    language: overrideLang ?? lang,
    clipboardWatch,
    authMode,
    steamUsername: steamUsername.trim(),
    steamWebApiKey: steamWebApiKey.trim(),
    nexusApiKey: nexusApiKey.trim(),
    networkMode,
    proxyUrl: proxyUrl.trim(),
    translateEngine,
    accentColor: accentColor.trim(),
    customBgEnabled,
    customBgPath: customBgPath.trim(),
    customBgOpacity,
  });

  const handleSave = async (e: FormEvent) => {
    e.preventDefault();
    if (saving) return;
    setSaving(true);
    try {
      await onUpdateSettings(buildPayload());
      onNotify('success', t.settings.saveSuccess);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setSaving(false);
    }
  };

  const handleInstantLang = (nextLang: Language) => {
    if (nextLang === lang) return;
    setLang(nextLang);
  };

  const handleBrowseStaging = async () => {
    if (hasActiveDownloads) return;
    try {
      const picked = await pickDirectory(
        t.settings.stagingDirLabel,
        stagingDir || settings?.effectiveStagingDir || undefined,
      );
      if (picked) setStagingDir(picked);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handleBrowseSteamcmd = async () => {
    if (hasActiveDownloads) return;
    try {
      const picked = await pickDirectory(
        t.settings.steamcmdDirLabel,
        steamcmdDir || settings?.effectiveSteamcmdDir || undefined,
      );
      if (picked) setSteamcmdDir(picked);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handleBootstrap = async () => {
    if (bootstrapping) return;
    setBootstrapping(true);
    try {
      await onEnsureSteamcmd();
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setBootstrapping(false);
    }
  };

  const applyDataLocation = async (mode: 'portable' | 'roaming' | 'custom') => {
    if (locationBusy || hasActiveDownloads) return;
    setLocationBusy(true);
    try {
      if (mode === 'custom') {
        const picked = await pickDirectory(t.settings.dataDirLabel, dataDir);
        if (!picked) return;
        await setDataLocation('custom', picked);
      } else {
        await setDataLocation(mode);
      }
      setRestartPending(true);
      onNotify('success', t.settings.dataLocationApplied);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setLocationBusy(false);
    }
  };

  const handleRestart = async () => {
    try {
      await relaunch();
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handlePickBackground = async () => {
    if (importingBg) return;
    setImportingBg(true);
    try {
      const picked = await pickImageFile(t.settings.customBgLabel, customBgPath || undefined);
      if (!picked) return;
      const stored = await importThemeBackground(picked);
      setCustomBgPath(stored);
      setCustomBgEnabled(true);
      onNotify('success', t.settings.bgImported);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setImportingBg(false);
    }
  };

  const handleClearBackground = () => {
    setCustomBgPath('');
    setCustomBgEnabled(false);
  };

  const isPortable = appInfo?.isPortable ?? settings?.isPortable ?? false;
  const dataDir = appInfo?.dataDir ?? settings?.dataDir ?? '--';
  const dataLocation = appInfo?.dataLocation ?? (isPortable ? 'portable' : 'roaming');
  const steamcmdReady = Boolean(steamcmdStatus?.installed && steamcmdStatus?.bootstrapped);

  return (
    <form onSubmit={handleSave} className="page-shell-narrow">
      {/* Header */}
      <div className="page-header">
        <div>
          <h1 className="page-title">{t.settings.title}</h1>
          <p className="page-subtitle">{t.settings.subtitle}</p>
        </div>

        <button type="submit" className="btn btn-primary" disabled={saving || !settings}>
          {saving ? <Loader2 size={14} className="spin" /> : <Save size={14} />}
          <span>{saving ? t.settings.savingBtn : t.settings.saveBtn}</span>
        </button>
      </div>

      {/* 1. Runtime & Storage Paths */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <HardDrive size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.settings.modeTitle}</span>
          </span>
          <span className={`badge ${isPortable ? 'badge-accent' : ''}`}>
            {isPortable ? t.app.portable : t.app.standard}
          </span>
        </div>

        <div className="setting-group">
          <div className="setting-row-stack">
            <span className="setting-desc">
              {isPortable ? t.settings.modePortableDesc : t.settings.modeStandardDesc}
            </span>

            <div
              style={{
                display: 'grid',
                gridTemplateColumns: '140px 1fr auto',
                gap: '8px 12px',
                alignItems: 'center',
                padding: '10px 12px',
                marginTop: 4,
                borderRadius: 'var(--radius-md)',
                backgroundColor: 'var(--bg-obsidian)',
                border: '1px solid var(--border-subtle)',
                fontSize: 12,
              }}
            >
              <span className="text-muted">{t.settings.dataDirLabel}</span>
              <span className="font-mono selectable truncate" title={dataDir}>
                {dataDir}
              </span>
              <button
                type="button"
                className="btn btn-xs"
                disabled={!appInfo?.dataDir && !settings?.dataDir}
                onClick={() =>
                  openDirectoryPath(dataDir).catch((err) =>
                    onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                  )
                }
              >
                <FolderOpen size={12} />
                <span>{t.app.openFolder}</span>
              </button>

              <span className="text-muted">{t.settings.dbPathLabel}</span>
              <span className="font-mono text-secondary selectable truncate" style={{ gridColumn: 'span 2' }} title={appInfo?.dbPath ?? '--'}>
                {appInfo?.dbPath ?? '--'}
              </span>

              <span className="text-muted">{t.settings.presetsPathLabel}</span>
              <span className="font-mono text-secondary selectable truncate" style={{ gridColumn: 'span 2' }} title={appInfo?.presetsPath ?? '--'}>
                {appInfo?.presetsPath ?? '--'}
              </span>
            </div>

            {hasActiveDownloads && (
              <div className="callout callout-warning" style={{ marginTop: 4 }}>
                <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 1 }} />
                <span>{t.settings.pathsLockedWarning}</span>
              </div>
            )}
          </div>

          <div className="setting-row-stack">
            <label className="setting-label">{t.settings.stagingDirLabel}</label>
            <div style={{ display: 'flex', gap: 8 }}>
              <input
                type="text"
                className="input font-mono"
                value={stagingDir}
                disabled={hasActiveDownloads}
                onChange={(e) => setStagingDir(e.target.value)}
                placeholder={formatTemplate(t.settings.stagingDirPlaceholder, {
                  defaultDir: settings?.effectiveStagingDir ?? `${dataDir}\\staging`,
                })}
              />
              <button
                type="button"
                className="btn"
                disabled={hasActiveDownloads}
                onClick={handleBrowseStaging}
              >
                {t.app.browseFolder}
              </button>
              {stagingDir && (
                <button
                  type="button"
                  className="btn btn-ghost"
                  disabled={hasActiveDownloads}
                  onClick={() => setStagingDir('')}
                >
                  {t.app.cancel}
                </button>
              )}
            </div>
          </div>

          <div className="setting-row-stack">
            <label className="setting-label">{t.settings.steamcmdDirLabel}</label>
            <div style={{ display: 'flex', gap: 8 }}>
              <input
                type="text"
                className="input font-mono"
                value={steamcmdDir}
                disabled={hasActiveDownloads}
                onChange={(e) => setSteamcmdDir(e.target.value)}
                placeholder={formatTemplate(t.settings.steamcmdDirPlaceholder, {
                  defaultDir: settings?.effectiveSteamcmdDir ?? `${dataDir}\\steamcmd`,
                })}
              />
              <button
                type="button"
                className="btn"
                disabled={hasActiveDownloads}
                onClick={handleBrowseSteamcmd}
              >
                {t.app.browseFolder}
              </button>
              {steamcmdDir && (
                <button
                  type="button"
                  className="btn btn-ghost"
                  disabled={hasActiveDownloads}
                  onClick={() => setSteamcmdDir('')}
                >
                  {t.app.cancel}
                </button>
              )}
            </div>
          </div>
        </div>
      </section>

      {/* 1b. Data location */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <FolderCog size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.settings.dataLocationTitle}</span>
          </span>
          <span className="badge badge-accent">
            {dataLocation === 'portable'
              ? t.settings.dataLocPortable
              : dataLocation === 'custom'
                ? t.settings.dataLocCustom
                : t.settings.dataLocRoaming}
          </span>
        </div>

        <div className="setting-group">
          <div className="setting-row" style={{ flexWrap: 'wrap' }}>
            <div className="setting-info" style={{ flex: 1 }}>
              <span className="setting-label">{t.settings.dataLocationTitle}</span>
              <span className="setting-desc">{t.settings.dataLocationDesc}</span>
            </div>
            <div className="segmented" role="group">
              <button
                type="button"
                className={`segmented-item ${dataLocation === 'portable' ? 'active' : ''}`}
                disabled={locationBusy || hasActiveDownloads}
                onClick={() => applyDataLocation('portable')}
              >
                {dataLocation === 'portable' && (
                  <motion.span
                    layoutId="settings-location-pill"
                    className="segmented-active-pill"
                    transition={SPRING_SNAPPY}
                  />
                )}
                <span className="segmented-item-content">{t.settings.dataLocPortable}</span>
              </button>
              <button
                type="button"
                className={`segmented-item ${dataLocation === 'roaming' ? 'active' : ''}`}
                disabled={locationBusy || hasActiveDownloads}
                onClick={() => applyDataLocation('roaming')}
              >
                {dataLocation === 'roaming' && (
                  <motion.span
                    layoutId="settings-location-pill"
                    className="segmented-active-pill"
                    transition={SPRING_SNAPPY}
                  />
                )}
                <span className="segmented-item-content">{t.settings.dataLocRoaming}</span>
              </button>
              <button
                type="button"
                className={`segmented-item ${dataLocation === 'custom' ? 'active' : ''}`}
                disabled={locationBusy || hasActiveDownloads}
                onClick={() => applyDataLocation('custom')}
              >
                {dataLocation === 'custom' && (
                  <motion.span
                    layoutId="settings-location-pill"
                    className="segmented-active-pill"
                    transition={SPRING_SNAPPY}
                  />
                )}
                <span className="segmented-item-content">{t.settings.dataLocCustom}</span>
              </button>
            </div>
          </div>

          <div className="setting-row-stack">
            <label className="setting-label">{t.settings.dataDirLabel}</label>
            <div style={{ display: 'flex', gap: 8 }}>
              <input type="text" className="input font-mono" value={dataDir} readOnly />
              <button
                type="button"
                className="btn"
                onClick={() =>
                  openDirectoryPath(dataDir).catch((err) =>
                    onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                  )
                }
              >
                <FolderOpen size={12} />
                <span>{t.app.openFolder}</span>
              </button>
            </div>
          </div>

          {restartPending && (
            <div className="callout callout-warning" style={{ marginTop: 4 }}>
              <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 1 }} />
              <span style={{ flex: 1 }}>{t.settings.restartHint}</span>
              <button type="button" className="btn btn-sm btn-primary" onClick={handleRestart}>
                <RotateCcw size={12} />
                <span>{t.settings.restartNow}</span>
              </button>
            </div>
          )}
        </div>
      </section>

      {/* 2. Engine, Concurrency & Language */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <Sliders size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.settings.engineTitle}</span>
          </span>
        </div>

        <div className="setting-group">
          <div className="setting-row-stack">
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
              <label className="setting-label">{t.settings.concurrencyLabel}</label>
              <span className="badge badge-accent font-mono">{concurrency}</span>
            </div>
            <input
              type="range"
              min={1}
              max={8}
              step={1}
              value={concurrency}
              onChange={(e) => setConcurrency(Number.parseInt(e.target.value, 10))}
              className="range-slider"
            />
          </div>

          <div className="setting-row">
            <div className="setting-info">
              <span className="setting-label">{t.settings.clipboardWatchLabel}</span>
              <span className="setting-desc">{t.settings.clipboardWatchHint}</span>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={clipboardWatch}
              aria-label={t.settings.clipboardWatchLabel}
              className={`switch ${clipboardWatch ? 'checked' : ''}`}
              onClick={() => setClipboardWatch((v) => !v)}
            >
              <motion.span
                className="switch-thumb"
                animate={{ x: clipboardWatch ? 17 : 0 }}
                transition={SPRING_SNAPPY}
              />
            </button>
          </div>

          <div className="setting-row">
            <div className="setting-info">
              <span className="setting-label">{t.settings.themeLabel}</span>
              <span className="setting-desc">{t.settings.themeDesc}</span>
            </div>
            <div className="segmented" role="group">
              <button
                type="button"
                className={`segmented-item ${theme === 'obsidian' ? 'active' : ''}`}
                onClick={() => setTheme('obsidian')}
              >
                {theme === 'obsidian' && (
                  <motion.span
                    layoutId="settings-theme-pill"
                    className="segmented-active-pill"
                    transition={SPRING_SNAPPY}
                  />
                )}
                <span className="segmented-item-content">
                  <span className="theme-swatch obsidian" aria-hidden="true" />
                  <span>{t.settings.themeObsidian}</span>
                </span>
              </button>
              <button
                type="button"
                className={`segmented-item ${theme === 'vermilion_alley' ? 'active' : ''}`}
                onClick={() => setTheme('vermilion_alley')}
              >
                {theme === 'vermilion_alley' && (
                  <motion.span
                    layoutId="settings-theme-pill"
                    className="segmented-active-pill"
                    transition={SPRING_SNAPPY}
                  />
                )}
                <span className="segmented-item-content">
                  <span className="theme-swatch vermilion" aria-hidden="true" />
                  <span>{t.settings.themeVermilionAlley}</span>
                </span>
              </button>
            </div>
          </div>

          <div className="setting-row">
            <div className="setting-info">
              <span className="setting-label">{t.settings.languageLabel}</span>
            </div>
            <div className="segmented" role="group">
              <button
                type="button"
                className={`segmented-item ${lang === 'en' ? 'active' : ''}`}
                onClick={() => handleInstantLang('en')}
              >
                {lang === 'en' && (
                  <motion.span
                    layoutId="settings-lang-pill"
                    className="segmented-active-pill"
                    transition={SPRING_SNAPPY}
                  />
                )}
                <span className="segmented-item-content">English</span>
              </button>
              <button
                type="button"
                className={`segmented-item ${lang === 'vi' ? 'active' : ''}`}
                onClick={() => handleInstantLang('vi')}
              >
                {lang === 'vi' && (
                  <motion.span
                    layoutId="settings-lang-pill"
                    className="segmented-active-pill"
                    transition={SPRING_SNAPPY}
                  />
                )}
                <span className="segmented-item-content">Tiếng Việt</span>
              </button>
              <button
                type="button"
                className={`segmented-item ${lang === 'zh' ? 'active' : ''}`}
                onClick={() => handleInstantLang('zh')}
              >
                {lang === 'zh' && (
                  <motion.span
                    layoutId="settings-lang-pill"
                    className="segmented-active-pill"
                    transition={SPRING_SNAPPY}
                  />
                )}
                <span className="segmented-item-content">简体中文</span>
              </button>
            </div>
          </div>
        </div>
      </section>

      {/* 2b. Appearance overrides */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <Palette size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.settings.appearanceTitle}</span>
          </span>
        </div>

        <div className="setting-group">
          <div className="setting-row" style={{ flexWrap: 'wrap' }}>
            <div className="setting-info" style={{ flex: 1 }}>
              <span className="setting-label">{t.settings.accentLabel}</span>
              <span className="setting-desc">{t.settings.accentHint}</span>
            </div>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
              <input
                type="color"
                aria-label={t.settings.accentLabel}
                value={accentColor || '#52A8FF'}
                onChange={(e) => setAccentColor(e.target.value)}
                style={{
                  width: 42,
                  height: 30,
                  padding: 2,
                  borderRadius: 8,
                  border: '1px solid var(--border-subtle)',
                  background: 'var(--bg-input)',
                  cursor: 'pointer',
                }}
              />
              <input
                type="text"
                className="input font-mono"
                style={{ width: 120 }}
                value={accentColor}
                placeholder="#52A8FF"
                onChange={(e) => setAccentColor(e.target.value)}
              />
              <button
                type="button"
                className="btn btn-sm btn-ghost"
                onClick={() => setAccentColor('')}
              >
                <RotateCcw size={12} />
                <span>{t.settings.accentReset}</span>
              </button>
            </div>
          </div>

          <div className="setting-row-stack">
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
              <label className="setting-label">{t.settings.customBgLabel}</label>
              <button
                type="button"
                role="switch"
                aria-checked={customBgEnabled}
                aria-label={t.settings.enableCustomBg}
                className={`switch ${customBgEnabled ? 'checked' : ''}`}
                onClick={() => setCustomBgEnabled((v) => !v)}
              >
                <motion.span
                  className="switch-thumb"
                  animate={{ x: customBgEnabled ? 17 : 0 }}
                  transition={SPRING_SNAPPY}
                />
              </button>
            </div>

            <div style={{ display: 'flex', gap: 8 }}>
              <input
                type="text"
                className="input font-mono"
                value={customBgPath}
                placeholder={t.settings.customBgPathPlaceholder}
                onChange={(e) => setCustomBgPath(e.target.value)}
              />
              <button
                type="button"
                className="btn"
                disabled={importingBg}
                onClick={handlePickBackground}
              >
                {importingBg ? <Loader2 size={12} className="spin" /> : <ImageIcon size={12} />}
                <span>{t.settings.pickImage}</span>
              </button>
              <button type="button" className="btn btn-ghost" onClick={handleClearBackground}>
                <span>{t.settings.clearBg}</span>
              </button>
            </div>
            <span className="setting-desc">{t.settings.customBgHint}</span>
          </div>

          <div className="setting-row-stack">
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
              <label className="setting-label">{t.settings.bgOpacityLabel}</label>
              <span className="badge badge-accent font-mono">{customBgOpacity}%</span>
            </div>
            <input
              type="range"
              min={0}
              max={100}
              step={1}
              value={customBgOpacity}
              onChange={(e) => setCustomBgOpacity(Number.parseInt(e.target.value, 10))}
              className="range-slider"
            />
          </div>
        </div>
      </section>

      {/* 3. Portable SteamCMD Runtime */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <Cpu size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.settings.steamcmdTitle}</span>
          </span>
          <span className={`badge ${steamcmdReady ? 'badge-success' : 'badge-warning'}`}>
            <span className="status-dot" aria-hidden="true" />
            <span>
              {steamcmdStatus?.bootstrapped
                ? t.settings.steamcmdBootstrapped
                : t.settings.steamcmdNotBootstrapped}
            </span>
          </span>
        </div>

        <div className="setting-group">
          <div className="setting-row" style={{ flexWrap: 'wrap' }}>
            <div className="setting-info" style={{ flex: 1 }}>
              <span className="text-muted" style={{ fontSize: 11 }}>{t.settings.steamcmdExeLabel}</span>
              <span className="font-mono selectable truncate" style={{ fontSize: 12, color: 'var(--text-primary)' }}>
                {steamcmdStatus?.exePath || '--'}
              </span>
            </div>

            <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() =>
                  onRefreshSteamcmdStatus().catch((err) =>
                    onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                  )
                }
              >
                <RefreshCw size={13} />
                <span>{t.app.refresh}</span>
              </button>

              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={bootstrapping}
                onClick={handleBootstrap}
              >
                {bootstrapping ? <Loader2 size={13} className="spin" /> : <Cpu size={13} />}
                <span>{bootstrapping ? t.settings.bootstrapping : t.settings.bootstrapBtn}</span>
              </button>
            </div>
          </div>
        </div>
      </section>

      {/* 4. Steam Authentication & API Key */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <ShieldCheck size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.settings.authTitle}</span>
          </span>
        </div>

        <div className="setting-group">
          <div className="setting-row" style={{ flexWrap: 'wrap' }}>
            <div className="setting-info">
              <span className="setting-label">{t.settings.authModeLabel}</span>
            </div>

            <div className="segmented" role="group">
              <button
                type="button"
                className={`segmented-item ${authMode === 'anonymous' ? 'active' : ''}`}
                onClick={() => setAuthMode('anonymous')}
              >
                {authMode === 'anonymous' && (
                  <motion.span
                    layoutId="settings-auth-pill"
                    className="segmented-active-pill"
                    transition={SPRING_SNAPPY}
                  />
                )}
                <span className="segmented-item-content">{t.settings.authAnonymous}</span>
              </button>
              <button
                type="button"
                className={`segmented-item ${authMode === 'account' ? 'active' : ''}`}
                onClick={() => setAuthMode('account')}
              >
                {authMode === 'account' && (
                  <motion.span
                    layoutId="settings-auth-pill"
                    className="segmented-active-pill"
                    transition={SPRING_SNAPPY}
                  />
                )}
                <span className="segmented-item-content">{t.settings.authAccount}</span>
              </button>
            </div>
          </div>

          <AnimatePresence>
            {authMode === 'account' && (
              <motion.div
                className="setting-row-stack"
                initial={{ opacity: 0, y: -6 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -6 }}
                transition={SPRING_SMOOTH}
              >
                <label className="setting-label">{t.settings.steamUsernameLabel}</label>
                <input
                  type="text"
                  className="input font-mono"
                  value={steamUsername}
                  onChange={(e) => setSteamUsername(e.target.value)}
                  placeholder={t.settings.steamUsernamePlaceholder}
                />
              </motion.div>
            )}
          </AnimatePresence>

          <div className="setting-row-stack">
            <div className="callout callout-info">
              <Info size={14} style={{ color: 'var(--accent-steel)', flexShrink: 0, marginTop: 1 }} />
              <span>{t.settings.authSecurityNote}</span>
            </div>
          </div>

          <div className="setting-row-stack">
            <label className="setting-label">{t.settings.apiKeyLabel}</label>
            <div style={{ display: 'flex', gap: 8 }}>
              <input
                type="password"
                className="input font-mono"
                value={steamWebApiKey}
                onChange={(e) => setSteamWebApiKey(e.target.value)}
                placeholder={t.settings.apiKeyPlaceholder}
                style={{ flex: 1 }}
              />
              <button
                type="button"
                className="btn btn-sm"
                onClick={() =>
                  void openExternalUrl('https://steamcommunity.com/dev/apikey')
                }
              >
                <ExternalLink size={13} />
                <span>{t.settings.apiKeyGet}</span>
              </button>
            </div>
            <span className="field-hint">{t.settings.apiKeyHint}</span>
          </div>

          <div className="setting-row-stack">
            <label className="setting-label">{t.settings.nexusKeyLabel}</label>
            <input
              type="password"
              className="input font-mono"
              value={nexusApiKey}
              onChange={(e) => setNexusApiKey(e.target.value)}
              placeholder={t.settings.nexusKeyPlaceholder}
            />
            <span className="field-hint">{t.settings.nexusKeyHint}</span>
          </div>
        </div>
      </section>

      {/* Network routing & connectivity diagnostics (Steam++ / Clash coexistence) */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <Network size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.settings.networkTitle}</span>
          </span>
          {diagnostics ? (
            <span className={`badge ${diagnostics.hintCode === 'ok' || diagnostics.hintCode === 'steampp_active' ? 'badge-success' : diagnostics.hintCode === 'failing' || diagnostics.hintCode === 'steampp_bypassed' ? 'badge-danger' : ''}`}>
              <span className="status-dot" aria-hidden="true" />
              <span>{diagnostics.steamHostsOverride ? t.settings.diagSteamppDetected : t.settings.diagSteamppNotDetected}</span>
            </span>
          ) : null}
        </div>

        <div className="setting-group">
          <div className="setting-row-stack">
            <label className="setting-label">{t.settings.networkModeLabel}</label>
            <select
              className="select"
              value={networkMode}
              onChange={(e) => setNetworkMode(e.target.value)}
            >
              <option value="auto">{t.settings.networkModeAuto}</option>
              <option value="direct">{t.settings.networkModeDirect}</option>
              <option value="manual">{t.settings.networkModeManual}</option>
            </select>
            <span className="field-hint">{t.settings.networkHint}</span>
          </div>

          {networkMode === 'manual' ? (
            <div className="setting-row-stack">
              <label className="setting-label">{t.settings.proxyUrlLabel}</label>
              <input
                className="input font-mono"
                value={proxyUrl}
                onChange={(e) => setProxyUrl(e.target.value)}
                placeholder={t.settings.proxyUrlPlaceholder}
              />
            </div>
          ) : null}

          <div className="setting-row-stack">
            <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => void handleRunDiagnostics()}
                disabled={diagnosing || autofixing}
              >
                {diagnosing ? <Loader2 size={13} className="spin" /> : <Activity size={13} />}
                <span>{diagnosing ? t.settings.diagnosticsRunning : t.settings.diagnosticsBtn}</span>
              </button>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                onClick={() => void handleAutofix()}
                disabled={autofixing || diagnosing}
              >
                {autofixing ? <Loader2 size={13} className="spin" /> : <ShieldCheck size={13} />}
                <span>{autofixing ? t.settings.autofixRunning : t.settings.autofixBtn}</span>
              </button>
            </div>
            <span className="field-hint">{t.settings.autofixHint}</span>

            {autofixing && autofixEvent ? (
              <div className="text-muted font-mono" style={{ fontSize: 11 }}>
                {formatTemplate(t.settings.autofixProgress, {
                  attempt: autofixEvent.attempt,
                  streak: autofixEvent.streak,
                  target: autofixEvent.targetStreak,
                  route: autofixEvent.route,
                })}
                {autofixEvent.message ? ` · ${autofixEvent.message}` : ''}
                {autofixEvent.level === 'usable' ? ` · ${t.settings.autofixUsable}` : ''}
              </div>
            ) : null}

            {diagnostics ? (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginTop: 4 }}>
                <div className="text-muted font-mono" style={{ fontSize: 11 }}>
                  {t.settings.diagRoute}: {diagnostics.mode}
                  {diagnostics.proxyUrl ? ` · ${diagnostics.proxyUrl}` : ''}
                  {diagnostics.systemProxy ? ` · ${diagnostics.systemProxy}` : ` · ${t.settings.diagNoSystemProxy}`}
                  {diagnostics.localProxyPorts.length > 0
                    ? ` · ${t.settings.diagLocalPorts}: ${diagnostics.localProxyPorts.join(', ')}`
                    : ` · ${t.settings.diagNoLocalPorts}`}
                </div>
                {diagnostics.probes.map((probe) => (
                  <div
                    key={probe.target}
                    style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 11.5 }}
                  >
                    <span
                      className="status-dot"
                      style={{ color: probe.ok ? 'var(--status-success)' : 'var(--status-danger)' }}
                    />
                    <span className="font-mono" style={{ minWidth: 168 }}>{probe.target}</span>
                    <span className="text-muted">{probe.ok ? 'OK' : 'FAIL'}</span>
                    <span className="text-muted font-mono">{probe.status || '-'}</span>
                    <span className="text-muted font-mono">{probe.elapsedMs} ms</span>
                    {!probe.ok && probe.detail ? (
                      <span className="text-muted truncate" style={{ maxWidth: 320 }}>{probe.detail}</span>
                    ) : null}
                  </div>
                ))}
                <div className="callout callout-info" style={{ marginTop: 4 }}>
                  <Info size={14} style={{ color: 'var(--accent-steel)', flexShrink: 0, marginTop: 1 }} />
                  <span>{diagnosticsHint}</span>
                </div>
                {diagnostics.hostsEntries.length > 0 ? (
                  <div className="text-muted font-mono" style={{ fontSize: 10.5 }}>
                    hosts: {diagnostics.hostsEntries.join(', ')}
                  </div>
                ) : null}
              </div>
            ) : null}
          </div>
        </div>
      </section>

      {/* Any-link multi-connection downloader (independent of the mod queue) */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <ArrowDownToLine size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.settings.genericTitle}</span>
          </span>
        </div>
        <div className="setting-group">
          <div className="setting-row-stack">
            <label className="setting-label">{t.settings.genericUrlLabel}</label>
            <input
              className="input font-mono"
              value={genericUrl}
              onChange={(e) => setGenericUrl(e.target.value)}
              placeholder={t.settings.genericUrlPlaceholder}
              spellCheck={false}
            />
          </div>

          <div className="setting-row-stack">
            <label className="setting-label">{t.settings.genericDirLabel}</label>
            <div style={{ display: 'flex', gap: 8 }}>
              <input
                className="input font-mono"
                value={genericDir}
                onChange={(e) => setGenericDir(e.target.value)}
                placeholder={settings?.effectiveStagingDir ?? ''}
                spellCheck={false}
                style={{ flex: 1 }}
              />
              <button type="button" className="btn btn-sm" onClick={() => void handlePickGenericDir()}>
                <FolderOpen size={13} />
              </button>
            </div>
          </div>

          <div className="setting-row-stack">
            <label className="setting-label">{t.settings.genericConnectionsLabel}</label>
            <select
              className="select"
              value={genericConnections}
              onChange={(e) => setGenericConnections(Number(e.target.value))}
            >
              {[1, 2, 4, 6, 8].map((n) => (
                <option key={n} value={n}>{n}</option>
              ))}
            </select>
            <span className="field-hint">{t.settings.genericConnectionsHint}</span>
          </div>

          <div className="setting-row-stack">
            <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={genericBusy || !genericUrl.trim()}
                onClick={() => void handleGenericDownload()}
              >
                {genericBusy ? <Loader2 size={13} className="spin" /> : <ArrowDownToLine size={13} />}
                <span>{genericBusy ? t.settings.genericRunning : t.settings.genericStart}</span>
              </button>
              {genericBusy ? (
                <button type="button" className="btn btn-sm" onClick={handleGenericCancel}>
                  <span>{t.settings.genericCancel}</span>
                </button>
              ) : null}
            </div>

            {genericProgress ? (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginTop: 4 }}>
                <div className="text-muted font-mono" style={{ fontSize: 11 }}>
                  {formatTemplate(t.settings.genericProgress, {
                    done: formatBytes(genericProgress.bytesDownloaded),
                    total: genericProgress.totalBytes > 0 ? formatBytes(genericProgress.totalBytes) : '?',
                    speed: formatSpeed(genericProgress.speedBps),
                    eta: formatEta(genericProgress.etaSeconds),
                    conns: genericProgress.connections,
                  })}
                </div>
                {genericProgress.totalBytes > 0 ? (
                  <div className="progress-track">
                    <div
                      className="progress-fill active"
                      style={{
                        width: `${Math.min(100, Math.round((genericProgress.bytesDownloaded / genericProgress.totalBytes) * 100))}%`,
                      }}
                    />
                  </div>
                ) : null}
              </div>
            ) : null}

            {genericSavedPath ? (
              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <span className="text-muted font-mono" style={{ fontSize: 11, wordBreak: 'break-all' }}>
                  {t.settings.genericSavedTo}: {genericSavedPath}
                </span>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => void openDirectoryPath(genericSavedPath.replace(/[\\/][^\\/]+$/, ''))}
                >
                  <FolderOpen size={13} />
                </button>
              </div>
            ) : null}
          </div>
        </div>
      </section>

      {/* Machine translation */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <Languages size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.settings.translationTitle}</span>
          </span>
        </div>
        <div className="setting-group">
          <div className="setting-row-stack">
            <label className="setting-label">{t.settings.translateEngineLabel}</label>
            <select
              className="select"
              value={translateEngine}
              onChange={(e) => setTranslateEngine(e.target.value)}
            >
              <option value="auto">{t.settings.translateEngineAuto}</option>
              <option value="mymemory">{t.settings.translateEngineMymemory}</option>
              <option value="google">{t.settings.translateEngineGoogle}</option>
              <option value="off">{t.settings.translateEngineOff}</option>
            </select>
            <span className="field-hint">{t.settings.translateHint}</span>
          </div>
        </div>
      </section>

      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <Sparkles size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.settings.appUpdateTitle}</span>
          </span>
          <span
            className={`badge ${
              appUpdate.status === 'available' || appUpdate.status === 'downloading' || appUpdate.status === 'installing'
                ? 'badge-accent'
                : appUpdate.status === 'up_to_date'
                  ? 'badge-success'
                  : appUpdate.status === 'error'
                    ? 'badge-danger'
                    : ''
            }`}
          >
            <span className="status-dot" aria-hidden="true" />
            <span>
              {appUpdate.status === 'available' && appUpdate.availableVersion
                ? formatTemplate(t.settings.appUpdateAvailable, { version: appUpdate.availableVersion })
                : appUpdate.status === 'downloading'
                  ? formatTemplate(t.settings.appUpdateDownloading, { percent: appUpdate.percent })
                  : appUpdate.status === 'installing'
                    ? t.settings.appUpdateInstalling
                    : appUpdate.status === 'checking'
                      ? t.settings.appUpdateChecking
                      : appUpdate.status === 'up_to_date'
                        ? t.settings.appUpdateUpToDate
                        : `v${appInfo?.version ?? '0.1.0'}`}
            </span>
          </span>
        </div>

        <div className="setting-group">
          <div className="setting-row" style={{ flexWrap: 'wrap' }}>
            <div className="setting-info" style={{ flex: 1 }}>
              <span className="setting-label">
                {t.settings.appVersionLabel}: <span className="font-mono">v{appInfo?.version ?? '0.1.0'}</span>
              </span>
              <span className="setting-desc font-mono" style={{ fontSize: 11.5 }}>
                github.com/{GITHUB_REPO_SLUG}
              </span>
            </div>

            <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() =>
                  openExternalUrl(GITHUB_RELEASES_URL).catch((err) =>
                    onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                  )
                }
              >
                <ExternalLink size={13} />
                <span>{t.settings.appUpdateOpenReleases}</span>
              </button>

              <button
                type="button"
                className="btn btn-sm"
                disabled={
                  appUpdate.status === 'checking' ||
                  appUpdate.status === 'downloading' ||
                  appUpdate.status === 'installing'
                }
                onClick={() => {
                  void onCheckAppUpdate();
                }}
              >
                {appUpdate.status === 'checking' ? (
                  <Loader2 size={13} className="spin" />
                ) : (
                  <RefreshCw size={13} />
                )}
                <span>
                  {appUpdate.status === 'checking'
                    ? t.settings.appUpdateChecking
                    : t.settings.appUpdateCheckBtn}
                </span>
              </button>

              {appUpdate.status === 'available' && (
                <button
                  type="button"
                  className="btn btn-sm btn-primary"
                  onClick={() => {
                    void onInstallAppUpdate();
                  }}
                >
                  <ArrowDownToLine size={13} />
                  <span>{t.settings.appUpdateInstallBtn}</span>
                </button>
              )}
            </div>
          </div>

          {(appUpdate.status === 'downloading' || appUpdate.status === 'installing') && (
            <div className="setting-row-stack">
              <div className="progress-track">
                <div
                  className="progress-fill active"
                  style={{ width: `${appUpdate.percent}%` }}
                />
              </div>
              <div className="font-mono text-secondary" style={{ fontSize: 11.5 }}>
                {appUpdate.status === 'installing'
                  ? t.settings.appUpdateInstalling
                  : `${formatBytes(appUpdate.downloadedBytes)} / ${
                      appUpdate.totalBytes > 0 ? formatBytes(appUpdate.totalBytes) : '--'
                    } (${appUpdate.percent}%)`}
              </div>
            </div>
          )}

          {appUpdate.releaseNotes && (
            <div className="setting-row-stack">
              <div
                className="selectable text-secondary"
                style={{
                  maxHeight: 130,
                  overflowY: 'auto',
                  padding: '9px 11px',
                  borderRadius: 'var(--radius-md)',
                  backgroundColor: 'var(--bg-input)',
                  border: '1px solid var(--border-subtle)',
                  fontSize: 12,
                  whiteSpace: 'pre-wrap',
                }}
              >
                {appUpdate.releaseNotes}
              </div>
            </div>
          )}

          {appUpdate.status === 'error' && appUpdate.errorMessage && (
            <div className="setting-row-stack">
              <div className="callout callout-danger font-mono selectable" style={{ wordBreak: 'break-word' }}>
                {appUpdate.errorMessage}
              </div>
            </div>
          )}

          {isPortable && (
            <div className="setting-row-stack">
              <div className="callout callout-info">
                <Info size={14} style={{ color: 'var(--accent-steel)', flexShrink: 0, marginTop: 1 }} />
                <span>{t.settings.appUpdatePortableHint}</span>
              </div>
            </div>
          )}
        </div>
      </section>
    </form>
  );
}
