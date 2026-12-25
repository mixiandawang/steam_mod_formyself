import { useCallback, useEffect, useMemo, useState } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import { FolderOpen, RefreshCw, ScrollText, Trash2, X } from 'lucide-react';
import { useI18n } from '../i18n';
import { SPRING_SNAPPY } from '../lib/motion';
import {
  clearAppLogs,
  formatErrorMessage,
  formatLogTime,
  getAppLogPath,
  getAppLogs,
  revealPathInExplorer,
} from '../lib/tauri';
import type { AppLogEntry } from '../types/contracts';

type LevelFilter = 'all' | 'info' | 'warn' | 'error';

export interface LogsDrawerProps {
  open: boolean;
  onClose: () => void;
  onNotify: (kind: 'success' | 'error', title: string, detail?: string) => void;
}

export function LogsDrawer({ open, onClose, onNotify }: LogsDrawerProps) {
  const { t } = useI18n();
  const [entries, setEntries] = useState<AppLogEntry[]>([]);
  const [level, setLevel] = useState<LevelFilter>('all');
  const [logPath, setLogPath] = useState('');
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      setEntries(await getAppLogs(400));
    } catch {
      // Log viewer must never break the app
    }
  }, []);

  useEffect(() => {
    if (!open) return;
    void refresh();
    getAppLogPath()
      .then(setLogPath)
      .catch(() => setLogPath(''));
    const timer = window.setInterval(() => {
      void refresh();
    }, 3000);
    return () => window.clearInterval(timer);
  }, [open, refresh]);

  const filtered = useMemo(
    () => entries.filter((entry) => level === 'all' || entry.level === level),
    [entries, level],
  );

  const handleClear = async () => {
    setBusy(true);
    try {
      await clearAppLogs();
      await refresh();
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const handleOpenFile = async () => {
    if (!logPath) return;
    try {
      // Reveal the log *file* (selected in Explorer), not its containing folder.
      await revealPathInExplorer(logPath);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  const handleCopy = async () => {
    const text = filtered
      .map((entry) => `${formatLogTime(entry.timestampMs)} [${entry.level}][${entry.target}] ${entry.message}`)
      .join('\n');
    try {
      await navigator.clipboard.writeText(text);
      onNotify('success', t.app.copied);
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    }
  };

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          style={{
            position: 'fixed',
            inset: 0,
            zIndex: 90,
            display: 'flex',
            justifyContent: 'flex-end',
            backgroundColor: 'rgba(0, 0, 0, 0.45)',
          }}
          onClick={onClose}
        >
          <motion.aside
            initial={{ x: 420 }}
            animate={{ x: 0 }}
            exit={{ x: 420 }}
            transition={SPRING_SNAPPY}
            onClick={(e) => e.stopPropagation()}
            style={{
              width: 520,
              maxWidth: '92vw',
              height: '100%',
              display: 'flex',
              flexDirection: 'column',
              backgroundColor: 'var(--bg-elevated)',
              borderLeft: '1px solid var(--border-strong)',
              boxShadow: 'var(--shadow-card)',
            }}
          >
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                gap: 10,
                padding: '12px 14px',
                borderBottom: '1px solid var(--border-subtle)',
              }}
            >
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 8, fontWeight: 600 }}>
                <ScrollText size={15} style={{ color: 'var(--accent-steel)' }} />
                {t.logs.title}
              </span>
              <button type="button" className="btn btn-sm btn-ghost" onClick={onClose} aria-label={t.app.closeBtn}>
                <X size={14} />
              </button>
            </div>

            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 8,
                padding: '9px 14px',
                borderBottom: '1px solid var(--border-subtle)',
                flexWrap: 'wrap',
              }}
            >
              <select
                className="select"
                style={{ width: 'auto', padding: '4px 26px 4px 8px', fontSize: 12 }}
                value={level}
                onChange={(e) => setLevel(e.target.value as LevelFilter)}
              >
                <option value="all">{t.logs.all}</option>
                <option value="info">info</option>
                <option value="warn">warn</option>
                <option value="error">error</option>
              </select>
              <button type="button" className="btn btn-sm" onClick={() => void refresh()}>
                <RefreshCw size={12} />
                <span>{t.logs.refresh}</span>
              </button>
              <button type="button" className="btn btn-sm" onClick={() => void handleCopy()}>
                <span>{t.app.copy}</span>
              </button>
              <button type="button" className="btn btn-sm" onClick={() => void handleOpenFile()} disabled={!logPath}>
                <FolderOpen size={12} />
                <span>{t.logs.openFile}</span>
              </button>
              <button type="button" className="btn btn-sm btn-ghost" disabled={busy} onClick={() => void handleClear()}>
                <Trash2 size={12} />
                <span>{t.logs.clear}</span>
              </button>
            </div>

            <div className="font-mono" style={{ flex: 1, overflowY: 'auto', padding: '8px 12px', fontSize: 11.5, lineHeight: 1.6 }}>
              {filtered.length === 0 ? (
                <div className="text-muted" style={{ padding: 12 }}>{t.logs.empty}</div>
              ) : (
                filtered.map((entry, idx) => (
                  <div key={`${entry.timestampMs}-${idx}`} style={{ display: 'flex', gap: 8, marginBottom: 3 }}>
                    <span className="text-muted" style={{ flexShrink: 0 }}>{formatLogTime(entry.timestampMs)}</span>
                    <span
                      style={{
                        flexShrink: 0,
                        width: 42,
                        color:
                          entry.level === 'error'
                            ? 'var(--status-danger)'
                            : entry.level === 'warn'
                              ? 'var(--status-warning)'
                              : 'var(--text-muted)',
                      }}
                    >
                      {entry.level}
                    </span>
                    <span className="text-muted" style={{ flexShrink: 0 }}>{entry.target}</span>
                    <span className="selectable" style={{ wordBreak: 'break-word' }}>{entry.message}</span>
                  </div>
                ))
              )}
            </div>

            {logPath && (
              <div className="text-muted font-mono" style={{ padding: '8px 14px', fontSize: 10.5, borderTop: '1px solid var(--border-subtle)', wordBreak: 'break-all' }}>
                {logPath}
              </div>
            )}
          </motion.aside>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
