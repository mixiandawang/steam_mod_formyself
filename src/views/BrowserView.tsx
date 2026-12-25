import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import {
  AlertTriangle,
  ChevronLeft,
  ChevronRight,
  Compass,
  Download,
  ExternalLink,
  HardDrive,
  Layers,
  Languages,
  Loader2,
  Package,
  Search,
  Star,
  Tag,
} from 'lucide-react';
import { formatTemplate, useI18n } from '../i18n';
import { Bbcode } from '../components/Bbcode';
import { DependencyPicker, type DependencyPickerItem } from '../components/DependencyPicker';
import { bbcodeToPlain } from '../lib/bbcode';
import { EASE_OUT_EXPO, handleGlassSpotlightMove, SPRING_SMOOTH, SPRING_SNAPPY } from '../lib/motion';
import {
  addFavorite,
  browseWorkshop,
  formatBytes,
  formatErrorMessage,
  formatUnixTime,
  openExternalUrl,
  parseAndResolveInputs,
  searchGames,
  translateText,
  workshopItemDetails,
} from '../lib/tauri';
import type {
  BrowserViewProps,
  DependencyNode,
  EnqueueItemRequest,
  GameSearchHit,
  InstalledMod,
  WorkshopBrowseResult,
  WorkshopItemDetails,
  WorkshopSort,
} from '../types/contracts';

const SORT_OPTIONS: Array<{ value: WorkshopSort; labelKey: 'sortTrend' | 'sortRecent' | 'sortTopRated' | 'sortSubscribed' }> = [  { value: 'trend', labelKey: 'sortTrend' },
  { value: 'mostrecent', labelKey: 'sortRecent' },
  { value: 'toprated', labelKey: 'sortTopRated' },
  { value: 'mostsubscribed', labelKey: 'sortSubscribed' },
];

const RECENT_GAMES_KEY = 'swd.browser.recentGames';
const RECENT_GAMES_LIMIT = 8;

const ANON_FAIL_APP_IDS_KEY = 'swd.anonFailAppIds';
const ANON_FAIL_EVENT = 'swd:anon-fail-updated';

const EXTERNAL_LINKS_LIMIT = 6;
const STEAM_HOST_FRAGMENTS = [
  'steamcommunity.com',
  'steampowered.com',
  'steamstatic.com',
  'steamusercontent.com',
  'steampp',
  's.team',
];

interface RecentGame {
  appId: number;
  name: string;
}

function loadRecentGames(): RecentGame[] {
  try {
    const raw = window.localStorage.getItem(RECENT_GAMES_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter(
        (entry): entry is RecentGame =>
          Boolean(entry) &&
          typeof (entry as RecentGame).appId === 'number' &&
          typeof (entry as RecentGame).name === 'string',
      )
      .slice(0, RECENT_GAMES_LIMIT);
  } catch {
    return [];
  }
}

function loadAnonFailAppIds(): number[] {
  try {
    const raw = window.localStorage.getItem(ANON_FAIL_APP_IDS_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (value): value is number => typeof value === 'number' && Number.isFinite(value) && value > 0,
    );
  } catch {
    return [];
  }
}

/// Collects http(s) links from a Workshop description (plain or BBCode), dropping
/// Steam's own hosts so only third-party distribution pages remain.
function extractExternalLinks(description: string): string[] {
  const matches = description.match(/https?:\/\/[^\s[\]<>"'`]+/gi) ?? [];
  const links: string[] = [];
  const seen = new Set<string>();
  for (const match of matches) {
    const url = match.replace(/[),.;:!?]+$/, '');
    if (!url) continue;
    let hostname: string;
    try {
      hostname = new URL(url).hostname.toLowerCase();
    } catch {
      continue;
    }
    if (STEAM_HOST_FRAGMENTS.some((fragment) => hostname.includes(fragment))) continue;
    const key = url.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    links.push(url);
    if (links.length >= EXTERNAL_LINKS_LIMIT) break;
  }
  return links;
}

function displayHost(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./i, '');
  } catch {
    return url;
  }
}

