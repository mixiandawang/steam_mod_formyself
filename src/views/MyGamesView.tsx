import { useMemo, useState } from 'react';
import { motion } from 'framer-motion';
import {
  ChevronDown,
  ChevronRight,
  FolderOpen,
  FolderSearch,
  Gamepad2,
  Loader2,
  Search,
  Trash2,
} from 'lucide-react';
import { formatTemplate, useI18n } from '../i18n';
import { GameIcon } from '../components/GameIcon';
import { SPRING_SMOOTH } from '../lib/motion';
import { formatErrorMessage, openDirectoryPath } from '../lib/tauri';
import type {
  AppMapping,
  GameProfile,
  InstalledMod,
  ScanInstalledModsResult,
} from '../types/contracts';

export interface MyGamesViewProps {
  appMappings: AppMapping[];
  profiles: GameProfile[];
  installedMods: InstalledMod[];
  onSearchGameMods: (appId: number, gameName: string) => void;
  onScanMods: (appId: number) => Promise<ScanInstalledModsResult>;
  onDeleteMapping: (appId: number) => Promise<void>;
  onNotify: (kind: 'success' | 'error', title: string, detail?: string) => void;
}

function normalizeDriveLetter(path: string): string {
  return path.length >= 2 && path[1] === ':' && /[a-z]/.test(path[0])
    ? path[0].toUpperCase() + path.slice(1)
    : path;
}

function folderLabel(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : '';
}

