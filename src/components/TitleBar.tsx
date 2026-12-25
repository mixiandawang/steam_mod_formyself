import { useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { motion } from 'framer-motion';
import { Copy as RestoreIcon, Minus, Square, X } from 'lucide-react';
import { useI18n } from '../i18n';
import { SPRING_SNAPPY } from '../lib/motion';
import { useTheme } from '../lib/theme';
import { isTauriRuntime } from '../lib/tauri';
import type { AuthMode } from '../types/contracts';

export interface TitleBarProps {
  isPortable: boolean;
  authMode: AuthMode;
  steamUsername: string;
}

export function TitleBar({ isPortable }: TitleBarProps) {
  const { lang, setLang, t } = useI18n();
  const { theme, toggleTheme } = useTheme();
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!isTauriRuntime()) {
      return;
    }
    const win = getCurrentWindow();
    let mounted = true;
    win.isMaximized()
      .then((val) => {
        if (mounted) {
          setMaximized(val);
        }
      })
      .catch(() => {});

    let unlisten: (() => void) | undefined;
    win.onResized(async () => {
      try {
        const val = await win.isMaximized();
        if (mounted) {
          setMaximized(val);
        }
      } catch {
        // Ignore transient window state query errors
      }
    })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      mounted = false;
      if (unlisten) {
        unlisten();
      }
    };
  }, []);

  const handleMinimize = async () => {
    if (!isTauriRuntime()) return;
    await getCurrentWindow().minimize();
  };

  const handleToggleMaximize = async () => {
    if (!isTauriRuntime()) return;
    const win = getCurrentWindow();
    await win.toggleMaximize();
    const val = await win.isMaximized();
    setMaximized(val);
  };

  const handleClose = async () => {
    if (!isTauriRuntime()) return;
    await getCurrentWindow().close();
  };

  const toggleLanguage = () => {
    setLang(lang === 'en' ? 'vi' : lang === 'vi' ? 'zh' : 'en');
  };

  return (
    <header className="titlebar">
      <div className="titlebar-drag" data-tauri-drag-region>
        <div className="titlebar-brand" data-tauri-drag-region>
          <svg
            width="19"
            height="19"
            viewBox="0 0 24 24"
            fill="none"
            aria-hidden="true"
            data-tauri-drag-region
          >
            <rect
              x="2.25"
              y="2.25"
              width="19.5"
              height="19.5"
              rx="6"
              fill="var(--bg-surface)"
              stroke="var(--accent-steel)"
              strokeOpacity="0.7"
              strokeWidth="1.5"
            />
            <path
              d="M12 6.75V14.25M12 14.25L8.75 11M12 14.25L15.25 11"
              stroke="var(--text-primary)"
              strokeWidth="1.75"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
            <path
              d="M8 17.25H16"
              stroke="var(--accent-steel)"
              strokeWidth="1.75"
              strokeLinecap="round"
            />
          </svg>
          <span data-tauri-drag-region>{t.app.name}</span>
        </div>

        <span className="titlebar-divider" aria-hidden="true" data-tauri-drag-region />

        <div className="titlebar-meta" data-tauri-drag-region>
          <span className={`titlebar-pill ${isPortable ? 'portable' : ''}`}>
            {isPortable ? t.app.portable : t.app.standard}
          </span>
        </div>
      </div>

      <div className="titlebar-actions">
        <motion.button
          type="button"
          className="titlebar-theme-btn"
          onClick={toggleTheme}
          whileHover={{ scale: 1.02 }}
          whileTap={{ scale: 0.96 }}
          transition={SPRING_SNAPPY}
          title={t.app.switchThemeTooltip}
          aria-label={t.app.switchThemeTooltip}
        >
          <motion.span
            key={theme}
            initial={{ scale: 0.6, rotate: -90 }}
            animate={{ scale: 1, rotate: 0 }}
            transition={SPRING_SNAPPY}
            className={`theme-swatch ${theme === 'vermilion_alley' ? 'vermilion' : 'obsidian'}`}
            aria-hidden="true"
          />
          <span>
            {theme === 'vermilion_alley' ? t.settings.themeVermilionAlley : t.settings.themeObsidian}
          </span>
        </motion.button>

        <button
          type="button"
          className="titlebar-lang-toggle"
          onClick={toggleLanguage}
          title={t.app.switchLangTooltip}
          aria-label={t.app.switchLangTooltip}
        >
          <span className={`titlebar-lang-chip ${lang === 'en' ? 'active' : ''}`}>
            {lang === 'en' && (
              <motion.span
                layoutId="titlebar-lang-pill"
                className="titlebar-lang-pill"
                transition={SPRING_SNAPPY}
              />
            )}
            <span className="titlebar-lang-label">EN</span>
          </span>
          <span className={`titlebar-lang-chip ${lang === 'vi' ? 'active' : ''}`}>
            {lang === 'vi' && (
              <motion.span
                layoutId="titlebar-lang-pill"
                className="titlebar-lang-pill"
                transition={SPRING_SNAPPY}
              />
            )}
            <span className="titlebar-lang-label">VI</span>
          </span>
          <span className={`titlebar-lang-chip ${lang === 'zh' ? 'active' : ''}`}>
            {lang === 'zh' && (
              <motion.span
                layoutId="titlebar-lang-pill"
                className="titlebar-lang-pill"
                transition={SPRING_SNAPPY}
              />
            )}
            <span className="titlebar-lang-label">中</span>
          </span>
        </button>

        <button
          type="button"
          className="titlebar-win-btn"
          onClick={handleMinimize}
          title={t.app.minimize}
          aria-label={t.app.minimize}
        >
          <Minus size={13} strokeWidth={1.6} />
        </button>

        <button
          type="button"
          className="titlebar-win-btn"
          onClick={handleToggleMaximize}
          title={maximized ? t.app.restore : t.app.maximize}
          aria-label={maximized ? t.app.restore : t.app.maximize}
        >
          {maximized ? <RestoreIcon size={11.5} strokeWidth={1.6} /> : <Square size={11.5} strokeWidth={1.6} />}
        </button>

        <button
          type="button"
          className="titlebar-win-btn close"
          onClick={handleClose}
          title={t.app.close}
          aria-label={t.app.close}
        >
          <X size={13.5} strokeWidth={1.7} />
        </button>
      </div>
    </header>
  );
}
