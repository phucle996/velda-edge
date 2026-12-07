import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import i18n, { isSupportedLocale, type Locale } from '../i18n';

export type ThemeMode = 'dark' | 'light' | 'system';
export type AccentColor = 'blue' | 'ember' | 'emerald' | 'violet' | 'rose' | 'cyan';
export type CornerStyle = 'rounded' | 'sharp';
export type Density = 'comfortable' | 'compact';
export type FontFamily = 'inter' | 'jakarta' | 'system' | 'mono';
export type FontSize = 'sm' | 'md' | 'lg';

export interface AccentPreset {
  id: AccentColor;
  swatch: string;
  light: string;
  lightHover: string;
  dark: string;
  darkHover: string;
  railFrom: string;
  railTo: string;
  softLight: string;
  softDark: string;
  ring: string;
}

export const ACCENT_PRESETS: Record<AccentColor, AccentPreset> = {
  blue: {
    id: 'blue',
    swatch: '#3871DC',
    light: '#3871DC',
    lightHover: '#2F63C7',
    dark: '#5794F2',
    darkHover: '#4B87E8',
    railFrom: '#5794F2',
    railTo: '#3871DC',
    softLight: 'rgba(56, 113, 220, 0.12)',
    softDark: 'rgba(87, 148, 242, 0.16)',
    ring: 'rgba(56, 113, 220, 0.25)',
  },
  ember: {
    id: 'ember',
    swatch: '#FF780A',
    light: '#EA580C',
    lightHover: '#C2410C',
    dark: '#FF9830',
    darkHover: '#FF780A',
    railFrom: '#FF9830',
    railTo: '#FF780A',
    softLight: 'rgba(234, 88, 12, 0.12)',
    softDark: 'rgba(255, 152, 48, 0.16)',
    ring: 'rgba(234, 88, 12, 0.25)',
  },
  emerald: {
    id: 'emerald',
    swatch: '#10B981',
    light: '#059669',
    lightHover: '#047857',
    dark: '#34D399',
    darkHover: '#10B981',
    railFrom: '#34D399',
    railTo: '#059669',
    softLight: 'rgba(5, 150, 105, 0.12)',
    softDark: 'rgba(52, 211, 153, 0.16)',
    ring: 'rgba(5, 150, 105, 0.25)',
  },
  violet: {
    id: 'violet',
    swatch: '#8B5CF6',
    light: '#7C3AED',
    lightHover: '#6D28D9',
    dark: '#A78BFA',
    darkHover: '#8B5CF6',
    railFrom: '#A78BFA',
    railTo: '#7C3AED',
    softLight: 'rgba(124, 58, 237, 0.12)',
    softDark: 'rgba(167, 139, 250, 0.16)',
    ring: 'rgba(124, 58, 237, 0.25)',
  },
  rose: {
    id: 'rose',
    swatch: '#F43F5E',
    light: '#E11D48',
    lightHover: '#BE123C',
    dark: '#FB7185',
    darkHover: '#F43F5E',
    railFrom: '#FB7185',
    railTo: '#E11D48',
    softLight: 'rgba(225, 29, 72, 0.12)',
    softDark: 'rgba(251, 113, 133, 0.16)',
    ring: 'rgba(225, 29, 72, 0.25)',
  },
  cyan: {
    id: 'cyan',
    swatch: '#06B6D4',
    light: '#0891B2',
    lightHover: '#0E7490',
    dark: '#22D3EE',
    darkHover: '#06B6D4',
    railFrom: '#22D3EE',
    railTo: '#0891B2',
    softLight: 'rgba(8, 145, 178, 0.12)',
    softDark: 'rgba(34, 211, 238, 0.16)',
    ring: 'rgba(8, 145, 178, 0.25)',
  },
};

export const ACCENT_LIST: AccentPreset[] = Object.values(ACCENT_PRESETS);

export const FONT_STACKS: Record<FontFamily, string> = {
  inter: '"Inter Variable", "Inter", ui-sans-serif, system-ui, sans-serif',
  jakarta: '"Plus Jakarta Sans Variable", "Plus Jakarta Sans", ui-sans-serif, system-ui, sans-serif',
  system: 'ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif',
  mono: '"JetBrains Mono Variable", ui-monospace, SFMono-Regular, Menlo, monospace',
};

interface StoredSettings {
  theme: ThemeMode;
  accent: AccentColor;
  radius: CornerStyle;
  locale: Locale;
  density: Density;
  fontFamily: FontFamily;
  fontSize: FontSize;
}

const DEFAULT_SETTINGS: StoredSettings = {
  theme: 'dark',
  accent: 'blue',
  radius: 'rounded',
  locale: 'en',
  density: 'comfortable',
  fontFamily: 'inter',
  fontSize: 'md',
};

const STORAGE_KEY = 'velda-settings-v1';

