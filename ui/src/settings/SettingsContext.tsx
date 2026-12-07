import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';

export type ThemeMode = 'dark' | 'light' | 'system';
export type AccentColor = 'blue' | 'ember' | 'emerald' | 'violet' | 'rose' | 'cyan';
export type Locale = 'en' | 'vi';
export type Density = 'comfortable' | 'compact';
export type RefreshInterval = 0 | 15 | 30 | 60;

export interface AccentPreset {
  id: AccentColor;
  labelEn: string;
  labelVi: string;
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
    labelEn: 'Ocean Blue',
    labelVi: 'Xanh dương',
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
    labelEn: 'Ember Orange',
    labelVi: 'Cam lửa',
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
    labelEn: 'Emerald',
    labelVi: 'Xanh ngọc',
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
    labelEn: 'Violet',
    labelVi: 'Tím',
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
    labelEn: 'Rose',
    labelVi: 'Hồng đỏ',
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
    labelEn: 'Cyan',
    labelVi: 'Xanh lơ',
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

const MESSAGES = {
  en: {
    'nav.group.home': 'Home',
    'nav.group.mesh': 'Gateway Mesh (Draft)',
    'nav.group.obs': 'Observability',
    'nav.group.admin': 'Administration',
    'nav.group.me': 'Me',
    'nav.dashboard': 'Dashboard',
    'nav.listeners': 'Listeners',
    'nav.upstreams': 'Upstreams',
    'nav.routes': 'Routes',
    'nav.plugins': 'Plugins',
    'nav.etps': 'ETP Transports',
    'nav.tls': 'TLS / mTLS',
    'nav.obs.metrics': 'Metrics',
    'nav.obs.logs': 'Logs',
    'nav.obs.tracing': 'Tracing',
    'nav.obs.connections': 'Connections',
    'nav.changes': 'Change Requests',
    'nav.releases': 'Releases',
    'nav.configOps': 'Declarative Config',
    'nav.audit': 'Audit Logs',
    'nav.access': 'Users & Access',
    'nav.account': 'My Account',
    'topbar.unpublished': 'Unpublished Draft — Open PR',
    'topbar.refresh': 'Refresh release status',
    'topbar.switchLight': 'Switch to light theme',
    'topbar.switchDark': 'Switch to dark theme',
    'topbar.openAccount': 'Open My Account',
    'topbar.openSettings': 'Settings',
    'settings.title': 'Settings',
    'settings.subtitle': 'Customize appearance, language, console behavior, and session',
    'settings.appearance': 'Appearance',
    'settings.theme': 'Theme',
    'settings.themeDesc': 'Choose how Velda Edge Console looks on this device',
    'settings.theme.dark': 'Dark',
    'settings.theme.light': 'Light',
    'settings.theme.system': 'System',
    'settings.accent': 'Accent Color',
    'settings.accentDesc': 'Primary highlight color for buttons, switches, tabs, and active navigation',
    'settings.density': 'Interface Density',
    'settings.densityDesc': 'Adjust spacing for tables, forms, and navigation items',
    'settings.density.comfortable': 'Comfortable',
    'settings.density.compact': 'Compact',
    'settings.languageRegion': 'Language & Preferences',
    'settings.language': 'Language',
    'settings.languageDesc': 'Display language for navigation, controls, and console preferences',
    'settings.refresh': 'Sync Status Auto-Refresh',
    'settings.refreshDesc': 'How often the topbar polls control plane sync and release status',
    'settings.refresh.off': 'Off',
    'settings.account': 'Account & Session',
    'settings.signedInAs': 'Signed in as',
    'settings.manageAccount': 'My Account',
    'settings.reset': 'Reset defaults',
    'settings.signOut': 'Sign out',
    'settings.signingOut': 'Signing out…',
  },
  vi: {
    'nav.group.home': 'Trang chủ',
    'nav.group.mesh': 'Gateway Mesh (Bản nháp)',
    'nav.group.obs': 'Giám sát',
    'nav.group.admin': 'Quản trị',
    'nav.group.me': 'Cá nhân',
    'nav.dashboard': 'Tổng quan',
    'nav.listeners': 'Listeners',
    'nav.upstreams': 'Upstreams',
    'nav.routes': 'Routes',
    'nav.plugins': 'Plugins',
    'nav.etps': 'ETP Transports',
    'nav.tls': 'TLS / mTLS',
    'nav.obs.metrics': 'Chỉ số (Metrics)',
    'nav.obs.logs': 'Nhật ký (Logs)',
    'nav.obs.tracing': 'Truy vết (Tracing)',
    'nav.obs.connections': 'Kết nối',
    'nav.changes': 'Yêu cầu thay đổi',
    'nav.releases': 'Phiên bản phát hành',
    'nav.configOps': 'Cấu hình khai báo',
    'nav.audit': 'Nhật ký kiểm toán',
    'nav.access': 'Người dùng & Quyền',
    'nav.account': 'Tài khoản của tôi',
    'topbar.unpublished': 'Có bản nháp chưa phát hành — Mở PR',
    'topbar.refresh': 'Làm mới trạng thái phát hành',
    'topbar.switchLight': 'Chuyển sang giao diện sáng',
    'topbar.switchDark': 'Chuyển sang giao diện tối',
    'topbar.openAccount': 'Mở Tài khoản của tôi',
    'topbar.openSettings': 'Cài đặt',
    'settings.title': 'Cài đặt',
    'settings.subtitle': 'Tùy chỉnh giao diện, ngôn ngữ, hành vi bảng điều khiển và phiên đăng nhập',
    'settings.appearance': 'Giao diện',
    'settings.theme': 'Chế độ hiển thị',
    'settings.themeDesc': 'Chọn giao diện sáng, tối hoặc theo hệ thống trên thiết bị này',
    'settings.theme.dark': 'Tối',
    'settings.theme.light': 'Sáng',
    'settings.theme.system': 'Hệ thống',
    'settings.accent': 'Màu nhấn chủ đạo',
    'settings.accentDesc': 'Màu sắc cho nút bấm, công tắc, tab và thanh điều hướng đang chọn',
    'settings.density': 'Mật độ hiển thị',
    'settings.densityDesc': 'Điều chỉnh khoảng cách giữa các hàng bảng, biểu mẫu và menu',
    'settings.density.comfortable': 'Thoải mái',
    'settings.density.compact': 'Thu gọn',
    'settings.languageRegion': 'Ngôn ngữ & Tùy chọn',
    'settings.language': 'Ngôn ngữ',
    'settings.languageDesc': 'Ngôn ngữ hiển thị cho thanh điều hướng và các mục cài đặt',
    'settings.refresh': 'Tự động làm mới trạng thái đồng bộ',
    'settings.refreshDesc': 'Tần suất thanh trên cập nhật trạng thái bản nháp và bản phát hành',
    'settings.refresh.off': 'Tắt',
    'settings.account': 'Tài khoản & Phiên đăng nhập',
    'settings.signedInAs': 'Đang đăng nhập với',
    'settings.manageAccount': 'Tài khoản',
    'settings.reset': 'Khôi phục mặc định',
    'settings.signOut': 'Đăng xuất',
    'settings.signingOut': 'Đang đăng xuất…',
  },
} as const;

export type MessageKey = keyof (typeof MESSAGES)['en'];

interface StoredSettings {
  theme: ThemeMode;
  accent: AccentColor;
  locale: Locale;
  density: Density;
  refreshInterval: RefreshInterval;
}

const DEFAULT_SETTINGS: StoredSettings = {
  theme: 'dark',
  accent: 'blue',
  locale: 'en',
  density: 'comfortable',
  refreshInterval: 15,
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
        locale: parsed.locale === 'vi' || parsed.locale === 'en' ? parsed.locale : DEFAULT_SETTINGS.locale,
        density:
          parsed.density === 'compact' || parsed.density === 'comfortable'
            ? parsed.density
            : DEFAULT_SETTINGS.density,
        refreshInterval:
          parsed.refreshInterval === 0 ||
          parsed.refreshInterval === 15 ||
          parsed.refreshInterval === 30 ||
          parsed.refreshInterval === 60
            ? parsed.refreshInterval
            : DEFAULT_SETTINGS.refreshInterval,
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
  setLocale: (locale: Locale) => void;
  setDensity: (density: Density) => void;
  setRefreshInterval: (interval: RefreshInterval) => void;
  resetDefaults: () => void;
  t: (key: MessageKey) => string;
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

    const preset = ACCENT_PRESETS[settings.accent];
    root.style.setProperty('--velda-accent', preset.light);
    root.style.setProperty('--velda-accent-hover', preset.lightHover);
    root.style.setProperty('--velda-accent-dark', preset.dark);
    root.style.setProperty('--velda-accent-dark-hover', preset.darkHover);
    root.style.setProperty('--velda-rail-from', preset.railFrom);
    root.style.setProperty('--velda-rail-to', preset.railTo);
    root.style.setProperty('--velda-accent-soft', resolvedTheme === 'dark' ? preset.softDark : preset.softLight);
    root.style.setProperty('--velda-accent-ring', preset.ring);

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
  const setLocale = useCallback(
    (locale: Locale) => setSettings((s) => ({ ...s, locale })),
    [],
  );
  const setDensity = useCallback(
    (density: Density) => setSettings((s) => ({ ...s, density })),
    [],
  );
  const setRefreshInterval = useCallback(
    (refreshInterval: RefreshInterval) => setSettings((s) => ({ ...s, refreshInterval })),
    [],
  );
  const resetDefaults = useCallback(() => setSettings(DEFAULT_SETTINGS), []);

  const t = useCallback(
    (key: MessageKey) => MESSAGES[settings.locale][key],
    [settings.locale],
  );

  const value = useMemo<SettingsContextValue>(
    () => ({
      ...settings,
      resolvedTheme,
      settingsOpen,
      setSettingsOpen,
      setTheme,
      setAccent,
      setLocale,
      setDensity,
      setRefreshInterval,
      resetDefaults,
      t,
    }),
    [
      settings,
      resolvedTheme,
      settingsOpen,
      setTheme,
      setAccent,
      setLocale,
      setDensity,
      setRefreshInterval,
      resetDefaults,
      t,
    ],
  );

  return <SettingsContext.Provider value={value}>{children}</SettingsContext.Provider>;
}

export function useSettings(): SettingsContextValue {
  const ctx = useContext(SettingsContext);
  if (!ctx) throw new Error('useSettings must be used inside SettingsProvider');
  return ctx;
}
