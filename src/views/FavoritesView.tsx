import { useCallback, useEffect, useMemo, useState } from 'react';
import { motion } from 'framer-motion';
import { ExternalLink, Loader2, RefreshCw, Search, Star, Trash2 } from 'lucide-react';
import { useI18n } from '../i18n';
import { SPRING_SMOOTH } from '../lib/motion';
import {
  formatErrorMessage,
  listFavorites,
  openExternalUrl,
  removeFavorite,
  updateFavoriteNote,
} from '../lib/tauri';
import type { FavoriteEntry } from '../types/contracts';

export interface FavoritesViewProps {
  onNotify: (kind: 'success' | 'error', title: string, detail?: string) => void;
  /** Favorites live on other tabs, so the list is refreshed whenever this tab opens. */
  active?: boolean;
}

const SOURCE_LABELS: Record<string, string> = {
  steam: 'Steam Workshop',
  nexus: 'Nexus Mods',
  thunderstore: 'Thunderstore',
  github: 'GitHub',
  moddb: 'ModDB',
  local: 'Local',
};

export function FavoritesView({ onNotify, active = true }: FavoritesViewProps) {
  const { t } = useI18n();
  const [items, setItems] = useState<FavoriteEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState('');
  const [sourceFilter, setSourceFilter] = useState('all');
  const [editingId, setEditingId] = useState<string | null>(null);
  const [openGame, setOpenGame] = useState<string | null>(null);
  const [draftNote, setDraftNote] = useState('');

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      setItems(await listFavorites());
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setLoading(false);
    }
  }, [onNotify, t.toasts.errorPrefix]);

  useEffect(() => {
    if (active) void refresh();
  }, [active, refresh]);

  const sources = useMemo(() => {
    const unique = new Set(items.map((item) => item.source));
    return ['all', ...Array.from(unique)];
  }, [items]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return items.filter((item) => {
      if (sourceFilter !== 'all' && item.source !== sourceFilter) return false;
      if (!q) return true;
      return (
        item.title.toLowerCase().includes(q) ||
        item.author.toLowerCase().includes(q) ||
        item.gameName.toLowerCase().includes(q) ||
        item.externalId.toLowerCase().includes(q)
      );
    });
  }, [items, query, sourceFilter]);

  // Favorites are grouped by the game they belong to; the source is only a label.
  const groups = useMemo(() => {
    const map = new Map<string, FavoriteEntry[]>();
    for (const item of filtered) {
      const key = item.gameName.trim() || t.favorites.ungrouped;
      const list = map.get(key);
      if (list) {
        list.push(item);
      } else {
        map.set(key, [item]);
      }
    }
    return Array.from(map.entries()).sort((a, b) => b[1].length - a[1].length || a[0].localeCompare(b[0]));
  }, [filtered, t.favorites.ungrouped]);

  const handleDelete = async (item: FavoriteEntry) => {
    try {
      await removeFavorite(item.id);
      setItems((prev) => prev.filter((entry) => entry.id !== item.id));
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handleSaveNote = async (item: FavoriteEntry) => {
    try {
      const updated = await updateFavoriteNote(item.id, draftNote);
      setItems((prev) => prev.map((entry) => (entry.id === updated.id ? updated : entry)));
      setEditingId(null);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  return (
    <div className="page-shell-narrow">
      <div className="page-header">
        <div>
          <h1 className="page-title">{t.favorites.title}</h1>
          <p className="page-subtitle">{t.favorites.subtitle}</p>
        </div>
        <button type="button" className="btn" onClick={() => void refresh()} disabled={loading}>
          {loading ? <Loader2 size={14} className="spin" /> : <RefreshCw size={14} />}
          <span>{t.logs.refresh}</span>
        </button>
      </div>

      <div className="setting-group" style={{ display: 'flex', gap: 8, flexWrap: 'wrap', padding: 12 }}>
        <div className="search-input-wrap" style={{ flex: 1, minWidth: 220 }}>
          <Search size={13} className="search-input-icon" />
          <input
            className="input"
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t.favorites.searchPlaceholder}
          />
        </div>
        <select
          className="select"
          style={{ width: 'auto', padding: '6px 30px 6px 10px', fontSize: 12 }}
          value={sourceFilter}
          onChange={(e) => setSourceFilter(e.target.value)}
        >
          {sources.map((source) => (
            <option key={source} value={source}>
              {source === 'all' ? t.favorites.allSources : (SOURCE_LABELS[source] ?? source)}
            </option>
          ))}
        </select>
      </div>

      {filtered.length === 0 ? (
        <div className="empty-state">
          <div className="empty-state-icon">
            <Star size={20} strokeWidth={1.65} />
          </div>
          <div className="empty-state-title">{t.favorites.emptyTitle}</div>
          <p className="empty-state-desc">{t.favorites.emptyDesc}</p>
        </div>
      ) : (
        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'repeat(3, minmax(0, 1fr))',
            gap: 10,
            alignItems: 'start',
          }}
        >
          {groups.map(([gameName, groupItems]) => {
            const first = groupItems[0];
            const cover =
              first && first.source === 'steam' && first.appId
                ? `https://cdn.cloudflare.steamstatic.com/steam/apps/${first.appId}/header.jpg`
                : first?.previewUrl ?? '';
            const isOpen = openGame === gameName;
            return (
            <div
              key={gameName}
              className="setting-group"
              style={{
                padding: 10,
                display: 'flex',
                flexDirection: 'column',
                gap: 8,
                cursor: 'pointer',
                gridColumn: isOpen ? '1 / -1' : undefined,
              }}
              onClick={() => setOpenGame(isOpen ? null : gameName)}
            >
              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <div
                  style={{
                    width: 96,
                    height: 45,
                    flexShrink: 0,
                    borderRadius: 'var(--radius-sm)',
                    overflow: 'hidden',
                    backgroundColor: 'var(--bg-input)',
                    border: '1px solid var(--border-subtle)',
                  }}
                >
                  {cover ? (
                    <img
                      src={cover}
                      alt=""
                      loading="lazy"
                      style={{ width: '100%', height: '100%', objectFit: 'cover' }}
                    />
                  ) : null}
                </div>
                <div style={{ minWidth: 0 }}>
                  <div className="truncate" style={{ fontWeight: 600, fontSize: 12.5 }}>{gameName}</div>
                  <span className="badge">{groupItems.length}</span>
                </div>
              </div>
              {isOpen ? groupItems.map((item, idx) => (
            <motion.div
              key={item.id}
              initial={{ opacity: 0, y: 10 }}
              animate={{ opacity: 1, y: 0 }}
              transition={{ ...SPRING_SMOOTH, delay: Math.min(idx * 0.02, 0.2) }}
              className="setting-group"
              style={{ padding: 12, display: 'flex', gap: 12, alignItems: 'flex-start' }}
            >
              <div
                style={{
                  width: 88,
                  height: 60,
                  flexShrink: 0,
                  borderRadius: 'var(--radius-md)',
                  overflow: 'hidden',
                  backgroundColor: 'var(--bg-input)',
                  border: '1px solid var(--border-subtle)',
                }}
              >
                {item.previewUrl ? (
                  <img src={item.previewUrl} alt="" loading="lazy" style={{ width: '100%', height: '100%', objectFit: 'cover' }} />
                ) : null}
              </div>

              <div style={{ flex: 1, minWidth: 0 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                  <span style={{ fontWeight: 600 }}>{item.title}</span>
                </div>
                <div className="text-muted font-mono" style={{ fontSize: 11, marginTop: 3 }}>
                  {SOURCE_LABELS[item.source] ?? item.source}
                  {` · #${item.externalId}`}
                  {item.appId ? ` · AppID ${item.appId}` : ''}
                  {item.author ? ` · ${item.author}` : ''}
                </div>

                {editingId === item.id ? (
                  <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
                    <input
                      className="input"
                      value={draftNote}
                      onChange={(e) => setDraftNote(e.target.value)}
                      placeholder={t.favorites.notePlaceholder}
                    />
                    <button type="button" className="btn btn-sm btn-primary" onClick={() => void handleSaveNote(item)}>
                      {t.app.save}
                    </button>
                    <button type="button" className="btn btn-sm btn-ghost" onClick={() => setEditingId(null)}>
                      {t.app.cancel}
                    </button>
                  </div>
                ) : (
                  <div
                    className="text-secondary"
                    style={{ fontSize: 12, marginTop: 6, cursor: 'pointer' }}
                    onClick={() => {
                      setEditingId(item.id);
                      setDraftNote(item.note);
                    }}
                  >
                    {item.note ? item.note : <span className="text-muted">{t.favorites.addNote}</span>}
                  </div>
                )}
              </div>

              <div style={{ display: 'flex', flexDirection: 'column', gap: 6, flexShrink: 0 }}>
                {item.pageUrl ? (
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() =>
                      void openExternalUrl(item.pageUrl).catch((err) =>
                        onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err)),
                      )
                    }
                  >
                    <ExternalLink size={12} />
                    <span>{t.favorites.openPage}</span>
                  </button>
                ) : null}
                <button type="button" className="btn btn-sm btn-ghost" onClick={() => void handleDelete(item)}>
                  <Trash2 size={12} />
                  <span>{t.app.delete}</span>
                </button>
              </div>
            </motion.div>
              )) : null}
            </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
