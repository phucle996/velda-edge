import i18n from 'i18next';
import { initReactI18next } from 'react-i18next';
import en from './locales/en';
import vi from './locales/vi';
import zh from './locales/zh';
import ja from './locales/ja';
import ko from './locales/ko';
import es from './locales/es';
import fr from './locales/fr';
import de from './locales/de';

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

void i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
    vi: { translation: vi },
    zh: { translation: zh },
    ja: { translation: ja },
    ko: { translation: ko },
    es: { translation: es },
    fr: { translation: fr },
    de: { translation: de },
  },
  lng: detectInitialLocale(),
  fallbackLng: 'en',
  interpolation: { escapeValue: false },
});

export default i18n;
