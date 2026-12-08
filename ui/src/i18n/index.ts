import i18n from 'i18next';
import { initReactI18next } from 'react-i18next';
import en from './locales/en';

export type Locale = 'en' | 'vi' | 'zh' | 'ja' | 'ko' | 'es' | 'fr' | 'de';

export interface LocaleMeta {
  code: Locale;
  nativeLabel: string;
  shortCode: string;
}

export const SUPPORTED_LOCALES: LocaleMeta[] = [
  { code: 'en', nativeLabel: 'English', shortCode: 'EN' },
  { code: 'vi', nativeLabel: 'Tiếng Việt', shortCode: 'VI' },
  { code: 'zh', nativeLabel: '中文 (简体)', shortCode: 'ZH' },
  { code: 'ja', nativeLabel: '日本語', shortCode: 'JA' },
  { code: 'ko', nativeLabel: '한국어', shortCode: 'KO' },
  { code: 'es', nativeLabel: 'Español', shortCode: 'ES' },
  { code: 'fr', nativeLabel: 'Français', shortCode: 'FR' },
  { code: 'de', nativeLabel: 'Deutsch', shortCode: 'DE' },
];

export function isSupportedLocale(val: unknown): val is Locale {
  return (
    val === 'en' ||
    val === 'vi' ||
    val === 'zh' ||
    val === 'ja' ||
    val === 'ko' ||
    val === 'es' ||
    val === 'fr' ||
    val === 'de'
  );
}

const localeLoaders: Record<Exclude<Locale, 'en'>, () => Promise<{ default: Record<string, unknown> }>> = {
  vi: () => import('./locales/vi'),
  zh: () => import('./locales/zh'),
  ja: () => import('./locales/ja'),
  ko: () => import('./locales/ko'),
  es: () => import('./locales/es'),
  fr: () => import('./locales/fr'),
  de: () => import('./locales/de'),
};

export async function setActiveLocale(locale: Locale): Promise<void> {
  if (locale !== 'en' && !i18n.hasResourceBundle(locale, 'translation')) {
    const mod = await localeLoaders[locale]();
    i18n.addResourceBundle(locale, 'translation', mod.default, true, true);
  }
  if (i18n.language !== locale) {
    await i18n.changeLanguage(locale);
  }
}

function detectInitialLocale(): Locale {
  try {
    const raw = localStorage.getItem('velda-settings-v1');
    if (raw) {
      const parsed = JSON.parse(raw) as { locale?: unknown };
      if (isSupportedLocale(parsed.locale)) return parsed.locale;
    }
  } catch {
  }
  return 'en';
}

const initialLocale = detectInitialLocale();

void i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
  },
  lng: 'en',
  fallbackLng: 'en',
  interpolation: { escapeValue: false },
});

if (initialLocale !== 'en') {
  void setActiveLocale(initialLocale);
}

export default i18n;
