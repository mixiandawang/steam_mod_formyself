import { useEffect, useState, type FormEvent } from 'react';
import { KeyRound, Loader2, ShieldCheck, Smartphone, X } from 'lucide-react';
import { useI18n } from '../i18n';
import type { SteamAuthPromptEvent } from '../types/contracts';

export interface SteamAuthModalProps {
  prompt: SteamAuthPromptEvent | null;
  onSubmit: (requestId: string, secret: string) => Promise<void>;
  onCancel: (requestId: string) => Promise<void>;
}

export function SteamAuthModal({ prompt, onSubmit, onCancel }: SteamAuthModalProps) {
  const { t } = useI18n();
  const [secret, setSecret] = useState('');
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    setSecret('');
    setSubmitting(false);
  }, [prompt?.requestId, prompt?.promptType]);

  if (!prompt) {
    return null;
  }

  const isMobileConfirm = prompt.promptType === 'steam_guard_mobile_confirm';
  const isPassword = prompt.promptType === 'password';
  const isEmail = prompt.promptType === 'steam_guard_email';

  const title = isPassword
    ? t.authModal.passwordTitle
    : isEmail
      ? t.authModal.emailTitle
      : isMobileConfirm
        ? t.authModal.mobileTitle
        : t.authModal.totpTitle;

  const hint = isPassword
    ? t.authModal.passwordHint
    : isEmail
      ? t.authModal.emailHint
      : isMobileConfirm
        ? t.authModal.mobileHint
        : t.authModal.totpHint;

  const placeholder = isPassword
    ? t.authModal.passwordPlaceholder
    : isEmail
      ? t.authModal.emailPlaceholder
      : t.authModal.totpPlaceholder;

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (isMobileConfirm || submitting) return;
    const trimmed = isPassword ? secret : secret.trim();
    if (!trimmed) return;
    setSubmitting(true);
    try {
      await onSubmit(prompt.requestId, trimmed);
    } finally {
      setSecret('');
      setSubmitting(false);
    }
  };

  const handleCancel = async () => {
    if (submitting) return;
    setSubmitting(true);
    setSecret('');
    try {
      await onCancel(prompt.requestId);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="steam-auth-title">
      <div className="modal-panel modal-sm">
        <div className="modal-header">
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            {isMobileConfirm ? (
              <Smartphone size={16} style={{ color: 'var(--accent-steel)' }} />
            ) : isPassword ? (
              <KeyRound size={16} style={{ color: 'var(--accent-steel)' }} />
            ) : (
              <ShieldCheck size={16} style={{ color: 'var(--accent-steel)' }} />
            )}
            <h2 id="steam-auth-title" className="modal-title">
              {t.authModal.title}
            </h2>
          </div>
          <button
            type="button"
            className="btn btn-icon btn-ghost"
            onClick={handleCancel}
            disabled={submitting}
            aria-label={t.app.closeBtn}
          >
            <X size={15} />
          </button>
        </div>

        <form onSubmit={handleSubmit}>
          <div className="modal-body">
            {prompt.username && (
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  padding: '8px 10px',
                  borderRadius: 'var(--radius-md)',
                  backgroundColor: 'var(--bg-obsidian)',
                  border: '1px solid var(--border-hairline)',
                }}
              >
                <span className="text-secondary" style={{ fontSize: 12 }}>
                  {t.authModal.accountLabel}
                </span>
                <span className="font-mono" style={{ fontWeight: 600 }}>
                  {prompt.username}
                </span>
              </div>
            )}

            <div>
              <div style={{ fontWeight: 600, marginBottom: 4 }}>{title}</div>
              <div className="text-secondary" style={{ fontSize: 12 }}>
                {hint}
              </div>
            </div>

            {prompt.message && (
              <div
                className="font-mono"
                style={{
                  padding: '7px 10px',
                  fontSize: 11.5,
                  borderRadius: 'var(--radius-sm)',
                  backgroundColor: 'var(--bg-obsidian)',
                  border: '1px solid var(--border-hairline)',
                  color: 'var(--text-secondary)',
                }}
              >
                {prompt.message}
              </div>
            )}

            {isMobileConfirm ? (
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 10,
                  padding: '12px 14px',
                  borderRadius: 'var(--radius-md)',
                  backgroundColor: 'var(--accent-steel-muted)',
                  border: '1px solid rgba(75, 163, 255, 0.35)',
                  color: 'var(--text-primary)',
                }}
              >
                <Loader2 size={16} className="spin" style={{ color: 'var(--accent-steel)' }} />
                <span>{t.authModal.mobileWaiting}</span>
              </div>
            ) : (
              <div className="field">
                <input
                  type={isPassword ? 'password' : 'text'}
                  className={`input ${!isPassword ? 'font-mono' : ''}`}
                  value={secret}
                  onChange={(e) => setSecret(e.target.value)}
                  placeholder={placeholder}
                  autoFocus
                  autoComplete="off"
                  disabled={submitting}
                />
              </div>
            )}
          </div>

          <div className="modal-footer">
            <button
              type="button"
              className="btn btn-danger"
              onClick={handleCancel}
              disabled={submitting}
            >
              {t.authModal.cancelLogin}
            </button>
            {!isMobileConfirm && (
              <button
                type="submit"
                className="btn btn-primary"
                disabled={submitting || secret.trim().length === 0}
              >
                {t.authModal.submit}
              </button>
            )}
          </div>
        </form>
      </div>
    </div>
  );
}
