import { useEffect, useMemo, useState } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import {
  AlertTriangle,
  CheckCircle2,
  Edit3,
  FolderGit2,
  FolderOpen,
  FolderSearch,
  HardDriveDownload,
  Loader2,
  Plus,
  Search,
  Trash2,
  X,
} from 'lucide-react';
import { formatTemplate, useI18n } from '../i18n';
import { handleGlassSpotlightMove, SPRING_SMOOTH } from '../lib/motion';
import {
  discoverSteamGames,
  formatErrorMessage,
  openDirectoryPath,
  pickDirectory,
  scanCrackedGames,
  searchGames,
  upsertGameProfile,
} from '../lib/tauri';
import type {
  AppMapping,
  GameProfile,
  GameSearchHit,
  GamesViewProps,
  ScanCandidate,
  SteamDiscovery,
  SteamLibraryGame,
} from '../types/contracts';

function normalizeDriveLetter(path: string): string {
  return path.length >= 2 && path[1] === ':' && /[a-z]/.test(path[0])
    ? path[0].toUpperCase() + path.slice(1)
    : path;
}

function folderLabel(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : '';
}

function joinWinPath(base: string, sub: string): string {
  const cleanBase = base.replace(/[\\/]+$/, '');
  const cleanSub = sub.replace(/^[\\/]+/, '').replace(/\//g, '\\');
  return cleanSub ? `${cleanBase}\\${cleanSub}` : cleanBase;
}

export function GamesView({
  profiles,
  appMappings,
  stagedUnmappedAppIds,
  initialFocusAppId,
  onClearFocusAppId,
  onSaveMapping,
  onDeleteMapping,
  onScanExistingMods,
  onOpenProfileEditor,
  onInstallStagedForApp,
  onSearchGameMods,
  onNotify,
}: GamesViewProps) {
  const { t } = useI18n();

  // Scanner state
  const [scanRoot, setScanRoot] = useState('');
  const [scanDepth, setScanDepth] = useState(4);
  const [scanning, setScanning] = useState(false);
  const [scanningAppId, setScanningAppId] = useState<number | null>(null);
  const [scanResults, setScanResults] = useState<ScanCandidate[] | null>(null);
  const [candidateProfileOverrides, setCandidateProfileOverrides] = useState<Record<number, string>>({});
  /// AppIDs resolved from the Steam store when a folder name matched a game.
  const [candidateAppIds, setCandidateAppIds] = useState<Record<number, number>>({});
  /// All store hits per candidate, when the name was ambiguous.
  const [candidateHits, setCandidateHits] = useState<Record<number, GameSearchHit[]>>({});
  const [resolvingCandidates, setResolvingCandidates] = useState(false);
  /// Profiles created on the fly from a scan row (they are not in the props yet).
  const [extraProfiles, setExtraProfiles] = useState<GameProfile[]>([]);

  // Manual mapping editor state
  const [manualOpen, setManualOpen] = useState(false);
  const [manualAppId, setManualAppId] = useState('');
  const [manualProfileId, setManualProfileId] = useState('');
  const [manualGameRoot, setManualGameRoot] = useState('');
  const [manualModDir, setManualModDir] = useState('');
  const [savingMapping, setSavingMapping] = useState(false);

  // Confirmation
  const [confirmDeleteMapping, setConfirmDeleteMapping] = useState<AppMapping | null>(null);

  // Steam library discovery
  const [steamDiscovery, setSteamDiscovery] = useState<SteamDiscovery | null>(null);
  const [steamScanning, setSteamScanning] = useState(false);

  const handleScanSteamLibrary = async () => {
    if (steamScanning) return;
    setSteamScanning(true);
    try {
      setSteamDiscovery(await discoverSteamGames());
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setSteamScanning(false);
    }
  };

  const handleUseSteamGame = (game: SteamLibraryGame) => {
    const profile = profileByAppId.get(game.appId) ?? sortedProfiles[0];
    setManualAppId(String(game.appId));
    setManualProfileId(profile?.id ?? '');
    setManualGameRoot(game.installDir);
    setManualModDir(
      game.installDir && profile?.modSubpath
        ? joinWinPath(game.installDir, profile.modSubpath)
        : '',
    );
    setManualOpen(true);
  };

  const profileById = useMemo(() => {
    const map = new Map<string, GameProfile>();
    for (const p of profiles) map.set(p.id, p);
    for (const p of extraProfiles) map.set(p.id, p);
    return map;
  }, [profiles, extraProfiles]);

  /// Every known profile, deduplicated by AppID so repeated auto-creates stay single.
  const allProfiles = useMemo(() => {
    const byAppId = new Map<number, GameProfile>();
    const ordered = [...profiles].sort((a, b) => a.name.localeCompare(b.name));
    for (const p of [...ordered, ...extraProfiles]) {
      if (!byAppId.has(p.appId)) byAppId.set(p.appId, p);
    }
    return Array.from(byAppId.values());
  }, [profiles, extraProfiles]);

  const profileByAppId = useMemo(() => {
    const map = new Map<number, GameProfile>();
    for (const p of profiles) {
      if (!map.has(p.appId)) map.set(p.appId, p);
    }
    return map;
  }, [profiles]);

  const sortedProfiles = useMemo(
    () => [...profiles].sort((a, b) => a.name.localeCompare(b.name)),
    [profiles],
  );

  const stagedUnmappedSet = useMemo(
    () => new Set(stagedUnmappedAppIds),
    [stagedUnmappedAppIds],
  );

  useEffect(() => {
    if (initialFocusAppId === null) return;
    const matchedProfile = profileByAppId.get(initialFocusAppId);
    setManualAppId(String(initialFocusAppId));
    setManualProfileId(matchedProfile?.id ?? sortedProfiles[0]?.id ?? '');
    setManualGameRoot('');
    setManualModDir('');
    setManualOpen(true);
    onClearFocusAppId();
  }, [initialFocusAppId, onClearFocusAppId, profileByAppId, sortedProfiles]);

  const handlePickScanRoot = async () => {
    try {
      const picked = await pickDirectory(t.games.scannerTitle, scanRoot || undefined);
      if (picked) setScanRoot(picked);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handleScan = async () => {
    if (!scanRoot.trim() || scanning) return;
    setScanning(true);
    try {
      const candidates = await scanCrackedGames(scanRoot.trim(), scanDepth);
      setScanResults(candidates);
      setCandidateProfileOverrides({});
      void resolveCandidateAppIds(candidates);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setScanning(false);
    }
  };

  /**
   * A cracked folder has no AppID, but its folder name or exe name is usually the game
   * name. Ask the Steam store for it: a single hit is applied automatically, several
   * hits are offered as a dropdown, no hit leaves the row untouched.
   */
  const resolveCandidateAppIds = async (candidates: ScanCandidate[]) => {
    const pending = candidates
      .map((candidate, index) => ({ candidate, index }))
      .filter(({ candidate }) => !candidate.appId);
    if (pending.length === 0) return;

    setResolvingCandidates(true);
    try {
      for (const { candidate, index } of pending.slice(0, 10)) {
        const queries = [
          folderLabel(candidate.gameRoot),
          String(candidate.detectedBy.split(':').pop() ?? '').replace(/\.exe$/i, ''),
        ].filter((query) => query.trim().length >= 2);

        for (const query of queries) {
          try {
            const hits = await searchGames(query);
            if (hits.length === 0) continue;
            // A name like "Probably Stolen" also matches its soundtrack / demo / server
            // build; prefer the entries that look like the game itself.
            const noise = /soundtrack|原声|ost|demo|dedicated server|server|beta|artbook|art book|季票/i;
            const preferred = hits.filter((hit) => !noise.test(hit.name));
            const pool = preferred.length > 0 ? preferred : hits;
            setCandidateHits((prev) => ({ ...prev, [index]: pool.slice(0, 8) }));
            // Only an unambiguous single hit is filled automatically; several hits are
            // left for the user to pick (Steam is full of soundtracks and sequels).
            if (pool.length === 1) {
              applyResolvedAppId(index, pool[0].appId);
            }
            break;
          } catch {
            /* store lookup failed for this name; leave the row to the user */
          }
        }
      }
    } finally {
      setResolvingCandidates(false);
    }
  };

  const applyResolvedAppId = (index: number, appId: number) => {
    setCandidateAppIds((prev) => ({ ...prev, [index]: appId }));
    setCandidateProfileOverrides((prev) => ({
      ...prev,
      [index]: profileByAppId.get(appId)?.id ?? prev[index] ?? '',
    }));
  };

  const createProfileForCandidate = async (cand: ScanCandidate, index: number) => {
    const appId = cand.appId ?? candidateAppIds[index] ?? 0;
    if (appId <= 0) {
      onNotify('warning', t.games.needAppIdFirst);
      return;
    }
    const name = folderLabel(cand.gameRoot) || `AppID ${appId}`;
    try {
      const created = await upsertGameProfile({
        id: `custom-${appId}`,
        appId,
        name,
        isBuiltin: false,
        installStrategy: 'extract_folder',
        modSubpath: '',
        namingTemplate: '{name}',
        installMode: 'copy',
        extractArchives: true,
        extractGma: false,
        generateParadoxMod: false,
        exeNames: [],
        fileExtensions: [],
        notes: 'created from a scan row',
        updatedAt: Math.floor(Date.now() / 1000),
      });
      setExtraProfiles((prev) => [...prev.filter((p) => p.id !== created.id), created]);
      setCandidateProfileOverrides((prev) => ({ ...prev, [index]: created.id }));
      setCandidateAppIds((prev) => ({ ...prev, [index]: appId }));
      onNotify('success', formatTemplate(t.games.profileCreated, { name }));
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const searchCandidateStore = async (cand: ScanCandidate, index: number) => {
    const queries = [
      folderLabel(cand.gameRoot),
      String(cand.detectedBy.split(':').pop() ?? '').replace(/\.exe$/i, ''),
    ].filter((query) => query.trim().length >= 2);
    for (const query of queries) {
      try {
        const hits = await searchGames(query);
        if (hits.length > 0) {
          setCandidateHits((prev) => ({ ...prev, [index]: hits.slice(0, 10) }));
          return;
        }
      } catch {
        /* try the next query */
      }
    }
    onNotify('warning', t.games.noStoreHit);
  };

  const handleApplyCandidate = async (candidate: ScanCandidate, index: number) => {
    const storeAppId = candidate.appId ?? candidateAppIds[index];
    let chosenProfileId =
      candidateProfileOverrides[index] ??
      candidate.matchedProfileId ??
      (storeAppId ? profileByAppId.get(storeAppId)?.id : undefined) ??
      '';
    let profile = profileById.get(chosenProfileId);
    const resolvedAppId = chosenProfileId ? profile?.appId ?? 0 : storeAppId ?? 0;

    if (resolvedAppId <= 0) {
      onNotify('warning', t.profileModal.validationRequired);
      return;
    }

    // A cracked game has no preset profile; create one on the fly so the mapping can
    // still be saved instead of forcing the user into the profile editor first.
    if (!chosenProfileId) {
      const gameName = folderLabel(candidate.gameRoot) || `AppID ${resolvedAppId}`;
      try {
        const created = await upsertGameProfile({
          id: `custom-${resolvedAppId}`,
          appId: resolvedAppId,
          name: gameName,
          isBuiltin: false,
          installStrategy: 'extract_folder',
          modSubpath: '',
          namingTemplate: '{name}',
          installMode: 'copy',
          extractArchives: true,
          extractGma: false,
          generateParadoxMod: false,
          exeNames: [],
          fileExtensions: [],
          notes: 'auto-created from a scan',
          updatedAt: Math.floor(Date.now() / 1000),
        });
        chosenProfileId = created.id;
        profile = created;
      } catch (err) {
        onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
        return;
      }
    }
    if (!profile) {
      onNotify('warning', t.profileModal.validationRequired);
      return;
    }

    try {
      await onSaveMapping({
        appId: resolvedAppId,
        gameRoot: candidate.gameRoot,
        modDir: candidate.suggestedModDir,
        profileId: chosenProfileId,
        detectedBy: candidate.detectedBy,
        updatedAt: Math.floor(Date.now() / 1000),
      });
      onNotify('success', formatTemplate(t.games.saveMappingSuccess, { appId: resolvedAppId }));
      try {
        const scanRes = await onScanExistingMods(resolvedAppId);
        if (scanRes.importedCount > 0) {
          onNotify(
            'success',
            formatTemplate(t.games.saveMappingImportedHint, { count: scanRes.importedCount }),
          );
        }
      } catch {
        // Non-fatal if mod folder does not exist yet
      }
      if (stagedUnmappedSet.has(resolvedAppId)) {
        await onInstallStagedForApp(resolvedAppId);
      }
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const openEditMapping = (mapping: AppMapping) => {
    setManualAppId(String(mapping.appId));
    setManualProfileId(mapping.profileId);
    setManualGameRoot(mapping.gameRoot);
    setManualModDir(mapping.modDir);
    setManualOpen(true);
  };

  const createProfileForApp = async (appId: number, name: string) => {
    const created = await upsertGameProfile({
      id: `custom-${appId}`,
      appId,
      name: name || `AppID ${appId}`,
      isBuiltin: false,
      installStrategy: 'extract_folder',
      modSubpath: '',
      namingTemplate: '{name}',
      installMode: 'copy',
      extractArchives: true,
      extractGma: false,
      generateParadoxMod: false,
      exeNames: [],
      fileExtensions: [],
      notes: 'created from a mapping form',
      updatedAt: Math.floor(Date.now() / 1000),
    });
    setExtraProfiles((prev) => [...prev.filter((p) => p.id !== created.id), created]);
    return created;
  };

  const handleSaveManualMapping = async () => {
    const appIdNum = Number.parseInt(manualAppId.trim(), 10);
    if (!Number.isFinite(appIdNum) || appIdNum <= 0 || !manualModDir.trim()) {
      onNotify('warning', t.profileModal.validationRequired);
      return;
    }

    setSavingMapping(true);
    try {
      let profileId = manualProfileId;
      // The front half of the form is AppID-driven, so a missing profile is created
      // here instead of blocking the save.
      if (!profileId) {
        const gameName =
          folderLabel(manualGameRoot.trim()) || folderLabel(manualModDir.trim()) || `AppID ${appIdNum}`;
        const created = await createProfileForApp(appIdNum, gameName);
        profileId = created.id;
        setManualProfileId(profileId);
      }
      await onSaveMapping({
        appId: appIdNum,
        gameRoot: manualGameRoot.trim() || manualModDir.trim(),
        modDir: manualModDir.trim(),
        profileId,
        detectedBy: 'manual',
        updatedAt: Math.floor(Date.now() / 1000),
      });
      onNotify('success', formatTemplate(t.games.saveMappingSuccess, { appId: appIdNum }));
      setManualOpen(false);
      try {
        const scanRes = await onScanExistingMods(appIdNum);
        if (scanRes.importedCount > 0) {
          onNotify(
            'success',
            formatTemplate(t.games.saveMappingImportedHint, { count: scanRes.importedCount }),
          );
        }
      } catch {
        // Non-fatal if mod folder does not exist yet
      }
      if (stagedUnmappedSet.has(appIdNum)) {
        await onInstallStagedForApp(appIdNum);
      }
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setSavingMapping(false);
    }
  };

  const handleBrowseManualRoot = async () => {
    try {
      const picked = await pickDirectory(t.games.gameRootLabel, manualGameRoot || undefined);
      if (picked) {
        setManualGameRoot(picked);
        const profile = profileById.get(manualProfileId);
        if (profile && !manualModDir.trim()) {
          setManualModDir(joinWinPath(picked, profile.modSubpath));
        }
      }
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handleScanMappedMods = async (appId: number) => {
    if (scanningAppId !== null) return;
    setScanningAppId(appId);
    try {
      const res = await onScanExistingMods(appId);
      const warnDetail = res.warnings.length > 0 ? res.warnings.slice(0, 3).join(' · ') : undefined;
      if (res.importedCount > 0) {
        onNotify(
          'success',
          formatTemplate(t.library.scanImportedToast, {
            imported: res.importedCount,
            tracked: res.alreadyTrackedCount,
          }),
          warnDetail,
        );
      } else if (res.alreadyTrackedCount > 0) {
        onNotify(
          'info',
          formatTemplate(t.library.scanUpToDateToast, { tracked: res.alreadyTrackedCount }),
          warnDetail,
        );
      } else {
        onNotify('info', t.library.scanEmptyDirToast, warnDetail);
      }
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setScanningAppId(null);
    }
  };

  const handleBrowseManualModDir = async () => {
    try {
      const picked = await pickDirectory(t.games.modDirLabel, manualModDir || manualGameRoot || undefined);
      if (picked) setManualModDir(picked);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  return (
    <div className="page-shell">
      {/* Header */}
      <div className="page-header">
        <div>
          <h1 className="page-title">{t.games.title}</h1>
          <p className="page-subtitle">{t.games.subtitle}</p>
        </div>
      </div>

      {/* 0. Steam library import */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <HardDriveDownload size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.games.steamScanTitle}</span>
          </span>
          {steamDiscovery ? (
            <span className="badge">
              {formatTemplate(t.games.steamScanFound, { count: steamDiscovery.games.length })}
            </span>
          ) : null}
        </div>

        <div className="setting-group">
          <div className="setting-row-stack">
            <p className="setting-desc" style={{ margin: 0 }}>
              {t.games.steamScanHint}
            </p>
            <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => void handleScanSteamLibrary()}
                disabled={steamScanning}
              >
                {steamScanning ? <Loader2 size={13} className="spin" /> : <Search size={13} />}
                <span>{steamScanning ? t.games.steamScanning : t.games.steamScanBtn}</span>
              </button>
              {steamDiscovery?.steamRoot ? (
                <span className="text-muted font-mono" style={{ fontSize: 11 }}>
                  {steamDiscovery.steamRoot}
                </span>
              ) : null}
            </div>

            {steamDiscovery ? (
              steamDiscovery.games.length === 0 ? (
                <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>
                  {t.games.steamScanEmpty}
                </p>
              ) : (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginTop: 4 }}>
                  {steamDiscovery.games.map((game) => (
                    <div
                      key={game.appId}
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        gap: 10,
                        padding: '7px 10px',
                        borderRadius: 'var(--radius-md)',
                        backgroundColor: 'var(--bg-input)',
                        border: '1px solid var(--border-subtle)',
                      }}
                    >
                      <span style={{ fontWeight: 550, fontSize: 12 }}>
                        {game.name || `AppID ${game.appId}`}
                      </span>
                      <span className="text-muted font-mono" style={{ fontSize: 11 }}>
                        #{game.appId}
                      </span>
                      {game.modCount > 0 ? (
                        <span className="badge badge-accent">
                          {formatTemplate(t.games.steamScanMods, { count: game.modCount })}
                        </span>
                      ) : null}
                      <span
                        className="text-muted truncate"
                        style={{ fontSize: 10.5, flex: 1, minWidth: 0 }}
                        title={game.installDir || game.workshopDir}
                      >
                        {game.installDir || t.games.steamScanNoInstall}
                      </span>
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => handleUseSteamGame(game)}
                      >
                        <Edit3 size={12} />
                        <span>{t.games.steamScanUse}</span>
                      </button>
                    </div>
                  ))}
                </div>
              )
            ) : null}
          </div>
        </div>
      </section>

      {/* Staged Unmapped Banner */}
      {stagedUnmappedAppIds.length > 0 && (
        <div className="callout callout-warning">
          <AlertTriangle size={15} style={{ flexShrink: 0, marginTop: 1 }} />
          <span style={{ fontWeight: 500 }}>
            {formatTemplate(t.games.unmappedStagedBanner, {
              apps: stagedUnmappedAppIds.join(', '),
            })}
          </span>
        </div>
      )}

      {/* 1. Cracked & Standalone Game Scanner */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <FolderSearch size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.games.scannerTitle}</span>
          </span>
        </div>

        <div className="setting-group glass-spotlight" onMouseMove={handleGlassSpotlightMove}>
          <div className="setting-row-stack">
            <p className="setting-desc" style={{ margin: 0 }}>
              {t.games.scannerDesc}
            </p>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr auto 96px auto', gap: 10, alignItems: 'center', marginTop: 4 }}>
              <input
                type="text"
                className="input font-mono"
                value={scanRoot}
                onChange={(e) => setScanRoot(e.target.value)}
                placeholder={t.games.scanRootPlaceholder}
              />

              <button type="button" className="btn" onClick={handlePickScanRoot}>
                {t.app.browseFolder}
              </button>

              <select
                className="select font-mono"
                aria-label={t.games.scanDepthLabel}
                title={t.games.scanDepthLabel}
                value={scanDepth}
                onChange={(e) => setScanDepth(Number.parseInt(e.target.value, 10))}
              >
                {[1, 2, 3, 4, 5, 6].map((d) => (
                  <option key={d} value={d}>
                    D{d}
                  </option>
                ))}
              </select>

              <button
                type="button"
                className="btn btn-primary"
                disabled={scanning || !scanRoot.trim()}
                onClick={handleScan}
              >
                {scanning ? <Loader2 size={14} className="spin" /> : <Search size={14} />}
                <span>{scanning ? t.games.scanning : t.games.scanBtn}</span>
              </button>
            </div>
          </div>

          {scanResults !== null && (
            <div style={{ borderTop: '1px solid var(--border-subtle)' }}>
              {scanResults.length === 0 ? (
                <div className="text-muted" style={{ padding: '14px 18px', fontSize: 12.5 }}>
                  {t.games.scanNoResults}
                </div>
              ) : (
                <div style={{ overflowX: 'auto' }}>
                  <table className="data-table">
                    <thead>
                      <tr>
                        <th>{t.games.profileLabel}</th>
                        <th>{t.games.appIdLabel}</th>
                        <th>{t.games.gameRootLabel}</th>
                        <th>{t.games.modDirLabel}</th>
                        <th style={{ textAlign: 'right' }}>{t.library.colActions}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {scanResults.map((cand, idx) => {
                        const rowAppId = cand.appId ?? candidateAppIds[idx] ?? 0;
                        // Only configs that belong to this AppID, so other games never leak in.
                        const rowProfiles = allProfiles.filter(
                          (p) => rowAppId > 0 && p.appId === rowAppId,
                        );
                        const chosenProfileId =
                          candidateProfileOverrides[idx] ??
                          cand.matchedProfileId ??
                          (cand.appId ? profileByAppId.get(cand.appId)?.id : undefined) ??
                          '';
                        return (
                          <tr key={`${cand.gameRoot}-${idx}`}>
                            <td>
                              <select
                                className="select"
                                value={chosenProfileId}
                                onChange={(e) => {
                                  const value = e.target.value;
                                  if (value === '__new__') {
                                    void createProfileForCandidate(cand, idx);
                                    return;
                                  }
                                  setCandidateProfileOverrides((prev) => ({
                                    ...prev,
                                    [idx]: value,
                                  }));
                                }}
                              >
                                <option value="">--</option>
                                <option value="__new__">{t.games.createProfile}</option>
                                {rowProfiles.map((p) => (
                                  <option key={p.id} value={p.id}>
                                    {p.name} ({p.appId})
                                  </option>
                                ))}
                              </select>
                              <div className="text-muted" style={{ fontSize: 11, marginTop: 4 }}>
                                {formatTemplate(t.games.detectedBy, { method: cand.detectedBy })}
                                {resolvingCandidates ? ` · ${t.games.resolvingGame}` : ''}
                              </div>
                            </td>
                            <td className="font-mono">
                              <input
                                className="input font-mono"
                                style={{ width: 92, fontSize: 11, padding: '3px 6px' }}
                                value={String(cand.appId ?? candidateAppIds[idx] ?? '')}
                                placeholder="--"
                                onChange={(e) => {
                                  const parsed = Number.parseInt(e.target.value, 10);
                                  setCandidateAppIds((prev) => ({
                                    ...prev,
                                    [idx]: Number.isFinite(parsed) && parsed > 0 ? parsed : 0,
                                  }));
                                }}
                              />
                              <button
                                type="button"
                                className="btn btn-xs btn-ghost"
                                style={{ marginTop: 4 }}
                                onClick={() => void searchCandidateStore(cand, idx)}
                              >
                                <Search size={11} />
                                <span>{t.games.searchGameBtn}</span>
                              </button>
                              {(candidateHits[idx]?.length ?? 0) > 0 ? (
                                <select
                                  className="select"
                                  style={{ marginTop: 4, fontSize: 11, padding: '3px 22px 3px 6px' }}
                                  value={candidateAppIds[idx] ?? ''}
                                  onChange={(e) =>
                                    applyResolvedAppId(idx, Number.parseInt(e.target.value, 10))
                                  }
                                >
                                  <option value="">{t.games.chooseMatch}</option>
                                  {candidateHits[idx].map((hit) => (
                                    <option key={hit.appId} value={hit.appId}>
                                      {hit.name} ({hit.appId})
                                    </option>
                                  ))}
                                </select>
                              ) : null}
                            </td>
                            <td className="font-mono" style={{ maxWidth: 210 }}>
                              <div className="truncate" title={normalizeDriveLetter(cand.gameRoot)}>
                                {normalizeDriveLetter(cand.gameRoot)}
                              </div>
                              <div className="text-muted truncate" style={{ fontSize: 10.5 }} title={cand.evidencePath}>
                                {cand.evidencePath}
                              </div>
                            </td>
                            <td className="font-mono" style={{ maxWidth: 210 }}>
                              <div className="truncate" title={normalizeDriveLetter(cand.suggestedModDir)}>
                                {normalizeDriveLetter(cand.suggestedModDir)}
                              </div>
                            </td>
                            <td style={{ textAlign: 'right' }}>
                              <button
                                type="button"
                                className="btn btn-xs btn-primary"
                                onClick={() => handleApplyCandidate(cand, idx)}
                              >
                                <CheckCircle2 size={12} />
                                <span>{t.games.applyMapping}</span>
                              </button>
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          )}
        </div>
      </section>

      {/* 2. Mapped Game Folders */}
      <section>
        <div className="section-header-bar">
          <span className="section-eyebrow">
            <FolderGit2 size={13.5} style={{ color: 'var(--accent-steel)' }} />
            <span>{t.games.mappingsTitle}</span>
          </span>

          <button
            type="button"
            className="btn btn-sm"
            onClick={() => {
              const firstProfile = sortedProfiles[0];
              setManualAppId(firstProfile ? String(firstProfile.appId) : '');
              setManualProfileId(firstProfile?.id ?? '');
              setManualGameRoot('');
              setManualModDir('');
              setManualOpen((v) => !v);
            }}
          >
            <Plus size={13} />
            <span>{t.games.addManualMapping}</span>
          </button>
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <AnimatePresence>
          {manualOpen && (
            <motion.div
              className="panel"
              initial={{ opacity: 0, y: -8, scale: 0.985 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={{ opacity: 0, y: -8, scale: 0.985 }}
              transition={SPRING_SMOOTH}
              style={{ padding: 16, display: 'flex', flexDirection: 'column', gap: 12 }}
            >
              <div style={{ display: 'grid', gridTemplateColumns: '140px 1fr', gap: 12 }}>
                <div className="field">
                  <label className="field-label">{t.games.appIdLabel}</label>
                  <input
                    type="number"
                    min={1}
                    className="input font-mono"
                    value={manualAppId}
                    onChange={(e) => {
                      setManualAppId(e.target.value);
                      const num = Number.parseInt(e.target.value, 10);
                      const match = Number.isFinite(num) ? profileByAppId.get(num) : undefined;
                      if (match) setManualProfileId(match.id);
                    }}
                  />
                </div>
                <div className="field">
                  <label className="field-label">{t.games.profileLabel}</label>
                  <div style={{ display: 'flex', gap: 8 }}>
                    <select
                      className="select"
                      value={manualProfileId}
                      onChange={(e) => {
                        const pid = e.target.value;
                        if (pid === '__new__') {
                          const appIdNum = Number.parseInt(manualAppId.trim(), 10);
                          if (!Number.isFinite(appIdNum) || appIdNum <= 0) {
                            onNotify('warning', t.games.needAppIdFirst);
                            return;
                          }
                          const gameName =
                            folderLabel(manualGameRoot.trim()) ||
                            folderLabel(manualModDir.trim()) ||
                            `AppID ${appIdNum}`;
                          void createProfileForApp(appIdNum, gameName)
                            .then((created) => {
                              setManualProfileId(created.id);
                              onNotify(
                                'success',
                                formatTemplate(t.games.profileCreated, { name: created.name }),
                              );
                            })
                            .catch((err) =>
                              onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                            );
                          return;
                        }
                        setManualProfileId(pid);
                        const prof = profileById.get(pid);
                        if (prof) {
                          if (!manualAppId.trim()) setManualAppId(String(prof.appId));
                          if (manualGameRoot.trim()) {
                            setManualModDir(joinWinPath(manualGameRoot.trim(), prof.modSubpath));
                          }
                        }
                      }}
                      style={{ flex: 1 }}
                    >
                      <option value="">--</option>
                      <option value="__new__">{t.games.createProfile}</option>
                      {[...sortedProfiles, ...extraProfiles]
                        .filter((p, i, arr) => arr.findIndex((x) => x.appId === p.appId) === i)
                        .filter((p) => {
                          const appIdNum = Number.parseInt(manualAppId.trim(), 10);
                          return !Number.isFinite(appIdNum) || appIdNum <= 0 || p.appId === appIdNum;
                        })
                        .map((p) => (
                          <option key={p.id} value={p.id}>
                            {p.name} ({p.appId})
                          </option>
                        ))}
                    </select>
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => onOpenProfileEditor(profileById.get(manualProfileId) ?? null)}
                      disabled={!manualProfileId}
                    >
                      <Edit3 size={12} />
                      <span>{t.games.editProfile}</span>
                    </button>
                  </div>
                </div>
              </div>

              <div style={{ display: 'grid', gridTemplateColumns: '1fr auto', gap: 8, alignItems: 'end' }}>
                <div className="field">
                  <label className="field-label">{t.games.gameRootLabel}</label>
                  <input
                    type="text"
                    className="input font-mono"
                    value={manualGameRoot}
                    onChange={(e) => setManualGameRoot(e.target.value)}
                  />
                </div>
                <button type="button" className="btn" onClick={handleBrowseManualRoot}>
                  {t.app.browseFolder}
                </button>
              </div>

              <div style={{ display: 'grid', gridTemplateColumns: '1fr auto', gap: 8, alignItems: 'end' }}>
                <div className="field">
                  <label className="field-label">{t.games.modDirLabel}</label>
                  <input
                    type="text"
                    className="input font-mono"
                    value={manualModDir}
                    onChange={(e) => setManualModDir(e.target.value)}
                  />
                </div>
                <button type="button" className="btn" onClick={handleBrowseManualModDir}>
                  {t.app.browseFolder}
                </button>
              </div>

              <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, paddingTop: 4 }}>
                <button type="button" className="btn btn-sm btn-ghost" onClick={() => setManualOpen(false)}>
                  {t.app.cancel}
                </button>
                <button
                  type="button"
                  className="btn btn-sm btn-primary"
                  disabled={savingMapping}
                  onClick={handleSaveManualMapping}
                >
                  {t.app.save}
                </button>
              </div>
            </motion.div>
          )}
          </AnimatePresence>

          {appMappings.length === 0 ? (
            <div className="setting-group glass-spotlight" onMouseMove={handleGlassSpotlightMove}>
              <div className="text-muted" style={{ padding: '18px', fontSize: 12.5 }}>
                {t.games.mappingsEmpty}
              </div>
            </div>
          ) : (
            <div className="table-wrap">
              <table className="data-table">
                <thead>
                  <tr>
                    <th>{t.games.appIdLabel}</th>
                    <th>{t.games.gameNameLabel}</th>
                    <th>{t.games.profileLabel}</th>
                    <th>{t.games.gameRootLabel}</th>
                    <th>{t.games.modDirLabel}</th>
                    <th style={{ textAlign: 'right' }}>{t.library.colActions}</th>
                  </tr>
                </thead>
                <tbody>
                  {appMappings.map((mapping) => {
                    const prof = profileById.get(mapping.profileId);
                    const hasStaged = stagedUnmappedSet.has(mapping.appId);
                    const steamName =
                      steamDiscovery?.games.find((game) => game.appId === mapping.appId)?.name ?? '';
                    const gameLabel =
                      steamName ||
                      (prof && prof.appId === mapping.appId ? prof.name : '') ||
                      folderLabel(mapping.gameRoot) ||
                      prof?.name ||
                      '--';
                    const rootLabel = normalizeDriveLetter(mapping.gameRoot);
                    const modLabel = normalizeDriveLetter(mapping.modDir);
                    return (
                      <tr key={mapping.appId}>
                        <td className="font-mono">{mapping.appId}</td>
                        <td className="text-secondary">
                          <div className="truncate" style={{ maxWidth: 190 }} title={gameLabel}>
                            {gameLabel}
                          </div>
                        </td>
                        <td>
                          <div style={{ fontWeight: 500 }}>{prof?.name ?? mapping.profileId}</div>
                          <div className="font-mono text-muted" style={{ fontSize: 11 }}>
                            {mapping.profileId} · {mapping.detectedBy}
                          </div>
                        </td>
                        <td className="font-mono text-secondary" style={{ maxWidth: 210 }}>
                          <div className="truncate" title={rootLabel}>
                            {rootLabel}
                          </div>
                        </td>
                        <td className="font-mono text-secondary" style={{ maxWidth: 210 }}>
                          <div className="truncate" title={modLabel}>
                            {modLabel}
                          </div>
                        </td>
                        <td style={{ textAlign: 'right', whiteSpace: 'nowrap' }}>
                          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                            {hasStaged && (
                              <button
                                type="button"
                                className="btn btn-xs btn-primary"
                                onClick={() =>
                                  onInstallStagedForApp(mapping.appId).catch((err) =>
                                    onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                                  )
                                }
                              >
                                {formatTemplate(t.games.installStagedBtn, { appId: mapping.appId })}
                              </button>
                            )}
                            <button
                              type="button"
                              className="btn btn-xs btn-primary"
                              onClick={() => onSearchGameMods(mapping.appId, prof?.name ?? `AppID ${mapping.appId}`)}
                            >
                              <Search size={11.5} />
                              <span>{t.games.searchModsBtn}</span>
                            </button>
                            <button
                              type="button"
                              className="btn btn-xs"
                              disabled={scanningAppId !== null}
                              onClick={() => void handleScanMappedMods(mapping.appId)}
                            >
                              {scanningAppId === mapping.appId ? (
                                <Loader2 size={11.5} className="spin" />
                              ) : (
                                <FolderSearch size={11.5} />
                              )}
                              <span>{t.games.scanExistingModsBtn}</span>
                            </button>
                            <button
                              type="button"
                              className="btn btn-xs btn-icon btn-ghost"
                              title={t.app.openFolder}
                              onClick={() =>
                                openDirectoryPath(mapping.modDir).catch((err) =>
                                  onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                                )
                              }
                            >
                              <FolderOpen size={13} />
                            </button>
                            <button
                              type="button"
                              className="btn btn-xs"
                              onClick={() => openEditMapping(mapping)}
                            >
                              <Edit3 size={11.5} />
                              <span>{t.app.edit}</span>
                            </button>
                            <button
                              type="button"
                              className="btn btn-xs btn-danger"
                              onClick={() => setConfirmDeleteMapping(mapping)}
                            >
                              <Trash2 size={11.5} />
                              <span>{t.app.delete}</span>
                            </button>
                          </div>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </section>

      {/* Delete Mapping Confirmation */}
      {confirmDeleteMapping && (
        <div className="modal-backdrop" role="dialog" aria-modal="true">
          <div className="modal-panel modal-sm">
            <div className="modal-header">
              <h2 className="modal-title">{t.app.delete}</h2>
              <button
                type="button"
                className="btn btn-icon btn-ghost"
                onClick={() => setConfirmDeleteMapping(null)}
              >
                <X size={15} />
              </button>
            </div>
            <div className="modal-body">
              <p style={{ margin: 0 }}>
                {formatTemplate(t.games.deleteMappingConfirm, { appId: confirmDeleteMapping.appId })}
              </p>
              <div className="font-mono text-muted" style={{ fontSize: 11.5 }}>
                {confirmDeleteMapping.modDir}
              </div>
            </div>
            <div className="modal-footer">
              <button type="button" className="btn" onClick={() => setConfirmDeleteMapping(null)}>
                {t.app.cancel}
              </button>
              <button
                type="button"
                className="btn btn-danger"
                onClick={async () => {
                  try {
                    await onDeleteMapping(confirmDeleteMapping.appId);
                    setConfirmDeleteMapping(null);
                  } catch (err) {
                    onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
                  }
                }}
              >
                {t.app.confirm}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
