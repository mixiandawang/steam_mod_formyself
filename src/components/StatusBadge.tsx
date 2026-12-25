import { useI18n } from '../i18n';
import type { StatusBadgeValue } from '../types/contracts';

export interface StatusBadgeProps {
  status: StatusBadgeValue;
  label?: string;
}

function getBadgeTone(status: StatusBadgeValue): string {
  switch (status) {
    case 'completed':
    case 'enabled':
    case 'http_fast_path':
      return 'badge-success';
    case 'downloading':
    case 'resolving':
    case 'installing':
    case 'steamcmd':
      return 'badge-accent';
    case 'paused':
    case 'update_available':
    case 'awaiting_game_folder':
      return 'badge-warning';
    case 'failed':
    case 'cancelled':
      return 'badge-danger';
    case 'queued':
    case 'pending':
    case 'disabled':
    default:
      return '';
  }
}

function isLiveStatus(status: StatusBadgeValue): boolean {
  return status === 'downloading' || status === 'resolving' || status === 'installing';
}

export function StatusBadge({ status, label }: StatusBadgeProps) {
  const { t } = useI18n();
  const tone = getBadgeTone(status);
  const text = label ?? t.status[status];

  return (
    <span className={`badge ${tone}`}>
      <span className={`status-dot ${isLiveStatus(status) ? 'pulse-dot' : ''}`} aria-hidden="true" />
      <span>{text}</span>
    </span>
  );
}
