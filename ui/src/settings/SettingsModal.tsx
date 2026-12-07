import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  Check,
  Globe,
  LogOut,
  Monitor,
  Moon,
  Palette,
  RotateCcw,
  Square,
  Sun,
  Type,
} from 'lucide-react';
import { useAuth } from '../auth/AuthContext';
import { Button, Modal, cn } from '../components/ui';
import { SUPPORTED_LOCALES } from '../i18n';
import {
  ACCENT_LIST,
  FONT_STACKS,
  useSettings,
  type CornerStyle,
  type Density,
  type FontFamily,
  type FontSize,
  type ThemeMode,
} from './SettingsContext';

export function SettingsModal() {
  const { user, logout } = useAuth();
  const { t } = useTranslation();
  const {
    theme,
    accent,
    radius,
    locale,
    density,
    fontFamily,
    fontSize,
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
  } = useSettings();

  const [loggingOut, setLoggingOut] = useState(false);

  const handleLogout = async () => {
    setLoggingOut(true);
    try {
      setSettingsOpen(false);
      await logout();
    } finally {
      setLoggingOut(false);
    }
  };

  const themeOptions: { value: ThemeMode; label: string; icon: typeof Moon }[] = [
    { value: 'dark', label: t('settings.themeDark'), icon: Moon },
    { value: 'light', label: t('settings.themeLight'), icon: Sun },
    { value: 'system', label: t('settings.themeSystem'), icon: Monitor },
  ];

  const radiusOptions: { value: CornerStyle; label: string }[] = [
    { value: 'rounded', label: t('settings.radiusRounded') },
    { value: 'sharp', label: t('settings.radiusSharp') },
  ];

  const densityOptions: { value: Density; label: string }[] = [
    { value: 'comfortable', label: t('settings.densityComfortable') },
    { value: 'compact', label: t('settings.densityCompact') },
  ];

  const fontOptions: { value: FontFamily; label: string }[] = [
    { value: 'inter', label: t('settings.fonts.inter') },
    { value: 'jakarta', label: t('settings.fonts.jakarta') },
    { value: 'system', label: t('settings.fonts.system') },
    { value: 'mono', label: t('settings.fonts.mono') },
  ];

  const fontSizeOptions: { value: FontSize; label: string }[] = [
    { value: 'sm', label: t('settings.fontSizes.sm') },
    { value: 'md', label: t('settings.fontSizes.md') },
    { value: 'lg', label: t('settings.fontSizes.lg') },
  ];

  return (
    <Modal
      open={settingsOpen}
      onClose={() => setSettingsOpen(false)}
      title={t('settings.title')}
      subtitle={t('settings.subtitle')}
      width="max-w-xl"
    >
      <div className="space-y-5">
        <section className="space-y-3.5">
          <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
            <Palette className="w-3.5 h-3.5" />
            <span>{t('settings.appearance')}</span>
          </div>

          <div className="space-y-2">
            <div>
              <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                {t('settings.theme')}
              </div>
              <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                {t('settings.themeDesc')}
              </div>
            </div>
            <div className="grid grid-cols-3 gap-2">
              {themeOptions.map((opt) => {
                const Icon = opt.icon;
                const active = theme === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    onClick={() => setTheme(opt.value)}
                    className={cn(
                      'flex items-center justify-center gap-2 rounded-md border px-3 py-2 text-xs font-medium transition-colors cursor-pointer',
                      active
                        ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                        : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] text-[#24292E] dark:text-[#CCCCDC] hover:border-slate-300 dark:hover:border-[#3E4552]',
                    )}
                  >
                    <Icon className="w-3.5 h-3.5 shrink-0" />
                    <span>{opt.label}</span>
                  </button>
                );
              })}
            </div>
          </div>

          <div className="space-y-2">
            <div>
              <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                {t('settings.accent')}
              </div>
              <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                {t('settings.accentDesc')}
              </div>
            </div>
            <div className="grid grid-cols-3 sm:grid-cols-6 gap-2">
              {ACCENT_LIST.map((preset) => {
                const active = accent === preset.id;
                const label = t(`settings.accents.${preset.id}`);
                return (
                  <button
                    key={preset.id}
                    type="button"
                    onClick={() => setAccent(preset.id)}
                    title={label}
                    className={cn(
                      'flex flex-col items-center gap-1.5 rounded-md border px-2 py-2 transition-colors cursor-pointer',
                      active
                        ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent-soft)]'
                        : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] hover:border-slate-300 dark:hover:border-[#3E4552]',
                    )}
                  >
                    <span
                      className="w-5 h-5 rounded-full flex items-center justify-center shadow-xs ring-2 ring-white/20"
                      style={{ backgroundColor: preset.swatch }}
                    >
                      {active && <Check className="w-3 h-3 text-white stroke-[2.75]" />}
                    </span>
                    <span className="text-[11px] font-medium text-[#24292E] dark:text-[#CCCCDC] truncate max-w-full">
                      {label}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
            <div className="flex items-start gap-2">
              <Square className="w-4 h-4 mt-0.5 text-slate-400 dark:text-[#8E95A5] shrink-0" />
              <div>
                <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  {t('settings.radius')}
                </div>
                <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  {t('settings.radiusDesc')}
                </div>
              </div>
            </div>
            <div className="inline-flex rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
              {radiusOptions.map((opt) => {
                const active = radius === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    onClick={() => setRadius(opt.value)}
                    className={cn(
                      'px-3 py-1 rounded text-xs font-medium transition-colors cursor-pointer',
                      active
                        ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white shadow-xs'
                        : 'text-slate-600 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]',
                    )}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                {t('settings.density')}
              </div>
              <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                {t('settings.densityDesc')}
              </div>
            </div>
            <div className="inline-flex rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
              {densityOptions.map((opt) => {
                const active = density === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    onClick={() => setDensity(opt.value)}
                    className={cn(
                      'px-3 py-1 rounded text-xs font-medium transition-colors cursor-pointer',
                      active
                        ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white shadow-xs'
                        : 'text-slate-600 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]',
                    )}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>
        </section>

        <div className="border-t border-[#DCE1E7] dark:border-[#2C3235]" />

        <section className="space-y-3.5">
          <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
            <Type className="w-3.5 h-3.5" />
            <span>{t('settings.typography')}</span>
          </div>

          <div className="space-y-2">
            <div>
              <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                {t('settings.fontFamily')}
              </div>
              <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                {t('settings.fontFamilyDesc')}
              </div>
            </div>
            <div className="grid grid-cols-2 gap-2">
              {fontOptions.map((opt) => {
                const active = fontFamily === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    onClick={() => setFontFamily(opt.value)}
                    style={{ fontFamily: FONT_STACKS[opt.value] }}
                    className={cn(
                      'flex items-center justify-between gap-2 rounded-md border px-3 py-2 text-xs font-medium transition-colors cursor-pointer text-left',
                      active
                        ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                        : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] text-[#24292E] dark:text-[#CCCCDC] hover:border-slate-300 dark:hover:border-[#3E4552]',
                    )}
                  >
                    <span className="truncate">{opt.label}</span>
                    <span className="text-[11px] opacity-65 shrink-0">Aa</span>
                  </button>
                );
              })}
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                {t('settings.fontSize')}
              </div>
              <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                {t('settings.fontSizeDesc')}
              </div>
            </div>
            <div className="inline-flex rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
              {fontSizeOptions.map((opt) => {
                const active = fontSize === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    onClick={() => setFontSize(opt.value)}
                    className={cn(
                      'px-3 py-1 rounded text-xs font-medium transition-colors cursor-pointer',
                      active
                        ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white shadow-xs'
                        : 'text-slate-600 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]',
                    )}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>
        </section>

        <div className="border-t border-[#DCE1E7] dark:border-[#2C3235]" />

        <section className="space-y-2.5">
          <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
            <Globe className="w-3.5 h-3.5" />
            <span>{t('settings.languageSection')}</span>
          </div>
          <div>
            <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
              {t('settings.language')}
            </div>
            <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
              {t('settings.languageDesc')}
            </div>
          </div>
          <div className="grid grid-cols-2 sm:grid-cols-4 gap-1.5">
            {SUPPORTED_LOCALES.map((item) => {
              const active = locale === item.code;
              return (
                <button
                  key={item.code}
                  type="button"
                  onClick={() => setLocale(item.code)}
                  className={cn(
                    'flex items-center gap-1.5 rounded-md border px-2.5 py-1.5 text-xs font-medium transition-colors cursor-pointer text-left',
                    active
                      ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                      : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] text-[#24292E] dark:text-[#CCCCDC] hover:border-slate-300 dark:hover:border-[#3E4552]',
                  )}
                >
                  <span className="mono text-[10px] opacity-65 shrink-0">{item.shortCode}</span>
                  <span className="truncate">{item.nativeLabel}</span>
                </button>
              );
            })}
          </div>
        </section>

        <div className="border-t border-[#DCE1E7] dark:border-[#2C3235]" />

        <section className="space-y-3">
          <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
            {t('settings.account')}
          </div>
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-3.5 py-2.5">
            <div className="flex items-center gap-2.5 min-w-0">
              {user?.has_avatar ? (
                <img
                  src={`/api/v1/auth/me/avatar?v=${encodeURIComponent(user.avatar_etag || '1')}`}
                  alt={user.username}
                  className="w-8 h-8 rounded-full object-cover shrink-0 ring-1 ring-[#30363D]"
                />
              ) : (
                <div
                  className="w-8 h-8 rounded-full flex items-center justify-center text-xs font-bold text-white uppercase shrink-0"
                  style={{
                    backgroundImage: 'linear-gradient(135deg, var(--velda-rail-from), var(--velda-rail-to))',
                  }}
                >
                  {user?.first_name?.[0] || user?.username?.[0] || 'U'}
                </div>
              )}
              <div className="min-w-0">
                <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                  {[user?.first_name, user?.last_name].filter(Boolean).join(' ') || user?.username}
                </div>
                <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] truncate">
                  {t('settings.signedInAs')}{' '}
                  <span className="mono font-medium text-[#24292E] dark:text-[#CCCCDC]">
                    {user?.username}
                  </span>{' '}
                  · <span className="mono">{user?.role}</span>
                </div>
              </div>
            </div>

            <Button size="sm" variant="danger" disabled={loggingOut} onClick={() => void handleLogout()}>
              <LogOut className="w-3.5 h-3.5" />
              {loggingOut ? t('settings.signingOut') : t('settings.signOut')}
            </Button>
          </div>

          <div className="flex justify-end">
            <Button size="sm" variant="ghost" onClick={resetDefaults}>
              <RotateCcw className="w-3.5 h-3.5" />
              {t('settings.reset')}
            </Button>
          </div>
        </section>
      </div>
    </Modal>
  );
}
