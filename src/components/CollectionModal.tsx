import { useEffect, useMemo, useState } from 'react';
import { AlertTriangle, Layers, PackageCheck, X } from 'lucide-react';
import { formatTemplate, useI18n } from '../i18n';
import { formatBytes, formatErrorMessage } from '../lib/tauri';
import type {
  DependencyNode,
  EnqueueItemRequest,
  ResolvedWorkshopBatch,
  WorkshopItemDetails,
} from '../types/contracts';

export interface CollectionModalProps {
  batch: ResolvedWorkshopBatch | null;
  onClose: () => void;
  onConfirmQueue: (items: EnqueueItemRequest[]) => Promise<void>;
}

export function CollectionModal({ batch, onClose, onConfirmQueue }: CollectionModalProps) {
  const { t } = useI18n();
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setError(null);
    if (!batch) {
      setSelectedIds(new Set());
      return;
    }
    const defaults = new Set<string>();
    for (const node of batch.allItems) {
      if (!node.alreadyInstalled) {
        defaults.add(node.publishedFileId);
      }
    }
    if (defaults.size === 0) {
      for (const node of batch.allItems) {
        defaults.add(node.publishedFileId);
      }
    }
    setSelectedIds(defaults);
    setSubmitting(false);
  }, [batch]);

  const rootById = useMemo(() => {
    const map = new Map<string, WorkshopItemDetails>();
    if (batch) {
      for (const item of batch.rootItems) {
        map.set(item.publishedFileId, item);
      }
    }
    return map;
  }, [batch]);

  const parentLookup = useMemo(() => {
    const map = new Map<string, string>();
    if (batch) {
      for (const node of batch.allItems) {
        for (const childId of node.children) {
          if (!map.has(childId) && childId !== node.publishedFileId) {
            map.set(childId, node.publishedFileId);
          }
        }
      }
    }
    return map;
  }, [batch]);

  const selectedSummary = useMemo(() => {
    if (!batch) return { count: 0, bytes: 0 };
    let count = 0;
    let bytes = 0;
    for (const node of batch.allItems) {
      if (selectedIds.has(node.publishedFileId)) {
        count += 1;
        bytes += node.fileSize || 0;
      }
    }
    return { count, bytes };
  }, [batch, selectedIds]);

  if (!batch) {
    return null;
  }

  const toggleId = (id: string) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      return next;
    });
  };

  const handleSelectAll = () => {
    setSelectedIds(new Set(batch.allItems.map((n) => n.publishedFileId)));
  };

  const handleDeselectAll = () => {
    setSelectedIds(new Set());
  };

  const handleDeselectInstalled = () => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      for (const node of batch.allItems) {
        if (node.alreadyInstalled) {
          next.delete(node.publishedFileId);
        }
      }
      return next;
    });
  };

  const toEnqueueRequest = (node: DependencyNode): EnqueueItemRequest => {
    const root = rootById.get(node.publishedFileId);
    const parentId = parentLookup.get(node.publishedFileId) ?? null;
    return {
      publishedFileId: node.publishedFileId,
      appId: node.appId,
      title: node.title,
      author: root?.author ?? '',
      previewUrl: node.previewUrl || root?.previewUrl || '',
      fileUrl: node.fileUrl ?? root?.fileUrl ?? null,
      fileSize: node.fileSize || root?.fileSize || 0,
      timeUpdated: root?.timeUpdated ?? 0,
      dependencyOf: root ? null : parentId,
    };
  };

  const handleQueueSelected = async () => {
    const selectedNodes = batch.allItems.filter((n) => selectedIds.has(n.publishedFileId));
    if (selectedNodes.length === 0 || submitting) return;
    setError(null);
    setSubmitting(true);
    try {
      await onConfirmQueue(selectedNodes.map(toEnqueueRequest));
    } catch (err) {
      setError(formatErrorMessage(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="collection-modal-title">
      <div className="modal-panel modal-lg">
        <div className="modal-header">
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
            <Layers size={16} style={{ color: 'var(--accent-steel)', flexShrink: 0 }} />
            <h2 id="collection-modal-title" className="modal-title truncate">
              {batch.collectionTitle ? batch.collectionTitle : t.collectionModal.title}
            </h2>
            {batch.collectionTitle && (
              <span className="badge badge-accent">{t.collectionModal.collectionBadge}</span>
            )}
          </div>
          <button
            type="button"
            className="btn btn-icon btn-ghost"
            onClick={onClose}
            disabled={submitting}
            aria-label={t.app.closeBtn}
          >
            <X size={15} />
          </button>
        </div>

        <div className="modal-body">
          {error && (
            <div
              style={{
                padding: '8px 10px',
                borderRadius: 'var(--radius-md)',
                backgroundColor: 'var(--status-danger-muted)',
                border: '1px solid rgba(248, 81, 73, 0.45)',
                color: 'var(--status-danger)',
                fontSize: 12,
              }}
            >
              {error}
            </div>
          )}

          {batch.warnings.length > 0 && (
            <div
              style={{
                padding: '10px 12px',
                borderRadius: 'var(--radius-md)',
                backgroundColor: 'var(--status-warning-muted)',
                border: '1px solid rgba(210, 153, 34, 0.4)',
                fontSize: 12,
              }}
            >
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 6,
                  fontWeight: 600,
                  color: 'var(--status-warning)',
                  marginBottom: 4,
                }}
              >
                <AlertTriangle size={14} />
                <span>{t.collectionModal.warningsTitle}</span>
              </div>
              {batch.warnings.map((w, idx) => (
                <div key={idx} className="text-secondary">
                  • {w}
                </div>
              ))}
            </div>
          )}

          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              flexWrap: 'wrap',
              gap: 8,
            }}
          >
            <span className="font-mono text-secondary" style={{ fontSize: 12 }}>
              {formatTemplate(t.collectionModal.itemsSummary, {
                selected: selectedSummary.count,
                total: batch.allItems.length,
                size: formatBytes(selectedSummary.bytes),
              })}
            </span>

            <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
              <button type="button" className="btn btn-xs" onClick={handleSelectAll}>
                {t.collectionModal.selectAll}
              </button>
              <button type="button" className="btn btn-xs" onClick={handleDeselectAll}>
                {t.collectionModal.deselectAll}
              </button>
              <button type="button" className="btn btn-xs" onClick={handleDeselectInstalled}>
                {t.collectionModal.deselectInstalled}
              </button>
            </div>
          </div>

          {batch.allItems.length === 0 ? (
            <div className="text-muted" style={{ padding: '24px 0', textAlign: 'center' }}>
              {t.collectionModal.empty}
            </div>
          ) : (
            <div className="table-wrap" style={{ maxHeight: 380, overflowY: 'auto' }}>
              <table className="data-table">
                <tbody>
                  {batch.allItems.map((node) => {
                    const checked = selectedIds.has(node.publishedFileId);
                    const parentId = parentLookup.get(node.publishedFileId);
                    return (
                      <tr
                        key={node.publishedFileId}
                        onClick={() => toggleId(node.publishedFileId)}
                        style={{ cursor: 'pointer' }}
                      >
                        <td style={{ width: 32 }}>
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() => toggleId(node.publishedFileId)}
                            onClick={(e) => e.stopPropagation()}
                            style={{ accentColor: 'var(--accent-steel)', cursor: 'pointer' }}
                          />
                        </td>
                        <td style={{ width: 52, paddingRight: 4 }}>
                          {node.previewUrl ? (
                            <img
                              src={node.previewUrl}
                              alt=""
                              style={{
                                width: 42,
                                height: 42,
                                objectFit: 'cover',
                                borderRadius: 'var(--radius-sm)',
                                border: '1px solid var(--border-hairline)',
                                display: 'block',
                              }}
                            />
                          ) : (
                            <div
                              style={{
                                width: 42,
                                height: 42,
                                borderRadius: 'var(--radius-sm)',
                                border: '1px solid var(--border-hairline)',
                                backgroundColor: 'var(--bg-obsidian)',
                              }}
                            />
                          )}
                        </td>
                        <td>
                          <div style={{ fontWeight: 500, color: 'var(--text-primary)' }}>
                            {node.title || `Workshop #${node.publishedFileId}`}
                          </div>
                          <div
                            className="font-mono text-muted"
                            style={{
                              fontSize: 11,
                              display: 'flex',
                              alignItems: 'center',
                              gap: 8,
                              marginTop: 2,
                              flexWrap: 'wrap',
                            }}
                          >
                            <span>ID: {node.publishedFileId}</span>
                            <span>AppID: {node.appId}</span>
                            {parentId && (
                              <span className="text-accent">
                                {formatTemplate(t.collectionModal.dependencyOf, { id: parentId })}
                              </span>
                            )}
                          </div>
                        </td>
                        <td style={{ width: 110, textAlign: 'right' }}>
                          <span className={`badge ${node.fileUrl ? 'badge-success' : 'badge-accent'}`}>
                            {node.fileUrl ? t.collectionModal.httpTag : t.collectionModal.steamcmdTag}
                          </span>
                        </td>
                        <td style={{ width: 96, textAlign: 'right' }}>
                          {node.alreadyInstalled && (
                            <span className="badge badge-success" style={{ marginRight: 4 }}>
                              <PackageCheck size={11} />
                              <span>{t.collectionModal.alreadyInstalled}</span>
                            </span>
                          )}
                        </td>
                        <td
                          className="font-mono text-secondary"
                          style={{ width: 84, textAlign: 'right', whiteSpace: 'nowrap' }}
                        >
                          {formatBytes(node.fileSize)}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>

        <div className="modal-footer">
          <button type="button" className="btn" onClick={onClose} disabled={submitting}>
            {t.app.cancel}
          </button>
          <button
            type="button"
            className="btn btn-primary"
            onClick={handleQueueSelected}
            disabled={submitting || selectedSummary.count === 0}
          >
            {formatTemplate(t.collectionModal.queueSelected, { count: selectedSummary.count })}
          </button>
        </div>
      </div>
    </div>
  );
}
