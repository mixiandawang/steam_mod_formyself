import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { motion } from 'framer-motion';
import {
  Download,
  ExternalLink,
  FolderOpen,
  Github,
  HardDrive,
  Languages,
  Loader2,
  Package,
  RefreshCw,
  Search,
  Star,
  X,
} from 'lucide-react';
import { formatTemplate, useI18n } from '../i18n';
import { SPRING_SMOOTH } from '../lib/motion';
import {
  addFavorite,
  formatErrorMessage,
  getSettings,
  githubSearch,
  moddbSearch,
  nexusFeed,
  nexusGames,
  openExternalUrl,
  pickDirectory,
  thunderstoreInstall,
  thunderstoreSearch,
  translateText,
} from '../lib/tauri';
import type { NexusGame, SourceItem, SourcesViewProps } from '../types/contracts';

type SourceTab = 'thunderstore' | 'github' | 'nexus' | 'moddb';

const TS_GAMES = [
  { id: 'lethal-company', en: 'Lethal Company', zh: '致命公司' },
  { id: 'riskofrain2', en: 'Risk of Rain 2', zh: '雨中冒险2' },
  { id: 'valheim', en: 'Valheim', zh: '英灵神殿' },
  { id: 'rounds', en: 'ROUNDS', zh: 'ROUNDS' },
  { id: 'content-warning', en: 'Content Warning', zh: '内容警告' },
  { id: 'repo', en: 'R.E.P.O.', zh: 'R.E.P.O.' },
  { id: 'peak', en: 'PEAK', zh: 'PEAK' },
  { id: 'against-the-storm', en: 'Against the Storm', zh: '风暴之城' },
  { id: 'cult-of-the-lamb', en: 'Cult of the Lamb', zh: '咩咩启示录' },
  { id: 'subnautica', en: 'Subnautica', zh: '深海迷航' },
  { id: 'palworld', en: 'Palworld', zh: '幻兽帕鲁' },
  { id: 'timberborn', en: 'Timberborn', zh: '海狸浮生记' },
  { id: 'ultrakill', en: 'ULTRAKILL', zh: '极限杀戮' },
  { id: 'boneworks', en: 'BONEWORKS', zh: 'BONEWORKS' },
];

/** Eight random communities per launch, so the shortcut row is not frozen. */
function pickRandomGames(count: number) {
  const pool = [...TS_GAMES];
  for (let i = pool.length - 1; i > 0; i -= 1) {
    const j = Math.floor(Math.random() * (i + 1));
    [pool[i], pool[j]] = [pool[j], pool[i]];
  }
  return pool.slice(0, count);
}

const RECENT_TS_KEY = 'swd.sources.recentGames';
const RECENT_TS_LIMIT = 6;

type SourceSort = 'downloads' | 'updated' | 'name';

const SORT_OPTIONS: Array<{
  value: SourceSort;
  labelKey: 'sortDownloads' | 'sortUpdated' | 'sortName';
}> = [
  { value: 'downloads', labelKey: 'sortDownloads' },
  { value: 'updated', labelKey: 'sortUpdated' },
  { value: 'name', labelKey: 'sortName' },
];

function matchTsGames(query: string, picks: Array<(typeof TS_GAMES)[number]>) {
  const needle = query.trim().toLowerCase();
  if (!needle) return picks;
  return TS_GAMES.filter(
    (game) =>
      game.zh.toLowerCase().includes(needle) ||
      game.en.toLowerCase().includes(needle) ||
      game.id.includes(needle),
  ).slice(0, 8);
}

function formatDownloads(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return '--';
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(1)}M`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(1)}k`;
  return String(value);
}

function formatIsoDate(value: string): string {
  if (!value) return '--';
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return value.slice(0, 10);
  return parsed.toLocaleDateString();
}