export function BrowserView({
  profiles,
  appMappings,
  installedMods,
  pendingGame,
  onPendingGameConsumed,
  onQueueItem,
  onOpenCollection,
  onQueueDependencies,
  onSearchInSources,
  onNotify,
}: BrowserViewProps) {
  const { t } = useI18n();

  const sortedProfiles = useMemo(
    () => [...profiles].sort((a, b) => a.name.localeCompare(b.name)),
    [profiles],
  );

  const defaultAppId = useMemo(() => {
    if (appMappings.length > 0) return appMappings[0].appId;
    if (sortedProfiles.length > 0) return sortedProfiles[0].appId;
    return 602960;
  }, [appMappings, sortedProfiles]);

  // Default to a free-form AppID: the dropdown is a shortcut, not a preset list.
  const [selectedProfileAppId, setSelectedProfileAppId] = useState<string>('__custom__');
  const [customAppId, setCustomAppId] = useState<string>(String(defaultAppId));
  const [recentGames, setRecentGames] = useState<RecentGame[]>(() => loadRecentGames());
  const userTouchedGameRef = useRef(false);

  const rememberGame = useCallback((appId: number, name: string) => {
    if (!Number.isFinite(appId) || appId <= 0) return;
    const label = name.trim() || `AppID ${appId}`;
    setRecentGames((prev) => {
      const next = [{ appId, name: label }, ...prev.filter((entry) => entry.appId !== appId)].slice(
        0,
        RECENT_GAMES_LIMIT,
      );
      try {
        window.localStorage.setItem(RECENT_GAMES_KEY, JSON.stringify(next));
      } catch {
        /* storage may be unavailable; the in-memory list still works */
      }
      return next;
    });
  }, []);

  useEffect(() => {
    if (userTouchedGameRef.current) return;
    if (sortedProfiles.length === 0 && appMappings.length === 0) return;
    const nextStr = String(defaultAppId);
    setCustomAppId(nextStr);
  }, [defaultAppId, sortedProfiles, appMappings.length]);
  const [searchText, setSearchText] = useState('');
  const [sort, setSort] = useState<WorkshopSort>('trend');
  const [requiredTag, setRequiredTag] = useState('');
  const [page, setPage] = useState(1);
  const [gameQuery, setGameQuery] = useState('');
  const [gameHits, setGameHits] = useState<GameSearchHit[]>([]);
  const [searchingGames, setSearchingGames] = useState(false);
  const [translations, setTranslations] = useState<Record<string, string>>({});
  const [translating, setTranslating] = useState(false);
  const [showingTranslation, setShowingTranslation] = useState(false);

  const [loading, setLoading] = useState(false);
  const [result, setResult] = useState<WorkshopBrowseResult | null>(null);
  const [browseError, setBrowseError] = useState<string | null>(null);
  const [selectedItem, setSelectedItem] = useState<WorkshopItemDetails | null>(null);
  /// Item whose long description has already been resolved (or failed to resolve).
  const [fullDetailsId, setFullDetailsId] = useState<string | null>(null);
  const [busyActionId, setBusyActionId] = useState<string | null>(null);
  const [anonFailAppIds, setAnonFailAppIds] = useState<number[]>(() => loadAnonFailAppIds());

  const [localOpen, setLocalOpen] = useState(false);
  const [hoveredCardTitleId, setHoveredCardTitleId] = useState<string | null>(null);
  // Dependencies of the selected MOD, waiting for the user to pick which ones to queue.
  const [dependencyPicker, setDependencyPicker] = useState<{
    rootId: string;
    nodes: DependencyNode[];
    items: DependencyPickerItem[];
  } | null>(null);

  const effectiveAppId = useMemo(() => {
    if (selectedProfileAppId === '__custom__') {
      const parsed = Number.parseInt(customAppId.trim(), 10);
      return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
    }
    const parsed = Number.parseInt(selectedProfileAppId, 10);
    return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
  }, [selectedProfileAppId, customAppId]);

  // Installed MODs for the selected game, narrowed by whatever is typed in the search box.
  const localMatches = useMemo<InstalledMod[]>(() => {
    const needle = searchText.trim().toLowerCase();
    return installedMods
      .filter((mod) => effectiveAppId > 0 && mod.appId === effectiveAppId)
      .filter(
        (mod) =>
          !needle ||
          mod.title.toLowerCase().includes(needle) ||
          mod.author.toLowerCase().includes(needle),
      );
  }, [installedMods, searchText, effectiveAppId]);

  // The game picker only lists what was searched recently (max 8) instead of every preset.
  const gameOptions = useMemo<RecentGame[]>(() => {
    const list = [...recentGames];
    const currentId = Number.parseInt(selectedProfileAppId, 10);
    if (Number.isFinite(currentId) && currentId > 0 && !list.some((entry) => entry.appId === currentId)) {
      const profile = sortedProfiles.find((item) => item.appId === currentId);
      list.unshift({ appId: currentId, name: profile?.name ?? `AppID ${currentId}` });
    }
    return list;
  }, [recentGames, selectedProfileAppId, sortedProfiles]);

  const runSearch = async (targetPage: number, appIdOverride?: number, gameName?: string) => {
    const appId = appIdOverride ?? effectiveAppId;
    if (appId <= 0 || loading) return;
    setLoading(true);
    setBrowseError(null);
    try {
      const res = await browseWorkshop({
        appId,
        searchText: searchText.trim(),
        sort,
        page: targetPage,
        requiredTag: requiredTag.trim() ? requiredTag.trim() : null,
      });
      setResult(res);
      setPage(res.page);
      const knownName =
        gameName ??
        sortedProfiles.find((profile) => profile.appId === appId)?.name ??
        recentGames.find((entry) => entry.appId === appId)?.name ??
        `AppID ${appId}`;
      rememberGame(appId, knownName);
      setSelectedItem((prev) => {
        if (prev) {
          const match = res.items.find((i) => i.publishedFileId === prev.publishedFileId);
          if (match) return match;
        }
        return res.items[0] ?? null;
      });
    } catch (err) {
      const message = formatErrorMessage(err);
      setBrowseError(message);
      onNotify('error', t.toasts.errorPrefix, message);
    } finally {
      setLoading(false);
    }
  };

  const handleSearchSubmit = async (e: FormEvent) => {
    e.preventDefault();
    await runSearch(1);
  };

  const handleFindGames = async () => {
    const term = gameQuery.trim();
    if (!term || searchingGames) return;
    setSearchingGames(true);
    try {
      setGameHits(await searchGames(term));
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setSearchingGames(false);
    }
  };

  // Jumped in from the games tab: preselect the mapped game and search right away.
  useEffect(() => {
    if (!pendingGame) return;
    const { appId, name } = pendingGame;
    const matched = sortedProfiles.find((p) => p.appId === appId);
    userTouchedGameRef.current = true;
    setCustomAppId(String(appId));
    setSelectedProfileAppId(matched ? String(matched.appId) : '__custom__');
    setSearchText('');
    setRequiredTag('');
    setPage(1);
    setSelectedItem(null);
    void runSearch(1, appId, name);
    onPendingGameConsumed();
  }, [pendingGame]);

  const handleJumpToSources = () => {
    const label =
      gameOptions.find((option) => option.appId === effectiveAppId)?.name ??
      `AppID ${effectiveAppId}`;
    onSearchInSources(label);
  };

  const handlePickGame = (hit: GameSearchHit) => {
    userTouchedGameRef.current = true;
    setSelectedProfileAppId('__custom__');
    setCustomAppId(String(hit.appId));
    setGameHits([]);
    setGameQuery('');
    void runSearch(1, hit.appId, hit.name);
  };

  const handleSaveFavorite = async (item: WorkshopItemDetails) => {
    const game = sortedProfiles.find((profile) => profile.appId === item.appId);
    try {
      await addFavorite({
        source: 'steam',
        externalId: item.publishedFileId,
        appId: item.appId,
        gameName: game?.name ?? `AppID ${item.appId}`,
        title: item.title,
        author: item.author,
        previewUrl: item.previewUrl,
        pageUrl: `https://steamcommunity.com/sharedfiles/filedetails/?id=${item.publishedFileId}`,
        tags: item.tags,
        remoteTimeUpdated: item.timeUpdated,
      });
      onNotify('success', t.favorites.saved);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const translatedDescription = selectedItem
    ? translations[selectedItem.publishedFileId] ?? ''
    : '';

  useEffect(() => {
    setShowingTranslation(false);
  }, [selectedItem?.publishedFileId]);

  // Browse rows only carry the one-line blurb from QueryFiles; pull the long
  // description that the Workshop page shows as soon as an item is opened.
  useEffect(() => {
    const item = selectedItem;
    if (!item) {
      setFullDetailsId(null);
      return;
    }
    let cancelled = false;
    void (async () => {
      try {
        const full = await workshopItemDetails(item.publishedFileId);
        if (cancelled || !full.description.trim()) return;
        setSelectedItem((prev) =>
          prev && prev.publishedFileId === item.publishedFileId
            ? { ...prev, description: full.description }
            : prev,
        );
      } catch {
        // Keep the short blurb when the details endpoint cannot be reached.
      } finally {
        if (!cancelled) setFullDetailsId(item.publishedFileId);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [selectedItem?.publishedFileId]);

  // Translate the visible description automatically, once per item. Results are
  // cached by the backend, so revisiting an item costs no extra request.
  useEffect(() => {
    const item = selectedItem;
    if (!item || fullDetailsId !== item.publishedFileId) return;
    const id = item.publishedFileId;
    if (!item.description.trim() || translations[id]) return;
    let cancelled = false;
    void (async () => {
      try {
        const plain = bbcodeToPlain(item.description);
        if (!plain.trim()) return;
        const result = await translateText(plain);
        if (cancelled || !result.trim()) return;
        setTranslations((prev) => ({ ...prev, [id]: result }));
        setShowingTranslation(true);
      } catch {
        // The manual translate button stays available for a retry.
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [selectedItem?.publishedFileId, selectedItem?.description, fullDetailsId, translations]);

  const handleToggleTranslation = async () => {
    if (!selectedItem) return;
    const id = selectedItem.publishedFileId;

    if (showingTranslation) {
      setShowingTranslation(false);
      return;
    }

    if (translations[id]) {
      setShowingTranslation(true);
      return;
    }

    setTranslating(true);
    try {
      const plain = bbcodeToPlain(selectedItem.description).slice(0, 4000);
      const result = await translateText(plain);
      if (!result.trim()) {
        throw new Error('Empty translation result');
      }
      setTranslations((prev) => ({ ...prev, [id]: result }));
      setShowingTranslation(true);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setTranslating(false);
    }
  };

  const handleQueue = async (item: WorkshopItemDetails) => {
    setBusyActionId(item.publishedFileId);
    try {
      await onQueueItem(item);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setBusyActionId(null);
    }
  };

  const handleInspect = async (item: WorkshopItemDetails) => {
    setBusyActionId(item.publishedFileId);
    try {
      if (item.isCollection) {
        await onOpenCollection(item.publishedFileId);
        return;
      }
      // Dependencies are never queued blindly: resolve them, then let the user pick.
      const batch = await parseAndResolveInputs(item.publishedFileId);
      const dependencies = batch.allItems.filter(
        (node) => node.publishedFileId !== item.publishedFileId,
      );
      if (dependencies.length === 0) {
        onNotify('info', t.browser.noDependencies);
        return;
      }
      const installedIds = new Set(installedMods.map((mod) => mod.publishedFileId));
      setDependencyPicker({
        rootId: item.publishedFileId,
        nodes: dependencies,
        items: dependencies.map((node) => ({
          publishedFileId: node.publishedFileId,
          title: node.title,
          appId: node.appId,
          installed: installedIds.has(node.publishedFileId),
        })),
      });
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setBusyActionId(null);
    }
  };

  const handleConfirmDependencies = async (selected: DependencyPickerItem[]) => {
    const pending = dependencyPicker;
    if (!pending) return;
    const nodeById = new Map(pending.nodes.map((node) => [node.publishedFileId, node]));
    const requests: EnqueueItemRequest[] = [];
    for (const picked of selected) {
      if (picked.installed) continue;
      const node = nodeById.get(picked.publishedFileId);
      if (!node) continue;
      requests.push({
        publishedFileId: node.publishedFileId,
        appId: node.appId,
        title: node.title,
        author: '',
        previewUrl: node.previewUrl,
        fileUrl: node.fileUrl,
        fileSize: node.fileSize,
        timeUpdated: 0,
        dependencyOf: pending.rootId,
      });
    }
    setDependencyPicker(null);
    if (requests.length === 0) return;
    try {
      await onQueueDependencies(requests);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handleOpenSteam = async (publishedFileId: string) => {
    try {
      await openExternalUrl(`https://steamcommunity.com/sharedfiles/filedetails/?id=${publishedFileId}`);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handleOpenExternalLink = async (url: string) => {
    try {
      await openExternalUrl(url);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const mappedAppSet = useMemo(() => new Set(appMappings.map((m) => m.appId)), [appMappings]);

  // The Queue tab records appids whose anonymous download failed; mirror that list here.
  useEffect(() => {
    const reload = () => setAnonFailAppIds(loadAnonFailAppIds());
    window.addEventListener('storage', reload);
    window.addEventListener(ANON_FAIL_EVENT, reload);
    return () => {
      window.removeEventListener('storage', reload);
      window.removeEventListener(ANON_FAIL_EVENT, reload);
    };
  }, []);

  const showAnonHint = effectiveAppId > 0 && anonFailAppIds.includes(effectiveAppId);

  const externalLinks = useMemo(
    () => (selectedItem ? extractExternalLinks(selectedItem.description) : []),
    [selectedItem],
  );

  return (
    <div className="page-shell-wide">
      {/* Header */}
      <div className="page-header">
        <div>
          <h1 className="page-title">{t.browser.title}</h1>
          <p className="page-subtitle">{t.browser.subtitle}</p>
        </div>

        {result && (
          <span className={`badge ${result.usedApiKey ? 'badge-accent' : ''}`}>
            <span>{result.usedApiKey ? t.browser.modeApiKey : t.browser.modeScraper}</span>
          </span>
        )}
      </div>

      {/* Clean 2-Tier Search & Filter Bar */}
      <form
        onSubmit={handleSearchSubmit}
        className="setting-group glass-spotlight"
        onMouseMove={handleGlassSpotlightMove}
      >
        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'minmax(200px, 260px) 1fr auto',
            gap: 10,
            padding: '12px 14px',
            alignItems: 'center',
          }}
        >
          <select
            className="select"
            aria-label={t.browser.gameSelectLabel}
            value={selectedProfileAppId}
            onChange={(e) => {
              const val = e.target.value;
              userTouchedGameRef.current = true;
              setSelectedProfileAppId(val);
              if (val !== '__custom__') {
                setCustomAppId(val);
              }
            }}
          >
            {gameOptions.length === 0 ? (
              <option value="" disabled>
                {t.browser.recentGamesEmpty}
              </option>
            ) : (
              gameOptions.map((game) => (
                <option key={game.appId} value={String(game.appId)}>
                  {game.name} ({game.appId}){mappedAppSet.has(game.appId) ? ' •' : ''}
                </option>
              ))
            )}
            <option value="__custom__">{t.browser.customAppIdLabel}</option>
          </select>

          <div className="search-input-wrap">
            <Search size={14} className="search-input-icon" />
            <input
              type="text"
              className="input"
              value={searchText}
              onChange={(e) => setSearchText(e.target.value)}
              placeholder={t.browser.searchPlaceholder}
            />
          </div>

          <button
            type="submit"
            className="btn btn-primary"
            disabled={loading || effectiveAppId <= 0}
          >
            {loading ? <Loader2 size={14} className="spin" /> : <Search size={14} />}
            <span>{loading ? t.browser.searching : t.browser.searchBtn}</span>
          </button>
        </div>

        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 12,
            flexWrap: 'wrap',
            padding: '9px 14px',
            backgroundColor: 'rgba(255, 255, 255, 0.018)',
            borderTop: '1px solid var(--border-subtle)',
          }}
        >
          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
            <div className="search-input-wrap" style={{ width: 210 }}>
              <Search size={12.5} className="search-input-icon" />
              <input
                type="text"
                className="input"
                style={{ padding: '5px 10px 5px 30px', fontSize: 12 }}
                value={gameQuery}
                onChange={(e) => setGameQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    void handleFindGames();
                  }
                }}
                placeholder={t.browser.gameNamePlaceholder}
              />
            </div>
            <button
              type="button"
              className="btn btn-sm"
              onClick={handleFindGames}
              disabled={searchingGames}
            >
              {searchingGames ? <Loader2 size={12} className="spin" /> : <Search size={12} />}
              <span>{t.browser.gameNameSearchBtn}</span>
            </button>
          </div>

          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
            <span className="text-muted" style={{ fontSize: 11.5 }}>{t.browser.sortLabel}</span>
            <select
              className="select"
              style={{ width: 'auto', minWidth: 175, padding: '5px 30px 5px 10px', fontSize: 12 }}
              value={sort}
              onChange={(e) => setSort(e.target.value as WorkshopSort)}
            >
              {SORT_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {t.browser[opt.labelKey]}
                </option>
              ))}
            </select>
          </div>

          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, width: 170 }}>
            <span className="text-muted" style={{ fontSize: 11.5, whiteSpace: 'nowrap' }}>AppID</span>
            <input
              type="number"
              min={1}
              className="input font-mono"
              style={{ padding: '5px 9px', fontSize: 12 }}
              value={customAppId}
              onChange={(e) => {
                const rawVal = e.target.value;
                userTouchedGameRef.current = true;
                setCustomAppId(rawVal);
                const matched = sortedProfiles.find((p) => String(p.appId) === rawVal.trim());
                setSelectedProfileAppId(matched ? String(matched.appId) : '__custom__');
              }}
            />
          </div>

          <div className="search-input-wrap" style={{ width: 200 }}>
            <Tag size={12.5} className="search-input-icon" />
            <input
              type="text"
              className="input"
              style={{ padding: '5px 10px 5px 30px', fontSize: 12 }}
              value={requiredTag}
              onChange={(e) => setRequiredTag(e.target.value)}
              placeholder={t.browser.tagPlaceholder}
            />
          </div>
        </div>

        {gameHits.length > 0 && (
          <div
            style={{
              display: 'flex',
              flexWrap: 'wrap',
              gap: 6,
              padding: '0 14px 10px',
            }}
          >
            {gameHits.map((hit) => (
              <button
                key={hit.appId}
                type="button"
                className="badge badge-accent"
                style={{ cursor: 'pointer' }}
                onClick={() => handlePickGame(hit)}
              >
                {hit.name} ({hit.appId})
              </button>
            ))}
          </div>
        )}
      </form>

      {/* Local search: filter the MODs already installed for the selected game */}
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
          localMatches.length === 0 ? (
            <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>{t.localMods.empty}</p>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6, maxHeight: 260, overflowY: 'auto' }}>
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
                      {mod.author || '--'} · v{mod.installedVersion}
                    </div>
                  </div>
                  <div className="text-muted truncate" style={{ fontSize: 10.5, maxWidth: 240 }} title={mod.installPath}>
                    {mod.installPath}
                  </div>
                </div>
              ))}
            </div>
          )
        ) : null}
      </div>

      {/* Persisted error banner: the toast disappears in seconds while this hint is long */}
      {browseError ? (
        <div className="callout callout-danger" style={{ alignItems: 'flex-start' }}>
          <AlertTriangle size={15} style={{ flexShrink: 0, marginTop: 1 }} />
          <span style={{ fontSize: 12, lineHeight: 1.55, wordBreak: 'break-word' }}>{browseError}</span>
          <button type="button" className="btn btn-sm" style={{ marginLeft: 'auto' }} onClick={handleJumpToSources}>
            <Search size={12} />
            <span>{t.browser.searchOnSources}</span>
          </button>
        </div>
      ) : null}

      {/* Main Content: Grid + Sticky Preview Drawer */}
      {!result || result.items.length === 0 ? (
        <div className="empty-state">
          <div className="empty-state-icon">
            <Compass size={20} strokeWidth={1.65} />
          </div>
          <div className="empty-state-title">
            {result ? t.browser.noResults : t.browser.emptyTitle}
          </div>
          <p className="empty-state-desc">
            {result ? t.browser.trySourcesHint : t.browser.emptyDesc}
          </p>
          {result ? (
            <button
              type="button"
              className="btn btn-sm"
              style={{ marginTop: 10 }}
              onClick={handleJumpToSources}
            >
              <Search size={12} />
              <span>{t.browser.searchOnSources}</span>
            </button>
          ) : null}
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
          {/* Workshop Cards Grid */}
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            {showAnonHint ? (
              <div className="callout callout-warning" style={{ alignItems: 'flex-start' }}>
                <AlertTriangle size={15} style={{ flexShrink: 0, marginTop: 1 }} />
                <span style={{ fontSize: 12, lineHeight: 1.55, wordBreak: 'break-word' }}>
                  {t.browser.anonDownloadHint}
                </span>
                <button
                  type="button"
                  className="btn btn-sm"
                  style={{ marginLeft: 'auto', flexShrink: 0 }}
                  onClick={handleJumpToSources}
                >
                  <Search size={12} />
                  <span>{t.browser.searchOnSources}</span>
                </button>
              </div>
            ) : null}
            <div
              style={{
                display: 'grid',
                gridTemplateColumns: 'repeat(3, minmax(0, 1fr))',
                gap: 12,
              }}
            >
              {result.items.map((item, idx) => {
                const isSelected = selectedItem?.publishedFileId === item.publishedFileId;
                const isBusy = busyActionId === item.publishedFileId;
                return (
                  <motion.div
                    key={item.publishedFileId}
                    initial={{ opacity: 0, y: 12, scale: 0.975 }}
                    animate={{ opacity: 1, y: 0, scale: 1 }}
                    transition={{
                      ...SPRING_SMOOTH,
                      delay: Math.min(idx * 0.024, 0.28),
                    }}
                    whileHover={{ y: -3, transition: SPRING_SNAPPY }}
                    whileTap={{ scale: 0.985, transition: SPRING_SNAPPY }}
                    className={`workshop-card glass-spotlight ${isSelected ? 'selected' : ''}`}
                    onMouseMove={handleGlassSpotlightMove}
                    onClick={() => setSelectedItem(item)}
                  >
                    <div className="workshop-card-media">
                      {item.previewUrl ? (
                        <img src={item.previewUrl} alt="" loading="lazy" />
                      ) : (
                        <div
                          style={{
                            width: '100%',
                            height: '100%',
                            display: 'flex',
                            alignItems: 'center',
                            justifyContent: 'center',
                            color: 'var(--text-muted)',
                          }}
                        >
                          <Package size={24} strokeWidth={1.4} />
                        </div>
                      )}

                      {item.isCollection && (
                        <span
                          className="badge badge-accent"
                          style={{ position: 'absolute', top: 8, left: 8, zIndex: 2 }}
                        >
                          {t.collectionModal.collectionBadge}
                        </span>
                      )}

                      <button
                        type="button"
                        className="btn btn-xs btn-primary workshop-card-quick"
                        disabled={isBusy}
                        onClick={(e) => {
                          e.stopPropagation();
                          void handleQueue(item);
                        }}
                      >
                        {isBusy ? (
                          <Loader2 size={11.5} className="spin" />
                        ) : item.isCollection ? (
                          <Layers size={11.5} />
                        ) : (
                          <Download size={11.5} />
                        )}
                        <span>{item.isCollection ? t.collectionModal.collectionBadge : t.browser.queueShort}</span>
                      </button>
                    </div>

                    <div style={{ padding: '11px 12px 12px', display: 'flex', flexDirection: 'column', gap: 6, flex: 1 }}>
                      <button
                        type="button"
                        className="line-clamp-2"
                        title={item.title}
                        onClick={(e) => {
                          e.stopPropagation();
                          setSelectedItem(item);
                        }}
                        onMouseEnter={() => setHoveredCardTitleId(item.publishedFileId)}
                        onMouseLeave={() =>
                          setHoveredCardTitleId((prev) =>
                            prev === item.publishedFileId ? null : prev,
                          )
                        }
                        style={{
                          display: '-webkit-box',
                          padding: 0,
                          border: 'none',
                          background: 'none',
                          textAlign: 'left',
                          font: 'inherit',
                          fontWeight: 600,
                          fontSize: 13,
                          lineHeight: 1.35,
                          color: 'var(--text-primary)',
                          cursor: 'pointer',
                          textDecoration:
                            hoveredCardTitleId === item.publishedFileId ? 'underline' : 'none',
                        }}
                      >
                        {item.title || `Workshop #${item.publishedFileId}`}
                      </button>

                      <div className="text-secondary truncate" style={{ fontSize: 11.5 }}>
                        {item.author || '--'}
                      </div>

                      <div
                        className="font-mono text-muted"
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'space-between',
                          gap: 6,
                          fontSize: 11,
                          marginTop: 'auto',
                          paddingTop: 6,
                          borderTop: '1px solid var(--border-subtle)',
                        }}
                      >
                        <span>{item.fileSize > 0 ? formatBytes(item.fileSize) : '--'}</span>
                        <span>{item.subscriptions.toLocaleString()} {t.browser.subscribers}</span>
                        <span
                          className={item.fileUrl ? 'text-success' : 'text-accent'}
                          style={{ fontWeight: 600 }}
                        >
                          {item.fileUrl ? t.collectionModal.httpTag : 'CMD'}
                        </span>
                      </div>
                    </div>
                  </motion.div>
                );
              })}
            </div>

            {/* Clean Pagination */}
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
              <button
                type="button"
                className="btn btn-sm"
                disabled={loading || page <= 1}
                onClick={() => runSearch(page - 1)}
              >
                <ChevronLeft size={14} />
                <span>{t.browser.prevPage}</span>
              </button>

              <span className="font-mono text-secondary" style={{ fontSize: 12 }}>
                {formatTemplate(t.browser.pageLabel, { page })}
              </span>

              <button
                type="button"
                className="btn btn-sm"
                disabled={loading || !result.hasNextPage}
                onClick={() => runSearch(page + 1)}
              >
                <span>{t.browser.nextPage}</span>
                <ChevronRight size={14} />
              </button>
            </div>
          </div>

          {/* Sticky Inspector Drawer */}
          <aside
            className="panel"
            style={{
              position: 'sticky',
              top: 0,
              overflowY: 'auto',
              maxHeight: 'calc(100vh - 190px)',
            }}
          >
            <AnimatePresence mode="wait">
            {!selectedItem ? (
              <motion.div
                key="empty-preview"
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                transition={{ duration: 0.14 }}
                className="panel-body text-muted"
                style={{ textAlign: 'center', padding: '48px 18px' }}
              >
                {t.browser.noPreviewSelected}
              </motion.div>
            ) : (
              <motion.div
                key={selectedItem.publishedFileId}
                initial={{ opacity: 0, y: 8 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -6 }}
                transition={{ duration: 0.18, ease: EASE_OUT_EXPO }}
              >
                {selectedItem.previewUrl && (
                  <div style={{ aspectRatio: '16 / 9', backgroundColor: '#090B0E', borderBottom: '1px solid var(--border-subtle)', overflow: 'hidden' }}>
                    <img
                      src={selectedItem.previewUrl}
                      alt=""
                      style={{ width: '100%', height: '100%', objectFit: 'cover', display: 'block' }}
                    />
                  </div>
                )}

                <div className="panel-body" style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                  <div>
                    <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 8 }}>
                      <h2 style={{ margin: 0, fontSize: 15, fontWeight: 600, letterSpacing: '-0.015em', color: 'var(--text-primary)', lineHeight: 1.35 }}>
                        {selectedItem.title}
                      </h2>
                      {selectedItem.isCollection && (
                        <span className="badge badge-accent">{t.collectionModal.collectionBadge}</span>
                      )}
                    </div>
                    <div className="font-mono text-muted" style={{ fontSize: 11.5, marginTop: 5 }}>
                      #{selectedItem.publishedFileId} · AppID {selectedItem.appId}
                      {selectedItem.author ? ` · ${selectedItem.author}` : ''}
                    </div>
                  </div>

                  {/* Clean Spec Matrix */}
                  <div
                    style={{
                      display: 'grid',
                      gridTemplateColumns: '1fr 1fr',
                      gap: '10px 14px',
                      padding: '12px 0',
                      borderTop: '1px solid var(--border-subtle)',
                      borderBottom: '1px solid var(--border-subtle)',
                      fontSize: 12,
                    }}
                  >
                    <div>
                      <div className="text-muted" style={{ fontSize: 11, marginBottom: 2 }}>{t.browser.fileSize}</div>
                      <div className="font-mono" style={{ fontWeight: 500 }}>{selectedItem.fileSize > 0 ? formatBytes(selectedItem.fileSize) : '--'}</div>
                    </div>
                    <div>
                      <div className="text-muted" style={{ fontSize: 11, marginBottom: 2 }}>{t.browser.updated}</div>
                      <div className="font-mono" style={{ fontWeight: 500 }}>{formatUnixTime(selectedItem.timeUpdated)}</div>
                    </div>
                    <div>
                      <div className="text-muted" style={{ fontSize: 11, marginBottom: 2 }}>{t.browser.subscriptions}</div>
                      <div className="font-mono" style={{ fontWeight: 500 }}>{selectedItem.subscriptions.toLocaleString()}</div>
                    </div>
                    <div>
                      <div className="text-muted" style={{ fontSize: 11, marginBottom: 2 }}>{t.browser.downloadPath}</div>
                      <div className={selectedItem.fileUrl ? 'text-success' : 'text-accent'} style={{ fontWeight: 500, fontSize: 11.5 }}>
                        {selectedItem.fileUrl ? t.browser.pathHttp : t.browser.pathSteamcmd}
                      </div>
                    </div>
                  </div>

                  {/* Primary & Secondary Actions */}
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                    <button
                      type="button"
                      className="btn btn-primary"
                      style={{ height: 35 }}
                      disabled={busyActionId === selectedItem.publishedFileId}
                      onClick={() => handleQueue(selectedItem)}
                    >
                      {busyActionId === selectedItem.publishedFileId ? (
                        <Loader2 size={14} className="spin" />
                      ) : selectedItem.isCollection ? (
                        <Layers size={14} />
                      ) : (
                        <Download size={14} />
                      )}
                      <span>
                        {selectedItem.isCollection ? t.browser.openCollection : t.browser.queueDownload}
                      </span>
                    </button>

                    <div style={{ display: 'flex', gap: 8 }}>
                      {(selectedItem.isCollection || selectedItem.children.length > 0) && (
                        <button
                          type="button"
                          className="btn btn-sm"
                          style={{ flex: 1 }}
                          disabled={busyActionId === selectedItem.publishedFileId}
                          onClick={() => handleInspect(selectedItem)}
                        >
                          <Layers size={13} />
                          <span>
                            {selectedItem.isCollection
                              ? t.browser.openCollection
                              : formatTemplate(t.browser.dependencies, { count: selectedItem.children.length })}
                          </span>
                        </button>
                      )}

                      <button
                        type="button"
                        className="btn btn-sm"
                        style={{ flex: 1 }}
                        onClick={() => handleOpenSteam(selectedItem.publishedFileId)}
                      >
                        <ExternalLink size={13} />
                        <span>{t.browser.openInBrowser}</span>
                      </button>
                    </div>

                    <button
                      type="button"
                      className="btn btn-sm"
                      style={{ width: '100%', marginTop: 8 }}
                      onClick={() => void handleSaveFavorite(selectedItem)}
                    >
                      <Star size={13} />
                      <span>{t.favorites.saveBtn}</span>
                    </button>
                  </div>

                  {/* Screenshots from the Workshop page */}
                  {selectedItem.previewUrls.length > 0 && (
                    <div style={{ display: 'flex', gap: 6, overflowX: 'auto', paddingBottom: 2 }}>
                      {selectedItem.previewUrls.map((url, shotIdx) => (
                        <a
                          key={`${url}-${shotIdx}`}
                          href={url}
                          onClick={(event) => {
                            event.preventDefault();
                            void openExternalUrl(url).catch(() => undefined);
                          }}
                          style={{ flexShrink: 0 }}
                          title={t.browser.openScreenshot}
                        >
                          <img
                            src={url}
                            alt=""
                            loading="lazy"
                            style={{
                              width: 104,
                              height: 58,
                              objectFit: 'cover',
                              borderRadius: 'var(--radius-sm)',
                              border: '1px solid var(--border-subtle)',
                              cursor: 'pointer',
                            }}
                          />
                        </a>
                      ))}
                    </div>
                  )}

                  {/* Tags */}
                  {selectedItem.tags.length > 0 && (
                    <div style={{ display: 'flex', flexWrap: 'wrap', gap: 5 }}>
                      {selectedItem.tags.map((tag) => (
                        <span key={tag} className="badge">
                          {tag}
                        </span>
                      ))}
                    </div>
                  )}

                  {/* Third-party distribution links found in the description */}
                  {externalLinks.length > 0 && (
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                      <span className="text-muted" style={{ fontSize: 11 }}>
                        {t.browser.externalLinks}
                      </span>
                      <div style={{ display: 'flex', flexWrap: 'wrap', gap: 5 }}>
                        {externalLinks.map((url) => (
                          <button
                            key={url}
                            type="button"
                            className="btn btn-xs"
                            title={url}
                            onClick={() => void handleOpenExternalLink(url)}
                          >
                            <ExternalLink size={11.5} />
                            <span className="truncate" style={{ maxWidth: 160 }}>
                              {displayHost(url)}
                            </span>
                          </button>
                        ))}
                      </div>
                    </div>
                  )}

                  {/* Description */}
                  {selectedItem.description && (
                    <>
                      <div
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'space-between',
                          gap: 8,
                        }}
                      >
                        <span className="text-muted" style={{ fontSize: 11 }}>
                          {showingTranslation
                            ? t.browser.machineTranslated
                            : t.browser.descriptionLabel}
                        </span>
                        <button
                          type="button"
                          className="btn btn-sm btn-ghost"
                          disabled={translating}
                          onClick={handleToggleTranslation}
                        >
                          {translating ? (
                            <Loader2 size={12} className="spin" />
                          ) : (
                            <Languages size={12} />
                          )}
                          <span>
                            {translating
                              ? t.browser.translating
                              : showingTranslation
                                ? t.browser.showOriginal
                                : t.browser.translateBtn}
                          </span>
                        </button>
                      </div>
                      <div
                        className="selectable text-secondary"
                        style={{
                          maxHeight: 320,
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
                        {showingTranslation && translatedDescription ? (
                          translatedDescription
                        ) : (
                          <Bbcode source={selectedItem.description} />
                        )}
                      </div>
                    </>
                  )}
                </div>
              </motion.div>
            )}
            </AnimatePresence>
          </aside>
        </div>
      )}

      {dependencyPicker && (
        <DependencyPicker
          items={dependencyPicker.items}
          onConfirm={(selected) => void handleConfirmDependencies(selected)}
          onCancel={() => setDependencyPicker(null)}
        />
      )}
    </div>
  );
}
