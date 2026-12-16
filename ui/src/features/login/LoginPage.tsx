import { useEffect, useRef, useState, type FormEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  AlertCircle,
  ArrowLeft,
  Check,
  ChevronDown,
  Eye,
  EyeOff,
  Globe,
  Lock,
  Monitor,
  Moon,
  ShieldCheck,
  Sun,
  User,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { ListResponse, PublicOIDCProvider } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { Button, Field, Input, cn } from '../../components/ui';
import { SUPPORTED_LOCALES } from '../../i18n';
import { useSettings, type ThemeMode } from '../../settings/SettingsContext';

function GrafanaWaveBackdrop() {
  return (
    <div className="pointer-events-none fixed inset-0 overflow-hidden select-none" aria-hidden="true">
      <div
        className="absolute inset-0 opacity-[0.35] dark:opacity-[0.22]"
        style={{
          backgroundImage:
            'radial-gradient(circle at 1px 1px, rgba(142, 149, 165, 0.35) 1px, transparent 0)',
          backgroundSize: '28px 28px',
        }}
      />

      <div
        className="absolute -top-40 left-1/2 -translate-x-1/2 h-[480px] w-[860px] rounded-full blur-[130px] opacity-20 dark:opacity-25 transition-colors duration-500"
        style={{
          background:
            'radial-gradient(ellipse at center, var(--velda-rail-from) 0%, var(--velda-rail-to) 45%, transparent 75%)',
        }}
      />

      <div
        className="absolute -bottom-48 -right-32 h-[420px] w-[620px] rounded-full blur-[120px] opacity-15 dark:opacity-20 transition-colors duration-500"
        style={{
          background:
            'radial-gradient(ellipse at center, var(--velda-rail-to) 0%, transparent 72%)',
        }}
      />

      <svg
        className="absolute inset-x-0 bottom-0 w-full h-[55vh] opacity-30 dark:opacity-35"
        viewBox="0 0 1440 520"
        preserveAspectRatio="none"
        fill="none"
      >
        <defs>
          <linearGradient id="velda-wave-stroke" x1="0%" y1="0%" x2="100%" y2="0%">
            <stop offset="0%" stopColor="var(--velda-rail-from)" stopOpacity="0" />
            <stop offset="30%" stopColor="var(--velda-rail-from)" stopOpacity="0.9" />
            <stop offset="70%" stopColor="var(--velda-rail-to)" stopOpacity="0.9" />
            <stop offset="100%" stopColor="var(--velda-rail-to)" stopOpacity="0" />
          </linearGradient>
          <linearGradient id="velda-wave-fill" x1="0%" y1="0%" x2="0%" y2="100%">
            <stop offset="0%" stopColor="var(--velda-rail-from)" stopOpacity="0.16" />
            <stop offset="100%" stopColor="var(--velda-rail-to)" stopOpacity="0" />
          </linearGradient>
        </defs>

        <path
          d="M0 320 C 240 210, 420 410, 720 290 C 1020 170, 1220 350, 1440 240 L 1440 520 L 0 520 Z"
          fill="url(#velda-wave-fill)"
        />
        <path
          d="M0 320 C 240 210, 420 410, 720 290 C 1020 170, 1220 350, 1440 240"
          stroke="url(#velda-wave-stroke)"
          strokeWidth="1.6"
        />
        <path
          d="M0 365 C 280 265, 480 430, 780 330 C 1060 235, 1240 370, 1440 295"
          stroke="url(#velda-wave-stroke)"
          strokeWidth="1.1"
          strokeOpacity="0.65"
        />
        <path
          d="M0 410 C 310 330, 540 465, 840 380 C 1100 305, 1280 405, 1440 350"
          stroke="url(#velda-wave-stroke)"
          strokeWidth="0.9"
          strokeOpacity="0.4"
        />
      </svg>
    </div>
  );
}

export function LoginPage() {
  const { login, verifyMfa } = useAuth();
  const { t } = useTranslation();
  const { theme, setTheme, locale, setLocale } = useSettings();

  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [langMenuOpen, setLangMenuOpen] = useState(false);
  const langMenuRef = useRef<HTMLDivElement>(null);

  const [mfaToken, setMfaToken] = useState<string | null>(null);
  const [mfaCode, setMfaCode] = useState('');
  const [providers, setProviders] = useState<PublicOIDCProvider[]>([]);
  const [authError, setAuthError] = useState<string | null>(null);

  useEffect(() => {
    if (!langMenuOpen) return;
    const onDown = (e: MouseEvent) => {
      if (!langMenuRef.current?.contains(e.target as Node)) setLangMenuOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setLangMenuOpen(false);
    };
    document.addEventListener('mousedown', onDown);
    window.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDown);
      window.removeEventListener('keydown', onKey);
    };
  }, [langMenuOpen]);

  const currentLocale =
    SUPPORTED_LOCALES.find((l) => l.code === locale) ?? SUPPORTED_LOCALES[0];

  const themeChoices: { value: ThemeMode; label: string; icon: typeof Moon }[] = [
    { value: 'light', label: t('settings.themeLight'), icon: Sun },
    { value: 'dark', label: t('settings.themeDark'), icon: Moon },
    { value: 'system', label: t('settings.themeSystem'), icon: Monitor },
  ];

  useEffect(() => {
    const params = new URLSearchParams(window.location.search);
    let dirty = false;
    const err = params.get('auth_error');
    if (err) {
      setAuthError(err);
      params.delete('auth_error');
      dirty = true;
    }
    const hashParams = new URLSearchParams(window.location.hash.replace(/^#/, ''));
    const mfaParam = hashParams.get('mfa_token') ?? params.get('mfa_token');
    if (mfaParam) {
      setMfaToken(mfaParam);
      setMfaCode('');
      params.delete('mfa_token');
      dirty = true;
    }
    if (dirty || hashParams.has('mfa_token')) {
      const next = params.toString();
      window.history.replaceState({}, '', window.location.pathname + (next ? `?${next}` : ''));
    }
    void apiRequest<ListResponse<PublicOIDCProvider>>('/api/v1/auth/oidc/providers/public')
      .then((res) => setProviders(res.items ?? []))
      .catch(() => {});
  }, []);

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setAuthError(null);
    setSubmitting(true);
    try {
      const res = await login(username, password);
      if (res.mfa_required && res.mfa_token) {
        setMfaToken(res.mfa_token);
        setMfaCode('');
        return;
      }
      toast.success(t('pages.login.signedInToast'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : t('pages.login.signInFailed'));
    } finally {
      setSubmitting(false);
    }
  };

  const handleVerifyMfa = async (e: FormEvent) => {
    e.preventDefault();
    if (!mfaToken) return;
    setSubmitting(true);
    try {
      await verifyMfa(mfaToken, mfaCode.trim());
      toast.success(t('pages.login.signedInToast'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : t('pages.login.mfaInvalid'));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="relative min-h-full flex flex-col justify-between bg-[#F3F5F9] dark:bg-[#0B0D12] text-[#24292E] dark:text-[#CCCCDC] transition-colors">
      <GrafanaWaveBackdrop />

      <header className="relative z-20 flex items-center justify-end px-5 py-4">
        <div className="inline-flex items-center rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white/85 dark:bg-[#14161B]/85 backdrop-blur-md shadow-xs p-0.5">
          <div ref={langMenuRef} className="relative">
            <button
              type="button"
              onClick={() => setLangMenuOpen((o) => !o)}
              aria-haspopup="listbox"
              aria-expanded={langMenuOpen}
              className="inline-flex items-center gap-1.5 h-7 px-2.5 rounded text-xs font-medium text-[#24292E] dark:text-[#E6E9F0] hover:bg-slate-100 dark:hover:bg-[#22252B] transition-colors cursor-pointer"
            >
              <Globe className="w-3.5 h-3.5 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] shrink-0" />
              <span>{currentLocale.nativeLabel}</span>
              <ChevronDown
                className={cn(
                  'w-3 h-3 text-slate-400 dark:text-[#8E95A5] transition-transform duration-150',
                  langMenuOpen && 'rotate-180',
                )}
              />
            </button>

            {langMenuOpen && (
              <div
                role="listbox"
                className="absolute right-0 top-full mt-2 w-44 rounded-lg border border-[#DCE1E7] dark:border-[#30363D] bg-white dark:bg-[#181B1F] p-1 shadow-xl shadow-black/15 dark:shadow-black/60"
              >
                {SUPPORTED_LOCALES.map((item) => {
                  const active = item.code === locale;
                  return (
                    <button
                      key={item.code}
                      type="button"
                      role="option"
                      aria-selected={active}
                      onClick={() => {
                        setLocale(item.code);
                        setLangMenuOpen(false);
                      }}
                      className={cn(
                        'w-full flex items-center justify-between gap-2 rounded-md px-2.5 py-1.5 text-xs font-medium transition-colors cursor-pointer text-left',
                        active
                          ? 'bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                          : 'text-[#24292E] dark:text-[#CCCCDC] hover:bg-slate-100 dark:hover:bg-[#22252B]',
                      )}
                    >
                      <span className="flex items-center gap-2 min-w-0">
                        <span className="mono text-[10px] opacity-60 w-5">{item.shortCode}</span>
                        <span className="truncate">{item.nativeLabel}</span>
                      </span>
                      {active && <Check className="w-3.5 h-3.5 shrink-0" />}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          <span className="h-4 w-px mx-1 bg-[#DCE1E7] dark:bg-[#2C3235]" />

          <div className="inline-flex items-center gap-0.5" role="group" aria-label={t('settings.theme')}>
            {themeChoices.map((opt) => {
              const Icon = opt.icon;
              const active = theme === opt.value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  onClick={() => setTheme(opt.value)}
                  title={opt.label}
                  aria-label={opt.label}
                  aria-pressed={active}
                  className={cn(
                    'inline-flex items-center justify-center h-7 w-7 rounded transition-colors cursor-pointer',
                    active
                      ? 'bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                      : 'text-slate-500 dark:text-[#8E95A5] hover:bg-slate-100 dark:hover:bg-[#22252B] hover:text-[#24292E] dark:hover:text-[#F0F2F5]',
                  )}
                >
                  <Icon className="w-3.5 h-3.5" />
                </button>
              );
            })}
          </div>
        </div>
      </header>

      <main className="relative z-10 flex-1 flex items-center justify-center px-4 py-6">
        <div className="w-full max-w-[420px]">
          <div className="rounded-xl border border-[#DCE1E7] dark:border-[#2C3235] bg-white/92 dark:bg-[#14161B]/90 backdrop-blur-xl shadow-2xl shadow-slate-900/10 dark:shadow-black/60 overflow-hidden">
            <div
              className="h-[3px] w-full"
              style={{
                backgroundImage:
                  'linear-gradient(to right, var(--velda-rail-from), var(--velda-rail-to))',
              }}
            />

            <div className="px-7 pt-8 pb-7">
              <div className="flex flex-col items-center text-center mb-7">
                <div className="relative mb-4">
                  <div
                    className="absolute -inset-2 rounded-2xl blur-md opacity-45"
                    style={{
                      backgroundImage:
                        'linear-gradient(135deg, var(--velda-rail-from), var(--velda-rail-to))',
                    }}
                  />
                  <div
                    className="relative w-12 h-12 rounded-xl flex items-center justify-center text-white shadow-lg ring-1 ring-white/20"
                    style={{
                      backgroundImage:
                        'linear-gradient(135deg, var(--velda-rail-from), var(--velda-rail-to))',
                    }}
                  >
                    <svg className="w-6 h-6" viewBox="0 0 24 24" fill="none">
                      <path
                        d="M4.5 5.5L12 19L19.5 5.5"
                        stroke="currentColor"
                        strokeWidth="2.6"
                        strokeLinecap="round"
                        strokeLinejoin="round"
                      />
                      <path
                        d="M9 5.5L12 11L15 5.5"
                        stroke="currentColor"
                        strokeOpacity="0.6"
                        strokeWidth="2"
                        strokeLinecap="round"
                        strokeLinejoin="round"
                      />
                    </svg>
                  </div>
                </div>

                <h1 className="text-[20px] font-semibold tracking-tight text-[#1A1F25] dark:text-[#F4F6FA]">
                  {t('pages.login.title')}
                </h1>
                <p className="mt-1 text-xs text-slate-500 dark:text-[#8E95A5]">
                  {t('pages.login.subtitle')}
                </p>
              </div>

              {authError && (
                <div className="mb-5 flex items-start gap-2 rounded-md border border-[#F2495C]/40 bg-[#F2495C]/10 px-3 py-2.5 text-xs text-rose-700 dark:text-[#FF7383]">
                  <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
                  <span>{authError}</span>
                </div>
              )}

              {mfaToken ? (
                <form onSubmit={handleVerifyMfa} className="space-y-4">
                  <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] px-3.5 py-3 text-xs text-slate-600 dark:text-[#CCCCDC]">
                    <div className="flex items-center gap-1.5 font-semibold text-[#24292E] dark:text-[#F0F2F5] mb-1">
                      <ShieldCheck className="w-4 h-4 text-[#73BF69]" />
                      {t('pages.login.mfaTitle')}
                    </div>
                    {t('pages.login.mfaDesc')}
                  </div>
                  <Field label={t('pages.login.mfaCodeLabel')}>
                    <Input
                      autoFocus
                      value={mfaCode}
                      onChange={(e) => setMfaCode(e.target.value)}
                      placeholder="123456 or ABCD-EFGH"
                      className="mono tracking-wider py-2"
                      required
                    />
                  </Field>
                  <Button
                    type="submit"
                    variant="primary"
                    className="w-full py-2.5 text-[13px] shadow-sm"
                    disabled={submitting}
                  >
                    <ShieldCheck className="w-4 h-4" />
                    <span>{submitting ? t('pages.login.mfaVerifying') : t('pages.login.mfaVerify')}</span>
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    className="w-full"
                    onClick={() => {
                      setMfaToken(null);
                      setMfaCode('');
                    }}
                  >
                    <ArrowLeft className="w-3.5 h-3.5" /> {t('pages.login.mfaBack')}
                  </Button>
                </form>
              ) : (
                <>
                  <form onSubmit={handleSubmit} className="space-y-4">
                    <Field label={t('pages.login.username')}>
                      <div className="relative">
                        <User className="w-3.5 h-3.5 text-slate-400 dark:text-[#6E7687] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
                        <Input
                          autoFocus
                          value={username}
                          onChange={(e) => setUsername(e.target.value)}
                          placeholder={t('pages.login.usernamePlaceholder')}
                          className="pl-9 py-2"
                          required
                        />
                      </div>
                    </Field>

                    <Field label={t('pages.login.password')}>
                      <div className="relative">
                        <Lock className="w-3.5 h-3.5 text-slate-400 dark:text-[#6E7687] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
                        <Input
                          type={showPassword ? 'text' : 'password'}
                          value={password}
                          onChange={(e) => setPassword(e.target.value)}
                          placeholder={t('pages.login.passwordPlaceholder')}
                          className="pl-9 pr-9 py-2"
                          required
                        />
                        <button
                          type="button"
                          onClick={() => setShowPassword((v) => !v)}
                          aria-label={
                            showPassword ? t('pages.login.hidePassword') : t('pages.login.showPassword')
                          }
                          className="absolute right-2.5 top-1/2 -translate-y-1/2 p-1 rounded text-slate-400 hover:text-slate-600 dark:text-[#6E7687] dark:hover:text-[#CCCCDC] cursor-pointer"
                        >
                          {showPassword ? (
                            <EyeOff className="w-3.5 h-3.5" />
                          ) : (
                            <Eye className="w-3.5 h-3.5" />
                          )}
                        </button>
                      </div>
                    </Field>

                    <Button
                      type="submit"
                      variant="primary"
                      className="w-full py-2.5 mt-1 text-[13px] font-semibold shadow-sm"
                      disabled={submitting}
                    >
                      <Lock className="w-3.5 h-3.5" />
                      <span>{submitting ? t('pages.login.signingIn') : t('pages.login.submit')}</span>
                    </Button>
                  </form>

                  {providers.length > 0 && (
                    <div className="mt-6 space-y-3">
                      <div className="relative flex items-center justify-center">
                        <div className="w-full border-t border-[#DCE1E7] dark:border-[#2C3235]" />
                        <span className="bg-white dark:bg-[#14161B] px-3 text-[11px] uppercase tracking-wider text-slate-400 dark:text-[#6E7687] whitespace-nowrap">
                          {t('pages.login.orContinueWith')}
                        </span>
                        <div className="w-full border-t border-[#DCE1E7] dark:border-[#2C3235]" />
                      </div>
                      <div className="space-y-2">
                        {providers.map((p) => (
                          <a
                            key={p.id}
                            href={`/api/v1/auth/oidc/${encodeURIComponent(p.slug)}/login`}
                            className="w-full inline-flex items-center justify-center gap-2 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#181B22] hover:bg-slate-100 dark:hover:bg-[#1F232C] hover:border-[var(--velda-accent)] dark:hover:border-[var(--velda-accent-dark)] px-3 py-2 text-xs font-medium text-[#24292E] dark:text-[#E6E9F0] transition-colors"
                          >
                            <Globe className="w-3.5 h-3.5 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]" />
                            <span>{t('pages.login.signInWith', { provider: p.name })}</span>
                          </a>
                        ))}
                      </div>
                    </div>
                  )}
                </>
              )}
            </div>
          </div>
        </div>
      </main>

      <footer className="relative z-10 py-4 px-5 text-center text-[11px] text-slate-400 dark:text-[#6E7687]">
        {t('pages.login.footer')}
      </footer>
    </div>
  );
}