/** Games this app actually searched and mapped, with the MODs downloaded for them. */
export function MyGamesView({
  appMappings,
  profiles,
  installedMods,
  onSearchGameMods,
  onScanMods,
  onDeleteMapping,
  onNotify,
}: MyGamesViewProps) {
  const { t } = useI18n();
  const [expanded, setExpanded] = useState<Record<number, boolean>>({});
  const [scanningAppId, setScanningAppId] = useState<number | null>(null);

  const profileById = useMemo(() => {
    const map = new Map<string, GameProfile>();
    for (const profile of profiles) map.set(profile.id, profile);
    return map;
  }, [profiles]);

  const cards = useMemo(
    () =>
      appMappings
        .map((mapping) => {
          const profile = profileById.get(mapping.profileId);
          // A profile whose AppID differs from the mapping is a mis-pick; trust the folder.
          const name =
            profile && profile.appId === mapping.appId
              ? profile.name
              : folderLabel(mapping.gameRoot) || profile?.name || `AppID ${mapping.appId}`;
          return {
            mapping,
            name,
            mods: installedMods.filter((mod) => mod.appId === mapping.appId),
          };
        })
        .sort((a, b) => a.name.localeCompare(b.name)),
    [appMappings, installedMods, profileById],
  );

  const handleScan = async (appId: number) => {
    setScanningAppId(appId);
    try {
      const result = await onScanMods(appId);
      onNotify('success', t.myGames.scanDone, `${result.importedCount}`);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setScanningAppId(null);
    }
  };

  return (
    <div className="page-shell-narrow">
      <div className="page-header">
        <div>
          <h1 className="page-title">{t.myGames.title}</h1>
          <p className="page-subtitle">{t.myGames.subtitle}</p>
        </div>
      </div>

      {cards.length === 0 ? (
        <div className="empty-state">
          <div className="empty-state-icon">
            <Gamepad2 size={20} strokeWidth={1.65} />
          </div>
          <div className="empty-state-title">{t.myGames.emptyTitle}</div>
          <p className="empty-state-desc">{t.myGames.emptyDesc}</p>
        </div>
      ) : (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          {cards.map(({ mapping, name, mods }, idx) => {
            const isOpen = Boolean(expanded[mapping.appId]);
            return (
              <motion.div
                key={mapping.appId}
                initial={{ opacity: 0, y: 10 }}
                animate={{ opacity: 1, y: 0 }}
                transition={{ ...SPRING_SMOOTH, delay: Math.min(idx * 0.02, 0.2) }}
                className="setting-group"
                style={{ padding: 12, display: 'flex', gap: 12, alignItems: 'flex-start' }}
              >
                <div
                  style={{
                    width: 132,
                    height: 62,
                    flexShrink: 0,
                    borderRadius: 'var(--radius-md)',
                    overflow: 'hidden',
                    backgroundColor: 'var(--bg-input)',
                    border: '1px solid var(--border-subtle)',
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'center',
                  }}
                >
                  <GameIcon appId={mapping.appId} name={name} gameRoot={mapping.gameRoot} />
                </div>

                <div style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column', gap: 8 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
                  <button
                    type="button"
                    className="btn btn-xs btn-icon btn-ghost"
                    onClick={() =>
                      setExpanded((prev) => ({ ...prev, [mapping.appId]: !prev[mapping.appId] }))
                    }
                    title={isOpen ? t.myGames.collapse : t.myGames.expand}
                  >
                    {isOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                  </button>
                  <span style={{ fontWeight: 600, fontSize: 13.5 }}>{name}</span>
                  <span className="badge badge-accent font-mono">{mapping.appId}</span>
                  <span className="text-muted" style={{ fontSize: 11.5 }}>
                    {formatTemplate(t.myGames.installedCount, { count: mods.length })}
                  </span>
                  <div style={{ marginLeft: 'auto', display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                    <button
                      type="button"
                      className="btn btn-xs btn-primary"
                      onClick={() => onSearchGameMods(mapping.appId, name)}
                    >
                      <Search size={11.5} />
                      <span>{t.myGames.searchMods}</span>
                    </button>
                    <button
                      type="button"
                      className="btn btn-xs"
                      disabled={scanningAppId !== null}
                      onClick={() => void handleScan(mapping.appId)}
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
                      title={t.app.delete}
                      onClick={() => {
                        if (window.confirm(`${t.app.delete} ${name} (${mapping.appId})?`)) {
                          void onDeleteMapping(mapping.appId).catch((err) =>
                            onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                          );
                        }
                      }}
                    >
                      <Trash2 size={13} />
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
                  </div>
                </div>

                <div className="text-muted font-mono" style={{ fontSize: 10.5, lineHeight: 1.6 }}>
                  <div className="truncate" title={mapping.gameRoot}>{normalizeDriveLetter(mapping.gameRoot)}</div>
                  <div className="truncate" title={mapping.modDir}>{normalizeDriveLetter(mapping.modDir)}</div>
                </div>

                {isOpen ? (
                  mods.length === 0 ? (
                    <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>
                      {t.myGames.noMods}
                    </p>
                  ) : (
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                      {mods.map((mod) => (
                        <div
                          key={mod.id}
                          style={{
                            display: 'flex',
                            gap: 10,
                            alignItems: 'center',
                            padding: '6px 8px',
                            borderRadius: 'var(--radius-md)',
                            backgroundColor: 'var(--bg-input)',
                            border: '1px solid var(--border-subtle)',
                          }}
                        >
                          <div
                            style={{
                              width: 32,
                              height: 32,
                              flexShrink: 0,
                              borderRadius: 6,
                              overflow: 'hidden',
                              backgroundColor: 'var(--bg-elevated)',
                            }}
                          >
                            {mod.previewUrl ? (
                              <img
                                src={mod.previewUrl}
                                alt=""
                                loading="lazy"
                                style={{ width: '100%', height: '100%', objectFit: 'cover' }}
                              />
                            ) : null}
                          </div>
                          <div style={{ minWidth: 0, flex: 1 }}>
                            <div className="truncate" style={{ fontSize: 12 }}>{mod.title}</div>
                            <div className="text-muted font-mono" style={{ fontSize: 10.5 }}>
                              {mod.author || '--'} · v{mod.installedVersion}
                            </div>
                          </div>
                          <button
                            type="button"
                            className="btn btn-xs btn-icon btn-ghost"
                            title={t.app.openFolder}
                            onClick={() =>
                              openDirectoryPath(mod.installPath).catch((err) =>
                                onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                              )
                            }
                          >
                            <FolderOpen size={12} />
                          </button>
                        </div>
                      ))}
                    </div>
                  )
                ) : null}
                </div>
              </motion.div>
            );
          })}
        </div>
      )}
    </div>
  );
}
