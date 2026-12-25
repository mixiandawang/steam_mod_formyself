import { useEffect, useState, type FormEvent } from 'react';
import { SlidersHorizontal, X } from 'lucide-react';
import { useI18n } from '../i18n';
import { formatErrorMessage, loaderTemplates } from '../lib/tauri';
import type { GameProfile, InstallMode, InstallStrategy, LoaderTemplate } from '../types/contracts';

export interface ProfileEditorModalProps {
  open: boolean;
  profile: GameProfile | null;
  onClose: () => void;
  onSave: (profile: GameProfile) => Promise<void>;
}

const STRATEGIES: InstallStrategy[] = [
  'extract_folder',
  'gma_extract',
  'vpk_copy',
  'paradox_mod',
  'single_file',
  'arma_at_mod',
];

const INSTALL_MODES: InstallMode[] = ['copy', 'move', 'hardlink', 'junction'];

export function ProfileEditorModal({ open, profile, onClose, onSave }: ProfileEditorModalProps) {
  const { t } = useI18n();
  const isEditing = profile !== null;

  const [id, setId] = useState('');
  const [appId, setAppId] = useState('');
  const [name, setName] = useState('');
  const [installStrategy, setInstallStrategy] = useState<InstallStrategy>('extract_folder');
  const [modSubpath, setModSubpath] = useState('Mods');
  const [namingTemplate, setNamingTemplate] = useState('{sanitized_title}_{id}');
  const [installMode, setInstallMode] = useState<InstallMode>('copy');
  const [extractArchives, setExtractArchives] = useState(true);
  const [extractGma, setExtractGma] = useState(false);
  const [generateParadoxMod, setGenerateParadoxMod] = useState(false);
  const [exeNamesText, setExeNamesText] = useState('');
  const [fileExtensionsText, setFileExtensionsText] = useState('');
  const [notes, setNotes] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [templates, setTemplates] = useState<LoaderTemplate[]>([]);
  const [selectedTemplate, setSelectedTemplate] = useState('custom');

  useEffect(() => {
    let disposed = false;
    void loaderTemplates()
      .then((list) => {
        if (!disposed) setTemplates(list);
      })
      .catch(() => {});
    return () => {
      disposed = true;
    };
  }, []);

  const applyTemplate = (templateId: string) => {
    setSelectedTemplate(templateId);
    const template = templates.find((entry) => entry.id === templateId);
    if (!template) return;
    setInstallStrategy('extract_folder');
    setModSubpath(template.modSubpath);
    setNamingTemplate(template.namingTemplate);
    setExtractArchives(template.extractArchives);
    setInstallMode(template.installMode as InstallMode);
  };

  const activeTemplate = templates.find((entry) => entry.id === selectedTemplate);

  useEffect(() => {
    if (!open) return;
    setError(null);
    setSaving(false);
    setSelectedTemplate('custom');
    if (profile) {
      setId(profile.id);
      setAppId(String(profile.appId));
      setName(profile.name);
      setInstallStrategy(profile.installStrategy);
      setModSubpath(profile.modSubpath);
      setNamingTemplate(profile.namingTemplate);
      setInstallMode(profile.installMode);
      setExtractArchives(profile.extractArchives);
      setExtractGma(profile.extractGma);
      setGenerateParadoxMod(profile.generateParadoxMod);
      setExeNamesText(profile.exeNames.join(', '));
      setFileExtensionsText(profile.fileExtensions.join(', '));
      setNotes(profile.notes);
    } else {
      setId('');
      setAppId('');
      setName('');
      setInstallStrategy('extract_folder');
      setModSubpath('Mods');
      setNamingTemplate('{sanitized_title}_{id}');
      setInstallMode('copy');
      setExtractArchives(true);
      setExtractGma(false);
      setGenerateParadoxMod(false);
      setExeNamesText('');
      setFileExtensionsText('');
      setNotes('');
    }
  }, [open, profile]);

  if (!open) {
    return null;
  }

  const splitCsv = (raw: string): string[] =>
    raw
      .split(',')
      .map((s) => s.trim())
      .filter((s) => s.length > 0);

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const trimmedId = id.trim();
    const trimmedName = name.trim();
    const parsedAppId = Number.parseInt(appId.trim(), 10);

    if (!trimmedId || !trimmedName || !Number.isFinite(parsedAppId) || parsedAppId <= 0) {
      setError(t.profileModal.validationRequired);
      return;
    }

    setError(null);
    setSaving(true);
    try {
      await onSave({
        id: trimmedId,
        appId: parsedAppId,
        name: trimmedName,
        isBuiltin: profile?.isBuiltin ?? false,
        installStrategy,
        modSubpath: modSubpath.trim(),
        namingTemplate: namingTemplate.trim() || '{sanitized_title}_{id}',
        installMode,
        extractArchives,
        extractGma,
        generateParadoxMod,
        exeNames: splitCsv(exeNamesText),
        fileExtensions: splitCsv(fileExtensionsText),
        notes: notes.trim(),
        updatedAt: Math.floor(Date.now() / 1000),
      });
      onClose();
    } catch (err) {
      setError(formatErrorMessage(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="profile-editor-title">
      <div className="modal-panel modal-lg">
        <div className="modal-header">
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <SlidersHorizontal size={16} style={{ color: 'var(--accent-steel)' }} />
            <h2 id="profile-editor-title" className="modal-title">
              {isEditing ? t.profileModal.editTitle : t.profileModal.createTitle}
            </h2>
          </div>
          <button
            type="button"
            className="btn btn-icon btn-ghost"
            onClick={onClose}
            disabled={saving}
            aria-label={t.app.closeBtn}
          >
            <X size={15} />
          </button>
        </div>

        <form onSubmit={handleSubmit} style={{ display: 'flex', flexDirection: 'column', minHeight: 0, flex: 1 }}>
          <div className="modal-body">
            {profile?.isBuiltin && (
              <div
                style={{
                  padding: '8px 10px',
                  borderRadius: 'var(--radius-md)',
                  backgroundColor: 'var(--accent-steel-muted)',
                  border: '1px solid rgba(75, 163, 255, 0.35)',
                  fontSize: 12,
                }}
              >
                {t.profileModal.builtinNotice}
              </div>
            )}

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

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 140px 1.4fr', gap: 12 }}>
              <div className="field">
                <label className="field-label">{t.profileModal.idLabel}</label>
                <input
                  type="text"
                  className="input font-mono"
                  value={id}
                  onChange={(e) => setId(e.target.value)}
                  placeholder={t.profileModal.idPlaceholder}
                  disabled={isEditing}
                />
              </div>

              <div className="field">
                <label className="field-label">{t.profileModal.appIdLabel}</label>
                <input
                  type="number"
                  min={1}
                  className="input font-mono"
                  value={appId}
                  onChange={(e) => setAppId(e.target.value)}
                  placeholder={t.profileModal.appIdPlaceholder}
                />
              </div>

              <div className="field">
                <label className="field-label">{t.profileModal.nameLabel}</label>
                <input
                  type="text"
                  className="input"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder={t.profileModal.namePlaceholder}
                />
              </div>
            </div>

            <div
              style={{
                padding: '10px 12px',
                borderRadius: 'var(--radius-md)',
                backgroundColor: 'var(--bg-obsidian)',
                border: '1px solid var(--border-hairline)',
                display: 'flex',
                flexDirection: 'column',
                gap: 6,
              }}
            >
              <label className="field-label">{t.profileModal.loaderTemplateLabel}</label>
              <select
                className="select"
                value={selectedTemplate}
                onChange={(e) => applyTemplate(e.target.value)}
              >
                <option value="custom">{t.profileModal.loaderTemplateCustom}</option>
                {templates.map((template) => (
                  <option key={template.id} value={template.id}>
                    {template.name}
                  </option>
                ))}
              </select>
              {activeTemplate ? (
                <span className="field-hint">{activeTemplate.notes}</span>
              ) : (
                <span className="field-hint">{t.profileModal.loaderTemplateHint}</span>
              )}
            </div>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12 }}>
              <div className="field">
                <label className="field-label">{t.profileModal.strategyLabel}</label>
                <select
                  className="select font-mono"
                  value={installStrategy}
                  onChange={(e) => setInstallStrategy(e.target.value as InstallStrategy)}
                >
                  {STRATEGIES.map((s) => (
                    <option key={s} value={s}>
                      {s}
                    </option>
                  ))}
                </select>
              </div>

              <div className="field">
                <label className="field-label">{t.profileModal.installModeLabel}</label>
                <select
                  className="select font-mono"
                  value={installMode}
                  onChange={(e) => setInstallMode(e.target.value as InstallMode)}
                >
                  {INSTALL_MODES.map((m) => (
                    <option key={m} value={m}>
                      {m}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12 }}>
              <div className="field">
                <label className="field-label">{t.profileModal.modSubpathLabel}</label>
                <input
                  type="text"
                  className="input font-mono"
                  value={modSubpath}
                  onChange={(e) => setModSubpath(e.target.value)}
                  placeholder={t.profileModal.modSubpathPlaceholder}
                />
              </div>

              <div className="field">
                <label className="field-label">{t.profileModal.namingTemplateLabel}</label>
                <input
                  type="text"
                  className="input font-mono"
                  value={namingTemplate}
                  onChange={(e) => setNamingTemplate(e.target.value)}
                />
                <span className="field-hint font-mono">{t.profileModal.namingTemplateHint}</span>
              </div>
            </div>

            <div
              style={{
                display: 'flex',
                flexWrap: 'wrap',
                gap: 16,
                padding: '10px 12px',
                borderRadius: 'var(--radius-md)',
                backgroundColor: 'var(--bg-obsidian)',
                border: '1px solid var(--border-hairline)',
              }}
            >
              <label className="checkbox-row">
                <input
                  type="checkbox"
                  checked={extractArchives}
                  onChange={(e) => setExtractArchives(e.target.checked)}
                />
                <span>{t.profileModal.extractArchivesLabel}</span>
              </label>

              <label className="checkbox-row">
                <input
                  type="checkbox"
                  checked={extractGma}
                  onChange={(e) => setExtractGma(e.target.checked)}
                />
                <span>{t.profileModal.extractGmaLabel}</span>
              </label>

              <label className="checkbox-row">
                <input
                  type="checkbox"
                  checked={generateParadoxMod}
                  onChange={(e) => setGenerateParadoxMod(e.target.checked)}
                />
                <span>{t.profileModal.generateParadoxLabel}</span>
              </label>
            </div>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12 }}>
              <div className="field">
                <label className="field-label">{t.profileModal.exeNamesLabel}</label>
                <input
                  type="text"
                  className="input font-mono"
                  value={exeNamesText}
                  onChange={(e) => setExeNamesText(e.target.value)}
                  placeholder={t.profileModal.exeNamesPlaceholder}
                />
              </div>

              <div className="field">
                <label className="field-label">{t.profileModal.fileExtensionsLabel}</label>
                <input
                  type="text"
                  className="input font-mono"
                  value={fileExtensionsText}
                  onChange={(e) => setFileExtensionsText(e.target.value)}
                  placeholder={t.profileModal.fileExtensionsPlaceholder}
                />
              </div>
            </div>

            <div className="field">
              <label className="field-label">{t.profileModal.notesLabel}</label>
              <textarea
                className="textarea"
                value={notes}
                onChange={(e) => setNotes(e.target.value)}
                placeholder={t.profileModal.notesPlaceholder}
              />
            </div>
          </div>

          <div className="modal-footer">
            <button type="button" className="btn" onClick={onClose} disabled={saving}>
              {t.app.cancel}
            </button>
            <button type="submit" className="btn btn-primary" disabled={saving}>
              {t.app.save}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
