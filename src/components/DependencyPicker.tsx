import { useMemo, useState } from 'react';
import { Check, Layers, X } from 'lucide-react';
import { formatTemplate, useI18n } from '../i18n';

export interface DependencyPickerItem {
  publishedFileId: string;
  title: string;
  appId: number;
  installed: boolean;
}

export interface DependencyPickerProps {
  items: DependencyPickerItem[];
  onConfirm: (selected: DependencyPickerItem[]) => void;
  onCancel: () => void;
}

/** Asks which Workshop dependencies of one MOD should actually be queued. */
export function DependencyPicker({ items, onConfirm, onCancel }: DependencyPickerProps) {
  const { t } = useI18n();

  const selectableIds = useMemo(
    () => items.filter((item) => !item.installed).map((item) => item.publishedFileId),
    [items],
  );
  // Everything that still needs installing starts checked.
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set(selectableIds));

  const toggle = (item: DependencyPickerItem) => {
    if (item.installed) return;
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(item.publishedFileId)) next.delete(item.publishedFileId);
      else next.add(item.publishedFileId);
      return next;
    });
  };

  const selectedCount = selectedIds.size;

  const handleConfirm = () => {
    onConfirm(items.filter((item) => selectedIds.has(item.publishedFileId)));
  };

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="dependency-picker-title">
      <div className="modal-panel modal-sm">
        <div className="modal-header">
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
            <Layers size={16} style={{ color: 'var(--accent-steel)', flexShrink: 0 }} />
            <h2 id="dependency-picker-title" className="modal-title truncate">
              {t.dependencyPicker.title}
            </h2>
          </div>
          <button
            type="button"
            className="btn btn-icon btn-ghost"
            onClick={onCancel}
            aria-label={t.app.closeBtn}
          >
            <X size={15} />
          </button>
        </div>

        <div className="modal-body" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <p className="text-muted" style={{ fontSize: 11.5, margin: 0 }}>
            {t.dependencyPicker.subtitle}
          </p>

          {items.length === 0 ? (
            <p className="text-muted" style={{ fontSize: 12, margin: 0 }}>
              {t.dependencyPicker.empty}
            </p>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6, maxHeight: 340, overflowY: 'auto' }}>
              {items.map((item) => {
                const checked = item.installed || selectedIds.has(item.publishedFileId);
                return (
                  <label
                    key={item.publishedFileId}
                    className="checkbox-row"
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      gap: 10,
                      padding: '8px 10px',
                      borderRadius: 'var(--radius-md)',
                      backgroundColor: 'var(--bg-input)',
                      border: '1px solid var(--border-subtle)',
                      cursor: item.installed ? 'not-allowed' : 'pointer',
                      opacity: item.installed ? 0.62 : 1,
                    }}
                  >
                    <input
                      type="checkbox"
                      checked={checked}
                      disabled={item.installed}
                      onChange={() => toggle(item)}
                    />
                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div className="truncate" style={{ fontSize: 12.5 }} title={item.title}>
                        {item.title || `Workshop #${item.publishedFileId}`}
                      </div>
                      <div className="font-mono text-muted" style={{ fontSize: 10.5 }}>
                        #{item.publishedFileId} · AppID {item.appId}
                      </div>
                    </div>
                    {item.installed && (
                      <span className="badge badge-success">
                        <Check size={11} />
                        <span>{t.dependencyPicker.installedTag}</span>
                      </span>
                    )}
                  </label>
                );
              })}
            </div>
          )}
        </div>

        <div className="modal-footer" style={{ gap: 8 }}>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => setSelectedIds(new Set(selectableIds))}
            disabled={selectableIds.length === 0}
          >
            {t.dependencyPicker.selectAll}
          </button>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => setSelectedIds(new Set())}
            disabled={selectedCount === 0}
          >
            {t.dependencyPicker.deselectAll}
          </button>
          <div style={{ marginLeft: 'auto', display: 'flex', gap: 8 }}>
            <button type="button" className="btn" onClick={onCancel}>
              {t.app.cancel}
            </button>
            <button
              type="button"
              className="btn btn-primary"
              onClick={handleConfirm}
              disabled={selectedCount === 0}
            >
              {formatTemplate(t.dependencyPicker.installSelected, { count: selectedCount })}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
