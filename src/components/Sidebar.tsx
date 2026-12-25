import { motion } from 'framer-motion';
import {
  Compass,
  Download,
  FolderGit2,
  Gamepad2,
  Globe,
  Library,
  Settings,
  Star,
  Terminal,
  User,
} from 'lucide-react';
import { useI18n } from '../i18n';
import { SPRING_SNAPPY } from '../lib/motion';
import type { ActiveTab, AuthMode, SteamCmdStatus } from '../types/contracts';

export interface SidebarProps {
  activeTab: ActiveTab;
  onSelectTab: (tab: ActiveTab) => void;
  activeJobsCount: number;
  installedModsCount: number;
  updatesAvailableCount?: number;
  unmappedCount: number;
  steamcmdStatus: SteamCmdStatus | null;
  authMode?: AuthMode;
  steamUsername?: string;
  onOpenLogs: () => void;
}

export function Sidebar({
  activeTab,
  onSelectTab,
  activeJobsCount,
  installedModsCount,
  updatesAvailableCount = 0,
  unmappedCount,
  steamcmdStatus,
  authMode = 'anonymous',
  steamUsername = '',
  onOpenLogs,
}: SidebarProps) {
  const { lang, t } = useI18n();

  const primaryItems: Array<{
    id: ActiveTab;
    label: string;
    icon: typeof Download;
    badge?: number;
    badgeTone?: 'accent' | 'warning';
  }> = [
    {
      id: 'queue',
      label: t.nav.queue,
      icon: Download,
      badge: activeJobsCount > 0 ? activeJobsCount : undefined,
      badgeTone: 'accent',
    },
    {
      id: 'browser',
      label: t.nav.browser,
      icon: Compass,
    },
    {
      id: 'sources',
      label: t.nav.sources,
      icon: Globe,
    },
    {
      id: 'library',
      label: t.nav.library,
      icon: Library,
      badge: updatesAvailableCount > 0 ? updatesAvailableCount : installedModsCount > 0 ? installedModsCount : undefined,
      badgeTone: updatesAvailableCount > 0 ? 'warning' : undefined,
    },
    {
      id: 'mygames',
      label: t.nav.myGames,
      icon: Gamepad2,
    },
    {
      id: 'favorites',
      label: t.nav.favorites,
      icon: Star,
    },
  ];

  const systemItems: Array<{
    id: ActiveTab;
    label: string;
    icon: typeof Download;
    badge?: number;
    badgeTone?: 'accent' | 'warning';
  }> = [
    {
      id: 'games',
      label: t.nav.games,
      icon: FolderGit2,
      badge: unmappedCount > 0 ? unmappedCount : undefined,
      badgeTone: 'warning',
    },
    {
      id: 'settings',
      label: t.nav.settings,
      icon: Settings,
    },
  ];

  const steamcmdReady = Boolean(steamcmdStatus?.installed && steamcmdStatus?.bootstrapped);
  const steamcmdActive = Boolean(steamcmdStatus?.activeProcess);
  const authLabel =
    authMode === 'account' && steamUsername.trim().length > 0
      ? steamUsername.trim()
      : t.app.anonymous;

  const renderNavItem = (item: (typeof primaryItems)[number]) => {
    const Icon = item.icon;
    const isActive = activeTab === item.id;
    return (
      <motion.button
        key={item.id}
        type="button"
        className={`sidebar-item ${isActive ? 'active' : ''}`}
        onClick={() => onSelectTab(item.id)}
        whileTap={{ scale: 0.985 }}
        transition={SPRING_SNAPPY}
      >
        {isActive && (
          <>
            <motion.span
              layoutId="sidebar-active-pill"
              className="sidebar-active-pill"
              transition={SPRING_SNAPPY}
            />
            <motion.span
              layoutId="sidebar-active-rail"
              className="sidebar-active-rail"
              transition={SPRING_SNAPPY}
            />
          </>
        )}

        <span className="sidebar-item-left">
          <Icon
            size={15.5}
            strokeWidth={isActive ? 2 : 1.75}
            style={{
              color: isActive ? 'var(--accent-steel)' : 'var(--text-muted)',
              flexShrink: 0,
              transition: 'color var(--transition-fast)',
            }}
          />
          <span className="truncate">{item.label}</span>
        </span>
        {item.badge !== undefined && (
          <motion.span
            key={item.badge}
            initial={{ scale: 0.82 }}
            animate={{ scale: 1 }}
            transition={SPRING_SNAPPY}
            className={`sidebar-count ${item.badgeTone === 'warning' ? 'warning' : ''}`}
          >
            {item.badge}
          </motion.span>
        )}
      </motion.button>
    );
  };

  return (
    <aside className="sidebar">
      <div style={{ display: 'flex', flexDirection: 'column', gap: 18 }}>
        <nav className="sidebar-nav" aria-label="Primary Navigation">
          <div className="sidebar-section-label">Workshop</div>
          {primaryItems.map(renderNavItem)}
        </nav>

        <nav className="sidebar-nav" aria-label="Configuration Navigation">
          <div className="sidebar-section-label">{lang === 'vi' ? 'Hệ thống' : lang === 'zh' ? '系统' : 'System'}</div>
          {systemItems.map(renderNavItem)}
        </nav>
      </div>

      <div className="sidebar-footer">
        <div className="sidebar-status-card">
          <div className="sidebar-status-row">
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 7, minWidth: 0 }}>
              <Terminal size={12.5} strokeWidth={1.8} style={{ color: 'var(--text-muted)', flexShrink: 0 }} />
              <span className="truncate" style={{ fontSize: 11.5, color: 'var(--text-primary)', fontWeight: 500 }}>
                {steamcmdActive
                  ? t.nav.steamcmdBusy
                  : steamcmdReady
                    ? t.nav.steamcmdReady
                    : t.nav.steamcmdMissing}
              </span>
            </span>
            <span
              className={`status-dot ${steamcmdActive ? 'pulse-dot' : ''}`}
              style={{
                color: steamcmdActive
                  ? 'var(--accent-steel)'
                  : steamcmdReady
                    ? 'var(--status-success)'
                    : 'var(--status-warning)',
              }}
            />
          </div>

          <div className="sidebar-status-row" title={authLabel}>
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 7, minWidth: 0 }}>
              <User size={12} strokeWidth={1.8} style={{ color: 'var(--text-muted)', flexShrink: 0 }} />
              <span className="font-mono truncate" style={{ fontSize: 11, color: 'var(--text-secondary)' }}>
                {authLabel}
              </span>
            </span>
          </div>

          <div className="sidebar-metrics">
            <div className="sidebar-metric">
              <span className="sidebar-metric-label">{t.nav.activeJobs}</span>
              <span className="sidebar-metric-val">{activeJobsCount}</span>
            </div>
            <div className="sidebar-metric">
              <span className="sidebar-metric-label">{t.nav.installedMods}</span>
              <span className="sidebar-metric-val">{installedModsCount}</span>
            </div>
          </div>

          <button
            type="button"
            className="btn btn-sm btn-ghost"
            style={{ width: '100%', marginTop: 8, justifyContent: 'center' }}
            onClick={onOpenLogs}
          >
            <Terminal size={12} />
            <span>{t.logs.title}</span>
          </button>
        </div>
      </div>
    </aside>
  );
}
