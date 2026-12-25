import React, { createContext, useContext, useMemo } from 'react';
import type { Language } from '../types/contracts';
import { en, type TranslationDict } from './en';
import { vi } from './vi';
import { zh } from './zh';

const dictionaries: Record<Language, TranslationDict> = {
  en,
  vi: mergeDeep(en, vi as unknown as TranslationDict) as TranslationDict,
  zh,
};

/** Fills keys missing from a partial dictionary with the English fallback. */
function mergeDeep<T>(fallback: T, override: T): T {
  if (
    typeof fallback !== 'object' ||
    fallback === null ||
    typeof override !== 'object' ||
    override === null ||
    Array.isArray(fallback)
  ) {
    return (override ?? fallback) as T;
  }
  const out: Record<string, unknown> = { ...(fallback as Record<string, unknown>) };
  for (const [key, value] of Object.entries(override as Record<string, unknown>)) {
    const base = (fallback as Record<string, unknown>)[key];
    out[key] =
      base && typeof base === 'object' && value && typeof value === 'object'
        ? mergeDeep(base, value)
        : value;
  }
  return out as T;
}

export interface I18nContextValue {
  lang: Language;
  setLang: (lang: Language) => void;
  t: TranslationDict;
}

const I18nContext = createContext<I18nContextValue>({
  lang: 'en',
  setLang: () => {},
  t: en,
});

export interface I18nProviderProps {
  lang: Language;
  setLang: (lang: Language) => void;
  children: React.ReactNode;
}

export function I18nProvider({ lang, setLang, children }: I18nProviderProps) {
  const value = useMemo<I18nContextValue>(
    () => ({
      lang,
      setLang,
      t: dictionaries[lang] ?? en,
    }),
    [lang, setLang],
  );

  return React.createElement(I18nContext.Provider, { value }, children);
}

export function useI18n(): I18nContextValue {
  return useContext(I18nContext);
}

export function formatTemplate(template: string, vars: Record<string, string | number>): string {
  return template.replace(/\{(\w+)\}/g, (match, key) =>
    Object.prototype.hasOwnProperty.call(vars, key) ? String(vars[key]) : match,
  );
}
