import { useEffect, useMemo, useState, type DragEvent, type FormEvent, type KeyboardEvent } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import {
  CheckCircle2,
  Cpu,
  FolderPlus,
  Inbox,
  Link2,
  Loader2,
  Package,
  Pause,
  Play,
  Plus,
  RotateCcw,
  Trash2,
  Upload,
  X,
} from 'lucide-react';
import { StatusBadge } from '../components/StatusBadge';
import { formatTemplate, useI18n } from '../i18n';
import { handleGlassSpotlightMove, SPRING_SMOOTH, SPRING_SNAPPY } from '../lib/motion';
import { formatBytes, formatErrorMessage, formatEta, formatSpeed } from '../lib/tauri';
import type { DownloadJob, DownloadStatus, GameProfile, QueueViewProps } from '../types/contracts';

type QueueFilter = 'all' | 'active' | 'completed' | 'failed';

const ACTIVE_STATUSES: ReadonlySet<DownloadStatus> = new Set([
  'queued',
  'resolving',
  'downloading',
  'installing',
]);

const LIVE_SHIMMER_STATUSES: ReadonlySet<DownloadStatus> = new Set([
  'resolving',
  'downloading',
  'installing',
]);

const PAUSABLE_STATUSES: ReadonlySet<DownloadStatus> = new Set([
  'queued',
  'resolving',
  'downloading',
]);

const CANCELLABLE_STATUSES: ReadonlySet<DownloadStatus> = new Set([
  'queued',
  'resolving',
  'downloading',
  'paused',
]);

/// SteamCMD cannot download paid-game Workshop items with an anonymous login.
const ANON_FAIL_APP_IDS_KEY = 'swd.anonFailAppIds';
const ANON_FAIL_EVENT = 'swd:anon-fail-updated';
const ANON_FAIL_LIMIT = 50;
const ANON_FAIL_PATTERN = /Anonymous login|failed \(Failure\)/i;

function readAnonFailAppIds(): number[] {
  try {
    const raw = window.localStorage.getItem(ANON_FAIL_APP_IDS_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (value): value is number => typeof value === 'number' && Number.isFinite(value) && value > 0,
    );
  } catch {
    // Corrupted or unavailable storage: start from an empty list.
    return [];
  }
}

