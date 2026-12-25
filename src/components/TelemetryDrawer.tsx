import { useEffect, useRef, useState } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import { ChevronUp, Terminal, Trash2 } from 'lucide-react';
import { formatTemplate, useI18n } from '../i18n';
import { SPRING_SMOOTH, SPRING_SNAPPY } from '../lib/motion';
import { formatLogTime } from '../lib/tauri';
import type { TelemetryEntry } from '../types/contracts';

export interface TelemetryDrawerProps {
  entries: TelemetryEntry[];
  expanded: boolean;
  onToggleExpanded: () => void;
  onClear: () => void;
}

export function TelemetryDrawer({
  entries,
  expanded,
  onToggleExpanded,
  onClear,
}: TelemetryDrawerProps) {
  const { t } = useI18n();
  const [autoScroll, setAutoScroll] = useState(true);
  const bodyRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (expanded && autoScroll && bodyRef.current) {
      bodyRef.current.scrollTop = bodyRef.current.scrollHeight;
    }
  }, [entries.length, expanded, autoScroll]);

  return (
    <motion.section
      className={`telemetry-drawer ${expanded ? 'expanded' : 'collapsed'}`}
      animate={{ height: expanded ? 228 : 32 }}
      transition={SPRING_SMOOTH}
      aria-label={t.telemetry.title}
    >
      <div className="telemetry-header">
        <button
          type="button"
          className="telemetry-toggle-btn"
          onClick={onToggleExpanded}
          aria-expanded={expanded}
          title={expanded ? t.telemetry.collapse : t.telemetry.expand}
        >
          <Terminal size={13} strokeWidth={1.9} style={{ color: 'var(--accent-steel)' }} />
          <span>{t.telemetry.title}</span>
          <span className="badge font-mono">{formatTemplate(t.telemetry.lines, { count: entries.length })}</span>
          <motion.span
            animate={{ rotate: expanded ? 180 : 0 }}
            transition={SPRING_SNAPPY}
            style={{ display: 'inline-flex', alignItems: 'center' }}
          >
            <ChevronUp size={14} />
          </motion.span>
        </button>

        <AnimatePresence>
          {expanded && (
            <motion.div
              className="telemetry-controls"
              initial={{ opacity: 0, x: 8 }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, x: 8 }}
              transition={{ duration: 0.15 }}
            >
              <label className="checkbox-row" style={{ fontSize: 11.5, color: 'var(--text-secondary)' }}>
                <input
                  type="checkbox"
                  checked={autoScroll}
                  onChange={(e) => setAutoScroll(e.target.checked)}
                />
                <span>{t.telemetry.autoScroll}</span>
              </label>

              <button
                type="button"
                className="btn btn-xs btn-ghost"
                onClick={onClear}
                disabled={entries.length === 0}
                title={t.telemetry.clear}
              >
                <Trash2 size={12} />
                <span>{t.telemetry.clear}</span>
              </button>
            </motion.div>
          )}
        </AnimatePresence>
      </div>

      <AnimatePresence>
        {expanded && (
          <motion.div
            ref={bodyRef}
            className="telemetry-body"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.16 }}
          >
            {entries.length === 0 ? (
              <div className="text-muted" style={{ padding: '12px 0' }}>
                {t.telemetry.empty}
              </div>
            ) : (
              entries.map((entry) => (
                <div key={entry.id} className="telemetry-line">
                  <span className="telemetry-ts">{formatLogTime(entry.timestamp)}</span>
                  <span className={`telemetry-lvl ${entry.level}`}>{entry.level}</span>
                  <span className="telemetry-msg">{entry.line}</span>
                </div>
              ))
            )}
          </motion.div>
        )}
      </AnimatePresence>
    </motion.section>
  );
}
