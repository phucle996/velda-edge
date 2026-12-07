import { useState } from 'react';
import { useNavigate } from 'react-router-dom';
import {
  Check,
  Globe,
  LogOut,
  Monitor,
  Moon,
  Palette,
  RefreshCw,
  RotateCcw,
  SlidersHorizontal,
  Sun,
  UserCog,
} from 'lucide-react';
import { useAuth } from '../auth/AuthContext';
import { Button, Modal, cn } from '../components/ui';
import {
  ACCENT_LIST,
  useSettings,
  type Density,
  type Locale,
  type RefreshInterval,
  type ThemeMode,
} from './SettingsContext';

export function SettingsModal() {
  const { user, logout } = useAuth();
  const navigate = useNavigate();
  const {
    theme,
    accent,
    locale,
    density,
    refreshInterval,
    settingsOpen,
    setSettingsOpen,
    setTheme,
    setAccent,
    setLocale,
    setDensity,
    setRefreshInterval,
    resetDefaults,
    t,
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
    { value: 'dark', label: t('settings.theme.dark'), icon: Moon },
    { value: 'light', label: t('settings.theme.light'), icon: Sun },
    { value: 'system', label: t('settings.theme.system'), icon: Monitor },
  ];

  const localeOptions: { value: Locale; label: string; code: string }[] = [
    { value: 'en', label: 'English', code: 'EN' },
    { value: 'vi', label: 'Tiếng Việt', code: 'VI' },
  ];

  const densityOptions: { value: Density; label: string }[] = [
    { value: 'comfortable', label: t('settings.density.comfortable') },
    { value: 'compact', label: t('settings.density.compact') },
  ];

  const refreshOptions: { value: RefreshInterval; label: string }[] = [
    { value: 0, label: t('settings.refresh.off') },
    { value: 15, label: '15s' },
    { value: 30, label: '30s' },
    { value: 60, label: '60s' },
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
                const label = locale === 'vi' ? preset.labelVi : preset.labelEn;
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
            <SlidersHorizontal className="w-3.5 h-3.5" />
            <span>{t('settings.languageRegion')}</span>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-start gap-2">
              <Globe className="w-4 h-4 mt-0.5 text-slate-400 dark:text-[#8E95A5] shrink-0" />
              <div>
                <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  {t('settings.language')}
                </div>
                <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  {t('settings.languageDesc')}
                </div>
              </div>
            </div>
            <div className="inline-flex rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
              {localeOptions.map((opt) => {
                const active = locale === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    onClick={() => setLocale(opt.value)}
                    className={cn(
                      'inline-flex items-center gap-1.5 px-3 py-1 rounded text-xs font-medium transition-colors cursor-pointer',
                      active
                        ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white shadow-xs'
                        : 'text-slate-600 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]',
                    )}
                  >
                    <span className="mono text-[10px] opacity-80">{opt.code}</span>
                    <span>{opt.label}</span>
                  </button>
                );
              })}
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-start gap-2">
              <RefreshCw className="w-4 h-4 mt-0.5 text-slate-400 dark:text-[#8E95A5] shrink-0" />
              <div>
                <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  {t('settings.refresh')}
                </div>
                <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  {t('settings.refreshDesc')}
                </div>
              </div>
            </div>
            <div className="inline-flex rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
              {refreshOptions.map((opt) => {
                const active = refreshInterval === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    onClick={() => setRefreshInterval(opt.value)}
                    className={cn(
                      'px-2.5 py-1 rounded text-xs font-medium mono transition-colors cursor-pointer',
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

            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                onClick={() => {
                  setSettingsOpen(false);
                  navigate('/account');
                }}
              >
                <UserCog className="w-3.5 h-3.5" />
                {t('settings.manageAccount')}
              </Button>
              <Button size="sm" variant="danger" disabled={loggingOut} onClick={() => void handleLogout()}>
                <LogOut className="w-3.5 h-3.5" />
                {loggingOut ? t('settings.signingOut') : t('settings.signOut')}
              </Button>
            </div>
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
