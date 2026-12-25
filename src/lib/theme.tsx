import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react';
import { convertFileSrc } from '@tauri-apps/api/core';
import vermilionAlleyBg from '../assets/theme-vermilion-alley.jpg';
import { isTauriRuntime } from './tauri';

export type AppTheme = 'obsidian' | 'vermilion_alley';

const THEME_STORAGE_KEY = 'sworkshop-theme';

function readInitialTheme(): AppTheme {
  try {
    const saved = window.localStorage.getItem(THEME_STORAGE_KEY);
    if (saved === 'obsidian' || saved === 'vermilion_alley') {
      return saved;
    }
  } catch {
    // Ignore storage access errors
  }
  return 'obsidian';
}

export function applyThemeToDocument(theme: AppTheme): void {
  const root = document.documentElement;
  root.dataset.theme = theme;
  if (theme === 'vermilion_alley') {
    root.style.setProperty('--theme-wallpaper', `url("${vermilionAlleyBg}")`);
  } else {
    root.style.removeProperty('--theme-wallpaper');
  }
}

interface ThemeContextValue {
  theme: AppTheme;
  setTheme: (next: AppTheme) => void;
  toggleTheme: () => void;
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [theme, setThemeState] = useState<AppTheme>(() => {
    const initial = readInitialTheme();
    applyThemeToDocument(initial);
    return initial;
  });

  useEffect(() => {
    applyThemeToDocument(theme);
    try {
      window.localStorage.setItem(THEME_STORAGE_KEY, theme);
    } catch {
      // Ignore storage errors
    }
  }, [theme]);

  const setTheme = useCallback((next: AppTheme) => {
    setThemeState(next);
  }, []);

  const toggleTheme = useCallback(() => {
    setThemeState((prev) => (prev === 'obsidian' ? 'vermilion_alley' : 'obsidian'));
  }, []);

  const value = useMemo(
    () => ({ theme, setTheme, toggleTheme }),
    [theme, setTheme, toggleTheme],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) {
    throw new Error('useTheme must be used inside ThemeProvider');
  }
  return ctx;
}

// --- User appearance overrides (accent color + custom wallpaper) ---

export interface AppearanceSettings {
  accentColor: string;
  customBgEnabled: boolean;
  customBgPath: string;
  customBgOpacity: number;
}

const ACCENT_VARS = [
  '--accent-steel',
  '--accent-steel-hover',
  '--accent-steel-muted',
  '--accent-steel-ring',
  '--accent-rail-gradient',
];

function parseHexColor(input: string): { r: number; g: number; b: number } | null {
  const hex = input.trim().replace(/^#/, '');
  if (!/^[0-9a-fA-F]{3}$|^[0-9a-fA-F]{6}$/.test(hex)) {
    return null;
  }
  const full = hex.length === 3 ? hex.split('').map((c) => c + c).join('') : hex;
  return {
    r: Number.parseInt(full.slice(0, 2), 16),
    g: Number.parseInt(full.slice(2, 4), 16),
    b: Number.parseInt(full.slice(4, 6), 16),
  };
}

function mixWithWhite(rgb: { r: number; g: number; b: number }, amount: number): string {
  const mix = (value: number) => Math.round(value + (255 - value) * amount);
  return `rgb(${mix(rgb.r)}, ${mix(rgb.g)}, ${mix(rgb.b)})`;
}

export function applyAppearance(appearance: AppearanceSettings): void {
  const root = document.documentElement;

  const rgb = parseHexColor(appearance.accentColor);
  if (rgb) {
    const base = `rgb(${rgb.r}, ${rgb.g}, ${rgb.b})`;
    root.style.setProperty('--accent-steel', base);
    root.style.setProperty('--accent-steel-hover', mixWithWhite(rgb, 0.2));
    root.style.setProperty('--accent-steel-muted', `rgba(${rgb.r}, ${rgb.g}, ${rgb.b}, 0.14)`);
    root.style.setProperty('--accent-steel-ring', `rgba(${rgb.r}, ${rgb.g}, ${rgb.b}, 0.28)`);
    root.style.setProperty(
      '--accent-rail-gradient',
      `linear-gradient(180deg, ${mixWithWhite(rgb, 0.28)} 0%, ${base} 100%)`,
    );
  } else {
    ACCENT_VARS.forEach((name) => root.style.removeProperty(name));
  }

  const opacity = Math.min(100, Math.max(0, appearance.customBgOpacity)) / 100;
  if (appearance.customBgEnabled && appearance.customBgPath.trim()) {
    const source = appearance.customBgPath.trim();
    const url = isTauriRuntime() ? convertFileSrc(source) : source;
    root.style.setProperty('--theme-wallpaper', `url("${url}")`);
    root.style.setProperty('--theme-wallpaper-opacity', String(opacity));
    root.dataset.customBg = 'true';
  } else {
    delete root.dataset.customBg;
    root.style.removeProperty('--theme-wallpaper-opacity');
  }
}

export function useApplyAppearance(appearance: AppearanceSettings | null): void {
  const { theme } = useTheme();
  const accent = appearance?.accentColor ?? '';
  const enabled = appearance?.customBgEnabled ?? false;
  const path = appearance?.customBgPath ?? '';
  const opacity = appearance?.customBgOpacity ?? 56;

  useEffect(() => {
    // Restore the theme's own wallpaper before layering user overrides on top.
    applyThemeToDocument(theme);
    applyAppearance({
      accentColor: accent,
      customBgEnabled: enabled,
      customBgPath: path,
      customBgOpacity: opacity,
    });
  }, [theme, accent, enabled, path, opacity]);
}