export function SourcesView({
  onNotify,
  onOpenSettings,
  installedMods,
  pendingGameQuery,
  onPendingGameQueryConsumed,
}: SourcesViewProps) {
  const { t } = useI18n();
  const [localOpen, setLocalOpen] = useState(false);
  const [localQuery, setLocalQuery] = useState('');
  const [recentTsGames, setRecentTsGames] = useState<Array<{ id: string; zh: string; en: string }>>(
    () => {
      try {
        const raw = window.localStorage.getItem(RECENT_TS_KEY);
        const parsed = raw ? JSON.parse(raw) : [];
        return Array.isArray(parsed) ? parsed.slice(0, RECENT_TS_LIMIT) : [];
      } catch {
        return [];
      }
    },
  );

  // Pushed from the Workshop tab: no MOD found there, so look on Thunderstore instead.
  useEffect(() => {
    if (!pendingGameQuery) return;
    setTab('thunderstore');
    setTsGameQuery(pendingGameQuery);
    onPendingGameQueryConsumed();
  }, [pendingGameQuery, onPendingGameQueryConsumed]);

  const rememberTsGame = (game: { id: string; zh: string; en: string }) => {
    setRecentTsGames((prev) => {
      const next = [game, ...prev.filter((entry) => entry.id !== game.id)].slice(
        0,
        RECENT_TS_LIMIT,
      );
      try {
        window.localStorage.setItem(RECENT_TS_KEY, JSON.stringify(next));
      } catch {
        /* storage may be unavailable; the in-memory list still works */
      }
      return next;
    });
  };
  const [tab, setTab] = useState<SourceTab>('thunderstore');
  const [items, setItems] = useState<SourceItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [loadedOnce, setLoadedOnce] = useState(false);
  const [sortBy, setSortBy] = useState<SourceSort>('downloads');
  const [selectedItem, setSelectedItem] = useState<SourceItem | null>(null);
  const [translated, setTranslated] = useState<Record<string, string>>({});
  const [showTranslated, setShowTranslated] = useState(false);
  const [translatingItem, setTranslatingItem] = useState(false);
  // Rolled once per launch: the shortcut row offers different communities each time.
  const [quickGames] = useState(() => pickRandomGames(8));

  // Thunderstore: pick the game (community) first, then search its mods.
  const [tsGameId, setTsGameId] = useState('riskofrain2');
  const [tsGameLabel, setTsGameLabel] = useState('雨中冒险2');
  const [tsGameQuery, setTsGameQuery] = useState('');
  const [tsQuery, setTsQuery] = useState('');

  // GitHub
  const [ghQuery, setGhQuery] = useState('');

  // Nexus
  const [nexusKeyReady, setNexusKeyReady] = useState<boolean | null>(null);
  const [nexusGamesList, setNexusGamesList] = useState<NexusGame[]>([]);
  const [nexusGame, setNexusGame] = useState('');
  const [nexusMode, setNexusMode] = useState<'latest' | 'updated' | 'trending'>('latest');
  const [nexusFilter, setNexusFilter] = useState('');
  // Last domain the fuzzy matcher filled in, so the toast is not repeated per keystroke.
  const nexusAutoMatchedRef = useRef('');

  // ModDB (keyword search only: the site has no public API)
  const [moddbQuery, setModdbQuery] = useState('');

  // Thunderstore one-click install
  const [installItem, setInstallItem] = useState<SourceItem | null>(null);
  const [installDir, setInstallDir] = useState(
    () => window.localStorage.getItem('swd.sources.installDir') ?? '',
  );
  const [installing, setInstalling] = useState(false);

  const handlePickInstallDir = async () => {
    try {
      const picked = await pickDirectory(t.sources.installTargetLabel, installDir || undefined);
      if (picked) setInstallDir(picked);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handleStartInstall = async () => {
    if (!installItem || !installDir.trim() || installing) return;
    setInstalling(true);
    try {
      const result = await thunderstoreInstall(
        installItem.title,
        installItem.downloadUrl,
        installDir.trim(),
      );
      window.localStorage.setItem('swd.sources.installDir', installDir.trim());
      onNotify('success', t.sources.installDone, `${result.files} · ${result.targetDir}`);
      setInstallItem(null);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setInstalling(false);
    }
  };

  const tsGamePicks = useMemo(() => matchTsGames(tsGameQuery, quickGames), [tsGameQuery, quickGames]);

  useEffect(() => {
    let disposed = false;
    void (async () => {
      try {
        const settings = await getSettings();
        if (!disposed) setNexusKeyReady(settings.nexusApiKey.trim().length > 0);
      } catch {
        if (!disposed) setNexusKeyReady(false);
      }
    })();
    return () => {
      disposed = true;
    };
  }, []);

  const run = useCallback(
    async (task: () => Promise<SourceItem[]>) => {
      setLoading(true);
      try {
        const result = await task();
        setItems(result);
        setSelectedItem(null);
        setLoadedOnce(true);
      } catch (err) {
        onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
      } finally {
        setLoading(false);
      }
    },
    [onNotify, t.toasts.errorPrefix],
  );

  const runThunderstore = (refresh = false) =>
    void run(() => thunderstoreSearch(tsGameId, tsQuery.trim(), 30, refresh));

  const runGithub = () => void run(() => githubSearch(ghQuery.trim(), 24));

  /**
   * ModDB answers every non-browser client with a Cloudflare 403, so a failing search
   * falls back to opening the same query on the site instead of only showing an error.
   */
  const runModdb = () =>
    void (async () => {
      const query = moddbQuery.trim();
      if (!query) return;
      setLoading(true);
      try {
        const result = await moddbSearch(query, 24);
        setItems(result);
        setSelectedItem(null);
        setLoadedOnce(true);
      } catch (err) {
        const message = formatErrorMessage(err);
        if (message.toLowerCase().includes('403')) {
          onNotify('warning', t.sources.moddbCfOpened);
          try {
            await openExternalUrl(
              `https://www.moddb.com/mods?filter=t&kw=${encodeURIComponent(query)}`,
            );
          } catch (openErr) {
            onNotify('error', t.toasts.errorPrefix, formatErrorMessage(openErr));
          }
        } else {
          onNotify('error', t.toasts.errorPrefix, message);
        }
      } finally {
        setLoading(false);
      }
    })();

  const loadNexusGames = async () => {
    try {
      const list = await nexusGames();
      setNexusGamesList(list);
      onNotify('success', t.sources.loadGames, `${list.length}`);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  /** Typing a game name (or part of it) snaps to the matching Nexus domain once unique. */
  const handleNexusGameInput = (value: string) => {
    setNexusGame(value);
    const needle = value.trim().toLowerCase();
    if (!needle || nexusGamesList.length === 0) return;
    if (nexusGamesList.some((game) => game.domain.toLowerCase() === needle)) return;
    const matches = nexusGamesList.filter(
      (game) =>
        game.name.toLowerCase().includes(needle) || game.domain.toLowerCase().includes(needle),
    );
    if (matches.length !== 1) return;
    const hit = matches[0];
    setNexusGame(hit.domain);
    if (nexusAutoMatchedRef.current !== hit.domain) {
      nexusAutoMatchedRef.current = hit.domain;
      onNotify(
        'info',
        formatTemplate(t.sources.nexusDomainMatched, { domain: hit.domain, name: hit.name }),
      );
    }
  };

  const runNexus = () => {
    const domain = nexusGame.trim();
    if (!domain) return;
    const knownDomain = nexusGamesList.some(
      (game) => game.domain.toLowerCase() === domain.toLowerCase(),
    );
    // Anything that is not a plain lowercase slug is probably a pasted URL or a display name.
    const slugLike = /^[a-z0-9]+(?:-[a-z0-9]+)*$/i.test(domain);
    if (!knownDomain && !slugLike) {
      onNotify('warning', t.sources.nexusDomainHint, domain);
      return;
    }
    void run(() => nexusFeed(domain, nexusMode));
  };

  const handleSave = async (item: SourceItem) => {
    try {
      await addFavorite({
        source: item.source,
        externalId: item.externalId,
        gameName: item.gameName,
        title: item.title,
        author: item.author,
        previewUrl: item.previewUrl,
        pageUrl: item.pageUrl,
        tags: item.tags,
      });
      onNotify('success', t.favorites.saved);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const visibleItems = useMemo(() => {
    let list = items;
    if (tab === 'nexus' && nexusFilter.trim()) {
      const needle = nexusFilter.trim().toLowerCase();
      list = list.filter(
        (item) =>
          item.title.toLowerCase().includes(needle) ||
          item.summary.toLowerCase().includes(needle) ||
          item.author.toLowerCase().includes(needle),
      );
    }
    const sorted = [...list];
    if (sortBy === 'downloads') {
      sorted.sort((a, b) => b.downloads - a.downloads);
    } else if (sortBy === 'updated') {
      sorted.sort((a, b) => (b.updatedAt || '').localeCompare(a.updatedAt || ''));
    } else {
      sorted.sort((a, b) => a.title.localeCompare(b.title));
    }
    return sorted;
  }, [items, nexusFilter, tab, sortBy]);

  // Installed MODs on this machine, narrowed by the local query.
  const localMatches = useMemo(() => {
    const needle = localQuery.trim().toLowerCase();
    return installedMods.filter(
      (mod) =>
        !needle ||
        mod.title.toLowerCase().includes(needle) ||
        mod.author.toLowerCase().includes(needle),
    );
  }, [installedMods, localQuery]);

  const selectedKey = selectedItem
    ? `${selectedItem.source}:${selectedItem.externalId}`
    : '';
  const translatedText = selectedKey ? translated[selectedKey] ?? '' : '';

  const runTranslate = useCallback(
    async (item: SourceItem, silent: boolean) => {
      const key = `${item.source}:${item.externalId}`;
      const text = item.summary.trim();
      if (!text) return;
      if (!silent) setTranslatingItem(true);
      try {
        const result = await translateText(text);
        if (!result.trim()) return;
        setTranslated((prev) => ({ ...prev, [key]: result }));
        setShowTranslated(true);
      } catch (err) {
        if (!silent) onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
      } finally {
        if (!silent) setTranslatingItem(false);
      }
    },
    [onNotify, t.toasts.errorPrefix],
  );

  // Translate the selected MOD's description automatically, once per item.
  useEffect(() => {
    if (!selectedItem) return;
    setShowTranslated(false);
    const key = `${selectedItem.source}:${selectedItem.externalId}`;
    if (translated[key] || !selectedItem.summary.trim()) return;
    void runTranslate(selectedItem, true);
  }, [selectedItem?.source, selectedItem?.externalId]);

  const handleToggleTranslation = () => {
    if (!selectedItem) return;
    if (showTranslated) {
      setShowTranslated(false);
      return;
    }
    if (translatedText) {
      setShowTranslated(true);
      return;
    }
    void runTranslate(selectedItem, false);
  };

  const tabs: Array<{ id: SourceTab; label: string }> = [
    { id: 'thunderstore', label: t.sources.tabThunderstore },
    { id: 'github', label: t.sources.tabGithub },
    { id: 'nexus', label: t.sources.tabNexus },
    { id: 'moddb', label: t.sources.tabModdb },
  ];

  return (
    <div className="page-shell-narrow">
      <div className="page-header">
        <div>
          <h1 className="page-title">{t.sources.title}</h1>
          <p className="page-subtitle">{t.sources.subtitle}</p>
        </div>
      </div>

      {installItem ? (
        <div className="setting-group" style={{ padding: 12, display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <Download size={13} style={{ color: 'var(--accent-steel)' }} />
            <span style={{ fontWeight: 600, fontSize: 12.5 }}>
              {t.sources.installTitle}: {installItem.title}
            </span>
            <button
              type="button"
              className="btn btn-sm btn-ghost"
              style={{ marginLeft: 'auto' }}
              onClick={() => setInstallItem(null)}
              disabled={installing}
            >
              <X size={12} />
            </button>
          </div>
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            <input
              className="input font-mono"
              style={{ flex: 1, minWidth: 240, fontSize: 11.5 }}
              value={installDir}
              onChange={(e) => setInstallDir(e.target.value)}
              placeholder={t.sources.installTargetPlaceholder}
            />
            <button type="button" className="btn btn-sm" onClick={() => void handlePickInstallDir()}>
              <FolderOpen size={12} />
              <span>{t.sources.installPickDir}</span>
            </button>
            <button
              type="button"
              className="btn btn-sm btn-primary"
              onClick={() => void handleStartInstall()}
              disabled={installing || !installDir.trim()}
            >
              {installing ? <Loader2 size={12} className="spin" /> : <Download size={12} />}
              <span>{installing ? t.sources.installing : t.sources.installStart}</span>
            </button>
          </div>
          <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>{t.sources.installHint}</p>
        </div>
      ) : null}

      <div className="setting-group" style={{ padding: 12, display: 'flex', gap: 8, flexWrap: 'wrap' }}>
        {tabs.map((entry) => (
          <button
            key={entry.id}
            type="button"
            className={`btn btn-sm ${tab === entry.id ? 'btn-primary' : 'btn-ghost'}`}
            onClick={() => {
              setTab(entry.id);
              setItems([]);
              setLoadedOnce(false);
            }}
          >
            <span>{entry.label}</span>
          </button>
        ))}
      </div>

      {/* Local search: filter MODs already installed on this machine */}
      <div
        className="setting-group"
        style={{ padding: '8px 12px', display: 'flex', flexDirection: 'column', gap: 8 }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          <button
            type="button"
            className={`btn btn-sm ${localOpen ? 'btn-primary' : 'btn-ghost'}`}
            onClick={() => setLocalOpen((open) => !open)}
          >
            <HardDrive size={12} />
            <span>{t.localMods.toggle}</span>
            <span className="text-muted">{localMatches.length}</span>
          </button>
          <span className="text-muted" style={{ fontSize: 11.5 }}>{t.localMods.hint}</span>
        </div>
        {localOpen ? (
          <>
            <div className="search-input-wrap" style={{ maxWidth: 320 }}>
              <Search size={13} className="search-input-icon" />
              <input
                className="input"
                value={localQuery}
                onChange={(e) => setLocalQuery(e.target.value)}
                placeholder={t.localMods.placeholder}
              />
            </div>
            {localMatches.length === 0 ? (
              <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>{t.localMods.empty}</p>
            ) : (
              <div
                style={{
                  display: 'flex',
                  flexDirection: 'column',
                  gap: 6,
                  maxHeight: 260,
                  overflowY: 'auto',
                }}
              >
                {localMatches.map((mod) => (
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
                          style={{ width: '100%', height: '100%', objectFit: 'cover' }}
                        />
                      ) : null}
                    </div>
                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div className="truncate" style={{ fontSize: 12 }}>{mod.title}</div>
                      <div className="text-muted font-mono" style={{ fontSize: 10.5 }}>
                        {mod.author || '--'} · v{mod.installedVersion} · AppID {mod.appId}
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </>
        ) : null}
      </div>

      {tab === 'thunderstore' ? (
        <div className="setting-group" style={{ padding: 12, display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div className="section-eyebrow" style={{ fontSize: 11.5 }}>{t.sources.stepGame}</div>
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            <div className="search-input-wrap" style={{ flex: 1, minWidth: 220 }}>
              <Search size={13} className="search-input-icon" />
              <input
                className="input"
                value={tsGameQuery}
                onChange={(e) => setTsGameQuery(e.target.value)}
                placeholder={t.sources.gameSearchPlaceholder}
              />
            </div>
            <button type="button" className="btn btn-ghost" onClick={() => setTsGameQuery('')} disabled={!tsGameQuery}>
              <RefreshCw size={13} />
              <span>{t.app.cancel}</span>
            </button>
          </div>
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
            <span className="text-muted" style={{ fontSize: 11 }}>{t.sources.recentGames}</span>
            {recentTsGames.length === 0 ? (
              <span className="text-muted" style={{ fontSize: 11 }}>{t.sources.recentEmpty}</span>
            ) : null}
          </div>
          {recentTsGames.length > 0 ? (
            <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
              {recentTsGames.map((game) => (
                <button
                  key={`recent-${game.id}`}
                  type="button"
                  className={`badge ${tsGameId === game.id ? 'badge-accent' : ''}`}
                  style={{ cursor: 'pointer', border: '1px solid var(--border-subtle)' }}
                  title={`${game.en} · /c/${game.id}/`}
                  onClick={() => {
                    setTsGameId(game.id);
                    setTsGameLabel(game.zh);
                    setItems([]);
                    setLoadedOnce(false);
                  }}
                >
                  {game.zh}
                </button>
              ))}
            </div>
          ) : null}
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
            {tsGamePicks.map((game) => (
              <button
                key={game.id}
                type="button"
                className={`badge ${tsGameId === game.id ? 'badge-accent' : ''}`}
                style={{ cursor: 'pointer', border: '1px solid var(--border-subtle)' }}
                title={`${game.en} · /c/${game.id}/`}
                onClick={() => {
                  setTsGameId(game.id);
                  setTsGameLabel(game.zh);
                  setItems([]);
                  setLoadedOnce(false);
                  rememberTsGame({ id: game.id, zh: game.zh, en: game.en });
                }}
              >
                {game.zh}
              </button>
            ))}
            {tsGamePicks.length === 0 ? (
              <span className="text-muted" style={{ fontSize: 11.5 }}>{t.sources.gameNoMatch}</span>
            ) : null}
          </div>
          <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>{t.sources.communityExplain}</p>

          <div style={{ height: 1, backgroundColor: 'var(--border-subtle)', margin: '2px 0' }} />

          <div className="section-eyebrow" style={{ fontSize: 11.5 }}>{t.sources.stepMod}</div>
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
            <span className="badge badge-accent">{tsGameLabel}</span>
            <span className="text-muted font-mono" style={{ fontSize: 11 }}>/c/{tsGameId}/</span>
            <div className="search-input-wrap" style={{ flex: 2, minWidth: 220 }}>
              <Search size={13} className="search-input-icon" />
              <input
                className="input"
                value={tsQuery}
                onChange={(e) => setTsQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') runThunderstore();
                }}
                placeholder={t.sources.searchThunderstore}
              />
            </div>
            <button type="button" className="btn btn-primary" onClick={() => runThunderstore()} disabled={loading}>
              {loading ? <Loader2 size={13} className="spin" /> : <Search size={13} />}
              <span>{loading ? t.sources.indexLoading : t.sources.searchBtn}</span>
            </button>
            <button type="button" className="btn btn-ghost" onClick={() => runThunderstore(true)} disabled={loading}>
              <RefreshCw size={13} />
              <span>{t.sources.refreshIndex}</span>
            </button>
          </div>
          <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>{t.sources.communityHint}</p>
        </div>
      ) : null}

      {tab === 'github' ? (
        <div className="setting-group" style={{ padding: 12, display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            <div className="search-input-wrap" style={{ flex: 1, minWidth: 240 }}>
              <Search size={13} className="search-input-icon" />
              <input
                className="input"
                value={ghQuery}
                onChange={(e) => setGhQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') runGithub();
                }}
                placeholder={t.sources.searchGithub}
              />
            </div>
            <button type="button" className="btn btn-primary" onClick={runGithub} disabled={loading}>
              {loading ? <Loader2 size={13} className="spin" /> : <Github size={13} />}
              <span>{t.sources.searchBtn}</span>
            </button>
          </div>
          <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>{t.sources.githubHint}</p>
        </div>
      ) : null}

      {tab === 'nexus' ? (
        <div className="setting-group" style={{ padding: 12, display: 'flex', flexDirection: 'column', gap: 10 }}>
          {nexusKeyReady === false ? (
            <>
              <div style={{ fontWeight: 600 }}>{t.sources.nexusKeyMissing}</div>
              <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>{t.sources.nexusKeyHint}</p>
              <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                <button type="button" className="btn btn-sm btn-primary" onClick={onOpenSettings}>
                  <span>{t.nav.settings}</span>
                </button>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() =>
                    void openExternalUrl(
                      `https://www.nexusmods.com/${nexusGame.trim() || 'games'}`,
                    ).catch((err) => onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)))
                  }
                >
                  <ExternalLink size={12} />
                  <span>{t.sources.openNexusSite}</span>
                </button>
              </div>
            </>
          ) : (
            <>
              <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                <input
                  className="input"
                  style={{ flex: 1, minWidth: 160 }}
                  list="nexus-games"
                  value={nexusGame}
                  onChange={(e) => handleNexusGameInput(e.target.value)}
                  placeholder={t.sources.nexusGamePlaceholder}
                />
                <datalist id="nexus-games">
                  {nexusGamesList.map((game) => (
                    <option key={game.domain} value={game.domain}>
                      {game.name}
                    </option>
                  ))}
                </datalist>
                <select
                  className="select"
                  style={{ width: 'auto', padding: '6px 30px 6px 10px', fontSize: 12 }}
                  value={nexusMode}
                  onChange={(e) => setNexusMode(e.target.value as 'latest' | 'updated' | 'trending')}
                >
                  <option value="latest">{t.sources.modeLatest}</option>
                  <option value="updated">{t.sources.modeUpdated}</option>
                  <option value="trending">{t.sources.modeTrending}</option>
                </select>
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={runNexus}
                  disabled={loading || !nexusGame.trim()}
                >
                  {loading ? <Loader2 size={13} className="spin" /> : <Package size={13} />}
                  <span>{t.sources.load}</span>
                </button>
                <button type="button" className="btn btn-ghost" onClick={() => void loadNexusGames()}>
                  <RefreshCw size={13} />
                  <span>{t.sources.loadGames}</span>
                </button>
              </div>
              <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                <div className="search-input-wrap" style={{ flex: 1, minWidth: 200 }}>
                  <Search size={13} className="search-input-icon" />
                  <input
                    className="input"
                    value={nexusFilter}
                    onChange={(e) => setNexusFilter(e.target.value)}
                    placeholder={t.favorites.searchPlaceholder}
                  />
                </div>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() =>
                    void openExternalUrl(
                      `https://www.nexusmods.com/${nexusGame.trim()}/search/?gsearch=${encodeURIComponent(
                        nexusFilter.trim(),
                      )}`,
                    ).catch((err) => onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)))
                  }
                >
                  <ExternalLink size={12} />
                  <span>{t.sources.openNexusSite}</span>
                </button>
              </div>
            </>
          )}
        </div>
      ) : null}

      {tab === 'moddb' ? (
        <div className="setting-group" style={{ padding: 12, display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            <div className="search-input-wrap" style={{ flex: 1, minWidth: 240 }}>
              <Search size={13} className="search-input-icon" />
              <input
                className="input"
                value={moddbQuery}
                onChange={(e) => setModdbQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') runModdb();
                }}
                placeholder={t.sources.searchModdb}
              />
            </div>
            <button
              type="button"
              className="btn btn-primary"
              onClick={runModdb}
              disabled={loading || !moddbQuery.trim()}
            >
              {loading ? <Loader2 size={13} className="spin" /> : <Search size={13} />}
              <span>{t.sources.searchBtn}</span>
            </button>
          </div>
          <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>{t.sources.moddbHint}</p>
          <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>{t.sources.moddbCfHint}</p>
        </div>
      ) : null}

      {visibleItems.length === 0 ? (
        <div className="empty-state">
          <div className="empty-state-icon">
            <Package size={20} strokeWidth={1.65} />
          </div>
          <div className="empty-state-title">
            {loadedOnce ? t.sources.noResults : t.sources.emptyTitle}
          </div>
          <p className="empty-state-desc">{t.sources.emptyDesc}</p>
        </div>
      ) : (
        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'minmax(0, 1fr) 356px',
            gap: 18,
            alignItems: 'start',
          }}
        >
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div
              className="setting-group"
              style={{ padding: '8px 12px', display: 'flex', alignItems: 'center', gap: 8 }}
            >
              <span className="text-muted" style={{ fontSize: 11.5 }}>{t.sources.sortLabel}</span>
              <select
                className="select"
                style={{ width: 'auto', minWidth: 150, padding: '5px 30px 5px 10px', fontSize: 12 }}
                value={sortBy}
                onChange={(e) => setSortBy(e.target.value as SourceSort)}
              >
                {SORT_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {t.sources[opt.labelKey]}
                  </option>
                ))}
              </select>
              <span className="text-muted" style={{ fontSize: 11.5, marginLeft: 'auto' }}>
                {visibleItems.length}
              </span>
            </div>

            {visibleItems.map((item, idx) => {
              const isSelected =
                selectedItem?.source === item.source && selectedItem?.externalId === item.externalId;
              return (
                <motion.div
                  key={`${item.source}:${item.externalId}`}
                  initial={{ opacity: 0, y: 10 }}
                  animate={{ opacity: 1, y: 0 }}
                  transition={{ ...SPRING_SMOOTH, delay: Math.min(idx * 0.02, 0.2) }}
                  className="setting-group"
                  onClick={() => setSelectedItem(item)}
                  style={{
                    padding: 12,
                    display: 'flex',
                    gap: 12,
                    alignItems: 'flex-start',
                    cursor: 'pointer',
                    boxShadow: isSelected ? '0 0 0 1px var(--accent-steel)' : 'none',
                  }}
                >
                  <div
                    style={{
                      width: 72,
                      height: 72,
                      flexShrink: 0,
                      borderRadius: 'var(--radius-md)',
                      overflow: 'hidden',
                      backgroundColor: 'var(--bg-input)',
                      border: '1px solid var(--border-subtle)',
                    }}
                  >
                    {item.previewUrl ? (
                      <img
                        src={item.previewUrl}
                        alt=""
                        loading="lazy"
                        style={{ width: '100%', height: '100%', objectFit: 'cover' }}
                      />
                    ) : null}
                  </div>

                  <div style={{ flex: 1, minWidth: 0 }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                      <span style={{ fontWeight: 600 }}>{item.title}</span>
                      {item.version ? <span className="badge badge-accent">v{item.version}</span> : null}
                      {item.gameName ? (
                        <span className="text-muted" style={{ fontSize: 11.5 }}>{item.gameName}</span>
                      ) : null}
                    </div>
                    <div className="text-muted font-mono" style={{ fontSize: 11, marginTop: 3 }}>
                      {item.author ? `${item.author} · ` : ''}
                      {item.source === 'github'
                        ? `${formatDownloads(item.downloads)} ★`
                        : item.downloads > 0
                          ? `${formatDownloads(item.downloads)} ${t.sources.downloads}`
                          : null}
                      {item.updatedAt ? ` · ${t.sources.updated} ${formatIsoDate(item.updatedAt)}` : ''}
                    </div>
                    {item.summary ? (
                      <p
                        className="text-secondary"
                        style={{
                          fontSize: 12,
                          marginTop: 6,
                          marginBottom: 0,
                          display: '-webkit-box',
                          WebkitLineClamp: 2,
                          WebkitBoxOrient: 'vertical',
                          overflow: 'hidden',
                        }}
                      >
                        {item.summary}
                      </p>
                    ) : null}
                  </div>
                </motion.div>
              );
            })}
          </div>

          <aside
            className="setting-group"
            style={{
              padding: 14,
              display: 'flex',
              flexDirection: 'column',
              gap: 10,
              position: 'sticky',
              top: 12,
            }}
          >
            {selectedItem ? (
              <>
                <div style={{ display: 'flex', gap: 12, alignItems: 'flex-start' }}>
                  <div
                    style={{
                      width: 64,
                      height: 64,
                      flexShrink: 0,
                      borderRadius: 'var(--radius-md)',
                      overflow: 'hidden',
                      backgroundColor: 'var(--bg-input)',
                      border: '1px solid var(--border-subtle)',
                    }}
                  >
                    {selectedItem.previewUrl ? (
                      <img
                        src={selectedItem.previewUrl}
                        alt=""
                        style={{ width: '100%', height: '100%', objectFit: 'cover' }}
                      />
                    ) : null}
                  </div>
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontWeight: 600, fontSize: 13.5, lineHeight: 1.35 }}>
                      {selectedItem.title}
                    </div>
                    <div
                      className="text-muted font-mono"
                      style={{ fontSize: 11, marginTop: 4, wordBreak: 'break-all' }}
                    >
                      {selectedItem.externalId}
                    </div>
                  </div>
                </div>

                <div
                  style={{
                    display: 'grid',
                    gridTemplateColumns: '1fr 1fr',
                    gap: '10px 14px',
                    padding: '10px 0',
                    borderTop: '1px solid var(--border-subtle)',
                    borderBottom: '1px solid var(--border-subtle)',
                    fontSize: 12,
                  }}
                >
                  <div>
                    <div className="text-muted" style={{ fontSize: 11 }}>{t.sources.versionLabel}</div>
                    <div>{selectedItem.version ? `v${selectedItem.version}` : '--'}</div>
                  </div>
                  <div>
                    <div className="text-muted" style={{ fontSize: 11 }}>{t.sources.downloads}</div>
                    <div>{formatDownloads(selectedItem.downloads)}</div>
                  </div>
                  <div>
                    <div className="text-muted" style={{ fontSize: 11 }}>{t.sources.updated}</div>
                    <div>{formatIsoDate(selectedItem.updatedAt)}</div>
                  </div>
                  <div>
                    <div className="text-muted" style={{ fontSize: 11 }}>{t.sources.community}</div>
                    <div className="truncate" title={selectedItem.gameName}>
                      {selectedItem.gameName || '--'}
                    </div>
                  </div>
                </div>

                <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => void handleSave(selectedItem)}
                  >
                    <Star size={12} />
                    <span>{t.favorites.saveBtn}</span>
                  </button>
                  {selectedItem.downloadUrl ? (
                    <button
                      type="button"
                      className="btn btn-sm btn-primary"
                      onClick={() => {
                        setInstallItem(selectedItem);
                        if (installDir) {
                          window.localStorage.setItem('swd.sources.installDir', installDir);
                        }
                      }}
                    >
                      <Download size={12} />
                      <span>{t.sources.installBtn}</span>
                    </button>
                  ) : null}
                  {selectedItem.pageUrl ? (
                    <button
                      type="button"
                      className="btn btn-sm btn-ghost"
                      onClick={() =>
                        void openExternalUrl(selectedItem.pageUrl).catch((err) =>
                          onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                        )
                      }
                    >
                      <ExternalLink size={12} />
                      <span>{t.sources.open}</span>
                    </button>
                  ) : null}
                </div>

                <div>
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      gap: 8,
                      marginBottom: 6,
                    }}
                  >
                    <span className="text-muted" style={{ fontSize: 11 }}>
                      {showTranslated ? t.browser.machineTranslated : t.browser.descriptionLabel}
                    </span>
                    <button
                      type="button"
                      className="btn btn-xs btn-ghost"
                      disabled={translatingItem}
                      onClick={handleToggleTranslation}
                    >
                      {translatingItem ? (
                        <Loader2 size={11} className="spin" />
                      ) : (
                        <Languages size={11} />
                      )}
                      <span>
                        {translatingItem
                          ? t.browser.translating
                          : showTranslated
                            ? t.browser.showOriginal
                            : t.browser.translateBtn}
                      </span>
                    </button>
                  </div>
                  <div
                    className="selectable text-secondary"
                    style={{
                      maxHeight: 300,
                      overflowY: 'auto',
                      padding: 11,
                      borderRadius: 'var(--radius-md)',
                      backgroundColor: 'var(--bg-input)',
                      border: '1px solid var(--border-subtle)',
                      fontSize: 12,
                      lineHeight: 1.55,
                      whiteSpace: 'pre-wrap',
                      wordBreak: 'break-word',
                    }}
                  >
                    {showTranslated && translatedText ? translatedText : selectedItem.summary || '--'}
                  </div>
                </div>
              </>
            ) : (
              <p className="text-muted" style={{ fontSize: 12, margin: 0, lineHeight: 1.6 }}>
                {t.sources.detailHint}
              </p>
            )}
          </aside>
        </div>
      )}
    </div>
  );
}