function loadSettings(): StoredSettings {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<StoredSettings>;
      return {
        theme:
          parsed.theme === 'dark' || parsed.theme === 'light' || parsed.theme === 'system'
            ? parsed.theme
            : DEFAULT_SETTINGS.theme,
        accent:
          parsed.accent && parsed.accent in ACCENT_PRESETS
            ? parsed.accent
            : DEFAULT_SETTINGS.accent,
        radius:
          parsed.radius === 'rounded' || parsed.radius === 'sharp'
            ? parsed.radius
            : DEFAULT_SETTINGS.radius,
        locale: isSupportedLocale(parsed.locale) ? parsed.locale : DEFAULT_SETTINGS.locale,
        density:
          parsed.density === 'compact' || parsed.density === 'comfortable'
            ? parsed.density
            : DEFAULT_SETTINGS.density,
        fontFamily:
          parsed.fontFamily && parsed.fontFamily in FONT_STACKS
            ? parsed.fontFamily
            : DEFAULT_SETTINGS.fontFamily,
        fontSize:
          parsed.fontSize === 'sm' || parsed.fontSize === 'md' || parsed.fontSize === 'lg'
            ? parsed.fontSize
            : DEFAULT_SETTINGS.fontSize,
      };
    }
    const legacyTheme = localStorage.getItem('velda-theme');
    if (legacyTheme === 'light' || legacyTheme === 'dark') {
      return { ...DEFAULT_SETTINGS, theme: legacyTheme };
    }
  } catch {
  }
  return DEFAULT_SETTINGS;
}

interface SettingsContextValue extends StoredSettings {
  resolvedTheme: 'dark' | 'light';
  settingsOpen: boolean;
  setSettingsOpen: (open: boolean) => void;
  setTheme: (theme: ThemeMode) => void;
  setAccent: (accent: AccentColor) => void;
  setRadius: (radius: CornerStyle) => void;
  setLocale: (locale: Locale) => void;
  setDensity: (density: Density) => void;
  setFontFamily: (fontFamily: FontFamily) => void;
  setFontSize: (fontSize: FontSize) => void;
  resetDefaults: () => void;
}

const SettingsContext = createContext<SettingsContextValue | null>(null);

export function SettingsProvider({ children }: { children: ReactNode }) {
  const [settings, setSettings] = useState<StoredSettings>(loadSettings);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [systemDark, setSystemDark] = useState(() =>
    typeof window !== 'undefined' && window.matchMedia
      ? window.matchMedia('(prefers-color-scheme: dark)').matches
      : true,
  );

  useEffect(() => {
    if (!window.matchMedia) return;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  const resolvedTheme: 'dark' | 'light' =
    settings.theme === 'system' ? (systemDark ? 'dark' : 'light') : settings.theme;

  useEffect(() => {
    const root = document.documentElement;
    if (resolvedTheme === 'dark') {
      root.classList.add('dark');
    } else {
      root.classList.remove('dark');
    }
    root.lang = settings.locale;
    root.dataset.density = settings.density;
    root.dataset.radius = settings.radius;
    root.dataset.fontSize = settings.fontSize;

    const stack = FONT_STACKS[settings.fontFamily];
    root.style.setProperty('--velda-font-sans', stack);

    const preset = ACCENT_PRESETS[settings.accent];
    root.style.setProperty('--velda-accent', preset.light);
    root.style.setProperty('--velda-accent-hover', preset.lightHover);
    root.style.setProperty('--velda-accent-dark', preset.dark);
    root.style.setProperty('--velda-accent-dark-hover', preset.darkHover);
    root.style.setProperty('--velda-rail-from', preset.railFrom);
    root.style.setProperty('--velda-rail-to', preset.railTo);
    root.style.setProperty('--velda-accent-soft', resolvedTheme === 'dark' ? preset.softDark : preset.softLight);
    root.style.setProperty('--velda-accent-ring', preset.ring);

    if (i18n.language !== settings.locale) {
      void i18n.changeLanguage(settings.locale);
    }

    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(settings));
      localStorage.setItem('velda-theme', resolvedTheme);
    } catch {
    }
  }, [settings, resolvedTheme]);

  const setTheme = useCallback(
    (theme: ThemeMode) => setSettings((s) => ({ ...s, theme })),
    [],
  );
  const setAccent = useCallback(
    (accent: AccentColor) => setSettings((s) => ({ ...s, accent })),
    [],
  );
  const setRadius = useCallback(
    (radius: CornerStyle) => setSettings((s) => ({ ...s, radius })),
    [],
  );
  const setLocale = useCallback(
    (locale: Locale) => setSettings((s) => ({ ...s, locale })),
    [],
  );
  const setDensity = useCallback(
    (density: Density) => setSettings((s) => ({ ...s, density })),
    [],
  );
  const setFontFamily = useCallback(
    (fontFamily: FontFamily) => setSettings((s) => ({ ...s, fontFamily })),
    [],
  );
  const setFontSize = useCallback(
    (fontSize: FontSize) => setSettings((s) => ({ ...s, fontSize })),
    [],
  );
  const resetDefaults = useCallback(() => setSettings(DEFAULT_SETTINGS), []);

  const value = useMemo<SettingsContextValue>(
    () => ({
      ...settings,
      resolvedTheme,
      settingsOpen,
      setSettingsOpen,
      setTheme,
      setAccent,
      setRadius,
      setLocale,
      setDensity,
      setFontFamily,
      setFontSize,
      resetDefaults,
    }),
    [
      settings,
      resolvedTheme,
      settingsOpen,
      setTheme,
      setAccent,
      setRadius,
      setLocale,
      setDensity,
      setFontFamily,
      setFontSize,
      resetDefaults,
    ],
  );

  return <SettingsContext.Provider value={value}>{children}</SettingsContext.Provider>;
}

export function useSettings(): SettingsContextValue {
  const ctx = useContext(SettingsContext);
  if (!ctx) throw new Error('useSettings must be used inside SettingsProvider');
  return ctx;
}