export function QueueView({
  jobs,
  profiles,
  appMappings,
  steamcmdStatus,
  onResolveAndQueue,
  onPauseJob,
  onResumeJob,
  onCancelJob,
  onRetryJob,
  onClearCompleted,
  onInstallStagedJob,
  onOpenMapGame,
  onEnsureSteamcmd,
  onNotify,
}: QueueViewProps) {
  const { t } = useI18n();

  const [rawInput, setRawInput] = useState('');
  const [resolving, setResolving] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const [filter, setFilter] = useState<QueueFilter>('all');
  const [busyJobIds, setBusyJobIds] = useState<Set<string>>(new Set());
  const [bootstrapping, setBootstrapping] = useState(false);
  const [clearing, setClearing] = useState(false);

  const profileByAppId = useMemo(() => {
    const map = new Map<number, GameProfile>();
    for (const p of profiles) {
      if (!map.has(p.appId)) {
        map.set(p.appId, p);
      }
    }
    return map;
  }, [profiles]);

  const mappedAppIds = useMemo(
    () => new Set(appMappings.map((m) => m.appId)),
    [appMappings],
  );

  const counts = useMemo(() => {
    let active = 0;
    let completed = 0;
    let failed = 0;
    let totalSpeedBps = 0;

    for (const job of jobs) {
      if (ACTIVE_STATUSES.has(job.status)) {
        active += 1;
      } else if (job.status === 'completed') {
        completed += 1;
      } else if (job.status === 'failed' || job.status === 'paused' || job.status === 'cancelled') {
        failed += 1;
      }
      if (job.status === 'downloading' && job.speedBps > 0) {
        totalSpeedBps += job.speedBps;
      }
    }

    return {
      all: jobs.length,
      active,
      completed,
      failed,
      totalSpeedBps,
      finishedForClear: jobs.filter(
        (j) =>
          (j.status === 'completed' && !j.awaitingGameFolder) ||
          j.status === 'cancelled' ||
          j.status === 'failed',
      ).length,
    };
  }, [jobs]);

  const filteredJobs = useMemo(() => {
    return jobs.filter((job) => {
      if (filter === 'active') return ACTIVE_STATUSES.has(job.status);
      if (filter === 'completed') return job.status === 'completed';
      if (filter === 'failed') {
        return job.status === 'failed' || job.status === 'paused' || job.status === 'cancelled';
      }
      return true;
    });
  }, [jobs, filter]);

  // Remember appids whose anonymous download failed so the Workshop tab can warn
  // the user instead of letting them retry the same dead end.
  useEffect(() => {
    const failedAppIds = jobs
      .filter(
        (job) =>
          job.status === 'failed' &&
          job.errorMessage !== null &&
          ANON_FAIL_PATTERN.test(job.errorMessage),
      )
      .map((job) => job.appId)
      .filter((appId) => Number.isFinite(appId) && appId > 0);
    if (failedAppIds.length === 0) return;
    const stored = readAnonFailAppIds();
    const missing = Array.from(new Set(failedAppIds.filter((appId) => !stored.includes(appId))));
    // Everything is already recorded: skip the write so `jobs` polling cannot loop.
    if (missing.length === 0) return;
    const next = [...stored, ...missing].slice(-ANON_FAIL_LIMIT);
    try {
      window.localStorage.setItem(ANON_FAIL_APP_IDS_KEY, JSON.stringify(next));
      window.dispatchEvent(new Event(ANON_FAIL_EVENT));
    } catch {
      // Storage unavailable: the queue itself still works.
    }
  }, [jobs]);

  const setJobBusy = (jobId: string, busy: boolean) => {
    setBusyJobIds((prev) => {
      const next = new Set(prev);
      if (busy) {
        next.add(jobId);
      } else {
        next.delete(jobId);
      }
      return next;
    });
  };

  const runResolve = async (input: string) => {
    const trimmed = input.trim();
    if (!trimmed || resolving) return;
    setResolving(true);
    try {
      await onResolveAndQueue(trimmed);
      setRawInput('');
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setResolving(false);
    }
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    await runResolve(rawInput);
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
      e.preventDefault();
      void runResolve(rawInput);
    }
  };

  const handleDragOver = (e: DragEvent<HTMLFormElement>) => {
    e.preventDefault();
    e.stopPropagation();
    if (!dragOver) {
      setDragOver(true);
    }
  };

  const handleDragLeave = (e: DragEvent<HTMLFormElement>) => {
    e.preventDefault();
    e.stopPropagation();
    setDragOver(false);
  };

  const handleDrop = async (e: DragEvent<HTMLFormElement>) => {
    e.preventDefault();
    e.stopPropagation();
    setDragOver(false);

    const uriList = e.dataTransfer.getData('text/uri-list');
    const plainText = e.dataTransfer.getData('text/plain');
    const extracted = [uriList, plainText]
      .filter((part) => part && part.trim().length > 0)
      .flatMap((part) =>
        part
          .split(/\r?\n/)
          .map((line) => line.trim())
          .filter((line) => line.length > 0 && !line.startsWith('#')),
      );

    if (extracted.length === 0) return;

    const unique = Array.from(new Set(extracted));
    const combined = unique.join('\n');
    setRawInput((prev) => (prev.trim() ? `${prev.trim()}\n${combined}` : combined));
    await runResolve(combined);
  };

  const handleJobAction = async (job: DownloadJob, action: () => Promise<void>) => {
    setJobBusy(job.jobId, true);
    try {
      await action();
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setJobBusy(job.jobId, false);
    }
  };

  const handleBootstrapSteamcmd = async () => {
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

  const handleClear = async () => {
    if (clearing) return;
    setClearing(true);
    try {
      await onClearCompleted();
    } catch (err) {
      onNotify('error', t.toasts.errorPrefix, formatErrorMessage(err));
    } finally {
      setClearing(false);
    }
  };

  const steamcmdInstalled = Boolean(steamcmdStatus?.installed && steamcmdStatus?.bootstrapped);

  return (
    <div className="page-shell">
      {/* Header */}
      <div className="page-header">
        <div>
          <h1 className="page-title">{t.queue.title}</h1>
          <p className="page-subtitle">{t.queue.subtitle}</p>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          <span className={`badge ${steamcmdInstalled ? 'badge-success' : 'badge-warning'}`}>
            <span
              className={`status-dot ${steamcmdStatus?.activeProcess ? 'pulse-dot' : ''}`}
              aria-hidden="true"
            />
            <span>
              {steamcmdStatus?.activeProcess
                ? t.nav.steamcmdBusy
                : steamcmdInstalled
                  ? t.nav.steamcmdReady
                  : t.nav.steamcmdMissing}
            </span>
          </span>

          {!steamcmdInstalled && (
            <button
              type="button"
              className="btn btn-sm"
              onClick={handleBootstrapSteamcmd}
              disabled={bootstrapping}
            >
              {bootstrapping ? <Loader2 size={13} className="spin" /> : <Cpu size={13} />}
              <span>{bootstrapping ? t.settings.bootstrapping : t.queue.ensureSteamcmd}</span>
            </button>
          )}
        </div>
      </div>

      {/* Unified Command Composer & Drop Surface */}
      <form
        onSubmit={handleSubmit}
        className={`composer glass-spotlight ${dragOver ? 'drag-active' : ''}`}
        onMouseMove={handleGlassSpotlightMove}
        onDragOver={handleDragOver}
        onDragLeave={handleDragLeave}
        onDrop={handleDrop}
      >
        <div className="composer-input-row">
          <Link2 size={16} strokeWidth={1.85} className="composer-icon" />
          <textarea
            className="composer-textarea"
            rows={2}
            value={rawInput}
            onChange={(e) => setRawInput(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder={t.queue.inputPlaceholder}
          />
        </div>

        <div className="composer-footer">
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: 11.5 }} className="text-muted truncate">
              <Upload size={12.5} />
              <span>{t.queue.dropHint}</span>
            </span>
            <span className="kbd-hint">Ctrl+Enter</span>
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexShrink: 0 }}>
            {rawInput.trim().length > 0 && (
              <button
                type="button"
                className="btn btn-sm btn-ghost"
                onClick={() => setRawInput('')}
                disabled={resolving}
              >
                <X size={13} />
                <span>{t.app.cancel}</span>
              </button>
            )}
            <button
              type="submit"
              className="btn btn-sm btn-primary"
              disabled={resolving || rawInput.trim().length === 0}
            >
              {resolving ? <Loader2 size={13.5} className="spin" /> : <Plus size={13.5} />}
              <span>{resolving ? t.queue.resolvingBtn : t.queue.resolveBtn}</span>
            </button>
          </div>
        </div>
      </form>

      {/* Filter Segmented Bar & Speed Telemetry */}
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 12,
          flexWrap: 'wrap',
        }}
      >
        <div className="segmented" role="tablist">
          {(
            [
              { key: 'all', label: t.queue.filterAll, count: counts.all },
              { key: 'active', label: t.queue.filterActive, count: counts.active },
              { key: 'completed', label: t.queue.filterCompleted, count: counts.completed },
              { key: 'failed', label: t.queue.filterFailed, count: counts.failed },
            ] as const
          ).map((item) => (
            <button
              key={item.key}
              type="button"
              role="tab"
              aria-selected={filter === item.key}
              className={`segmented-item ${filter === item.key ? 'active' : ''}`}
              onClick={() => setFilter(item.key)}
            >
              {filter === item.key && (
                <motion.span
                  layoutId="queue-filter-pill"
                  className="segmented-active-pill"
                  transition={SPRING_SNAPPY}
                />
              )}
              <span className="segmented-item-content">
                <span>{item.label}</span>
                <span className="segmented-count">{item.count}</span>
              </span>
            </button>
          ))}
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
          <span className={`badge font-mono ${counts.totalSpeedBps > 0 ? 'badge-accent' : ''}`}>
            {formatSpeed(counts.totalSpeedBps)}
          </span>

          <button
            type="button"
            className="btn btn-sm btn-ghost"
            onClick={handleClear}
            disabled={clearing || counts.finishedForClear === 0}
          >
            <Trash2 size={13} />
            <span>{t.queue.clearCompleted}</span>
          </button>
        </div>
      </div>

      {/* Queue List / Serene Empty State */}
      {filteredJobs.length === 0 ? (
        <div className="empty-state">
          <div className="empty-state-icon">
            <Inbox size={20} strokeWidth={1.65} />
          </div>
          <div className="empty-state-title">{t.queue.emptyTitle}</div>
          <p className="empty-state-desc">{t.queue.emptyDesc}</p>
        </div>
      ) : (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <AnimatePresence mode="popLayout">
          {filteredJobs.map((job) => {
            const profile = profileByAppId.get(job.appId);
            const hasMapping = mappedAppIds.has(job.appId);
            const isBusy = busyJobIds.has(job.jobId);
            const pct =
              job.fileSize > 0
                ? Math.min(100, Math.round((job.bytesDownloaded / job.fileSize) * 100))
                : job.status === 'completed'
                  ? 100
                  : 0;
            const isLive = LIVE_SHIMMER_STATUSES.has(job.status);
            const progressTone =
              job.status === 'completed'
                ? 'success'
                : job.status === 'failed' || job.status === 'cancelled'
                  ? 'danger'
                  : job.status === 'paused'
                    ? 'warning'
                    : isLive
                      ? 'active'
                      : '';

            return (
              <motion.div
                key={job.jobId}
                layout
                initial={{ opacity: 0, y: 10, scale: 0.985 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={{ opacity: 0, y: -8, scale: 0.97 }}
                transition={SPRING_SMOOTH}
                className="job-card glass-spotlight"
                onMouseMove={handleGlassSpotlightMove}
              >
                <div style={{ display: 'flex', alignItems: 'flex-start', gap: 14 }}>
                  {job.previewUrl ? (
                    <img
                      src={job.previewUrl}
                      alt=""
                      style={{
                        width: 52,
                        height: 52,
                        objectFit: 'cover',
                        borderRadius: 'var(--radius-md)',
                        border: '1px solid var(--border-subtle)',
                        flexShrink: 0,
                      }}
                    />
                  ) : (
                    <div
                      style={{
                        width: 52,
                        height: 52,
                        borderRadius: 'var(--radius-md)',
                        border: '1px solid var(--border-subtle)',
                        backgroundColor: 'var(--bg-obsidian)',
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        color: 'var(--text-muted)',
                        flexShrink: 0,
                      }}
                    >
                      <Package size={18} strokeWidth={1.6} />
                    </div>
                  )}

                  <div style={{ flex: 1, minWidth: 0 }}>
                    <div
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'space-between',
                        gap: 10,
                        flexWrap: 'wrap',
                      }}
                    >
                      <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0, flexWrap: 'wrap' }}>
                        <span
                          className="truncate"
                          style={{ fontSize: 13.5, fontWeight: 600, color: 'var(--text-primary)', maxWidth: 440 }}
                        >
                          {job.title || `Workshop #${job.publishedFileId}`}
                        </span>
                        <span className="badge">
                          {profile ? profile.name : formatTemplate(t.queue.unknownGame, { appId: job.appId })}
                        </span>
                        {job.dependencyOf && (
                          <span className="badge badge-accent">
                            {formatTemplate(t.queue.dependencyLabel, { id: job.dependencyOf })}
                          </span>
                        )}
                      </div>

                      <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                        <StatusBadge status={job.pathUsed} />
                        <StatusBadge status={job.status} />
                        {job.status === 'completed' && job.awaitingGameFolder && (
                          <StatusBadge status="awaiting_game_folder" />
                        )}
                      </div>
                    </div>

                    <div
                      className="font-mono text-muted"
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        gap: 10,
                        marginTop: 4,
                        fontSize: 11.5,
                        flexWrap: 'wrap',
                      }}
                    >
                      <span>#{job.publishedFileId}</span>
                      <span>·</span>
                      <span>AppID {job.appId}</span>
                      {job.author && (
                        <>
                          <span>·</span>
                          <span className="text-secondary">{job.author}</span>
                        </>
                      )}
                    </div>
                  </div>
                </div>

                {/* Progress + Telemetry */}
                <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                  <div className="progress-track">
                    <div
                      className={`progress-fill ${progressTone}`}
                      style={{ width: `${pct}%` }}
                    />
                  </div>

                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      gap: 10,
                      flexWrap: 'wrap',
                    }}
                  >
                    <div
                      className="font-mono text-secondary"
                      style={{ display: 'flex', alignItems: 'center', gap: 14, fontSize: 11.5, flexWrap: 'wrap' }}
                    >
                      <span>
                        {formatBytes(job.bytesDownloaded)} / {job.fileSize > 0 ? formatBytes(job.fileSize) : '--'} ({pct}%)
                      </span>
                      <span>{formatSpeed(job.speedBps)}</span>
                      <span className="text-muted">
                        {t.queue.etaPrefix} {formatEta(job.etaSeconds)}
                      </span>
                    </div>

                    <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                      {job.status === 'completed' && job.awaitingGameFolder && (
                        <>
                          {hasMapping ? (
                            <button
                              type="button"
                              className="btn btn-xs btn-primary"
                              disabled={isBusy}
                              onClick={() => handleJobAction(job, () => onInstallStagedJob(job.jobId))}
                            >
                              <CheckCircle2 size={12} />
                              <span>{t.queue.installStaged}</span>
                            </button>
                          ) : (
                            <button
                              type="button"
                              className="btn btn-xs btn-primary"
                              disabled={isBusy}
                              onClick={() => onOpenMapGame(job.appId)}
                            >
                              <FolderPlus size={12} />
                              <span>{t.queue.mapGameAndInstall}</span>
                            </button>
                          )}
                        </>
                      )}

                      {PAUSABLE_STATUSES.has(job.status) && (
                        <button
                          type="button"
                          className="btn btn-xs"
                          disabled={isBusy}
                          onClick={() => handleJobAction(job, () => onPauseJob(job.jobId))}
                        >
                          <Pause size={11.5} />
                          <span>{t.queue.pause}</span>
                        </button>
                      )}

                      {job.status === 'paused' && (
                        <button
                          type="button"
                          className="btn btn-xs btn-primary"
                          disabled={isBusy}
                          onClick={() => handleJobAction(job, () => onResumeJob(job.jobId))}
                        >
                          <Play size={11.5} />
                          <span>{t.queue.resume}</span>
                        </button>
                      )}

                      {(job.status === 'failed' || job.status === 'cancelled') && (
                        <button
                          type="button"
                          className="btn btn-xs"
                          disabled={isBusy}
                          onClick={() => handleJobAction(job, () => onRetryJob(job.jobId))}
                        >
                          <RotateCcw size={11.5} />
                          <span>{t.queue.retry}</span>
                        </button>
                      )}

                      {CANCELLABLE_STATUSES.has(job.status) && (
                        <button
                          type="button"
                          className="btn btn-xs btn-danger"
                          disabled={isBusy}
                          onClick={() => handleJobAction(job, () => onCancelJob(job.jobId))}
                        >
                          <X size={11.5} />
                          <span>{t.queue.cancel}</span>
                        </button>
                      )}
                    </div>
                  </div>
                </div>

                {job.status === 'completed' && job.awaitingGameFolder && (
                  <div className="callout callout-warning" style={{ padding: '7px 10px' }}>
                    <span>
                      {t.queue.stagedReady}
                      {job.stagedPath ? ` — ${job.stagedPath}` : ''}
                    </span>
                  </div>
                )}

                {job.errorMessage && (
                  <div className="callout callout-danger font-mono selectable" style={{ padding: '7px 10px', wordBreak: 'break-word' }}>
                    {job.errorMessage}
                  </div>
                )}
              </motion.div>
            );
          })}
          </AnimatePresence>
        </div>
      )}
    </div>
  );
}
