import { useEffect, useState, type FormEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { AlertCircle, ArrowLeft, Globe, Lock, ShieldCheck } from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { ListResponse, PublicOIDCProvider } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { Button, Field, Input } from '../../components/ui';

export function LoginPage() {
  const { login, verifyMfa } = useAuth();
  const { t } = useTranslation();
  const [username, setUsername] = useState('admin');
  const [password, setPassword] = useState('');
  const [submitting, setSubmitting] = useState(false);

  const [mfaToken, setMfaToken] = useState<string | null>(null);
  const [mfaCode, setMfaCode] = useState('');
  const [providers, setProviders] = useState<PublicOIDCProvider[]>([]);
  const [authError, setAuthError] = useState<string | null>(null);

  useEffect(() => {
    const params = new URLSearchParams(window.location.search);
    const err = params.get('auth_error');
    if (err) {
      setAuthError(err);
      params.delete('auth_error');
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
      toast.success('Signed in to Velda Edge Control Plane');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Sign-in failed');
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
      toast.success('Signed in to Velda Edge Control Plane');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Invalid 2FA code');
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="min-h-full flex items-center justify-center bg-[#111217] px-4">
      <div className="w-full max-w-sm rounded-md border border-gf-border bg-gf-panel p-6 shadow-2xl">
        <div className="flex items-center gap-3 mb-5">
          <div className="w-9 h-9 rounded bg-gradient-to-br from-ember-500 to-velda-500 flex items-center justify-center text-white font-bold text-base">
            V
          </div>
          <div>
            <h1 className="text-base font-semibold text-[#f0f2f5]">{t('pages.login.title')}</h1>
            <p className="text-[11.5px] text-[#8e95a5]">{t('pages.login.subtitle')}</p>
          </div>
        </div>

        {authError && (
          <div className="mb-4 flex items-start gap-2 rounded-md border border-[#F2495C]/40 bg-[#F2495C]/10 px-3 py-2 text-xs text-[#FF7383]">
            <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
            <span>{authError}</span>
          </div>
        )}

        {mfaToken ? (
          <form onSubmit={handleVerifyMfa} className="space-y-4">
            <div className="rounded border border-[#2C3235] bg-[#141619] px-3 py-2.5 text-xs text-[#CCCCDC]">
              <div className="flex items-center gap-1.5 font-medium text-[#F0F2F5] mb-0.5">
                <ShieldCheck className="w-4 h-4 text-[#73BF69]" />
                Two-Factor Verification Required
              </div>
              Enter the 6-digit code from your authenticator app or a one-time recovery code.
            </div>
            <Field label="Verification or Recovery Code">
              <Input
                autoFocus
                value={mfaCode}
                onChange={(e) => setMfaCode(e.target.value)}
                placeholder="123456 or ABCD-EFGH"
                className="mono tracking-wider"
                required
              />
            </Field>
            <Button type="submit" variant="primary" className="w-full py-2" disabled={submitting}>
              <ShieldCheck className="w-3.5 h-3.5" />
              <span>{submitting ? 'Verifying…' : 'Verify & Sign In'}</span>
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
              <ArrowLeft className="w-3.5 h-3.5" /> Back to Sign In
            </Button>
          </form>
        ) : (
          <>
            <form onSubmit={handleSubmit} className="space-y-4">
              <Field label={t('pages.login.username')}>
                <Input
                  autoFocus
                  value={username}
                  onChange={(e) => setUsername(e.target.value)}
                  placeholder="admin"
                  required
                />
              </Field>
              <Field label={t('pages.login.password')}>
                <Input
                  type="password"
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  placeholder="••••••••"
                  required
                />
              </Field>

              <Button type="submit" variant="primary" className="w-full py-2" disabled={submitting}>
                <Lock className="w-3.5 h-3.5" />
                <span>{submitting ? t('pages.login.signingIn') : t('pages.login.submit')}</span>
              </Button>
            </form>

            {providers.length > 0 && (
              <div className="mt-5 space-y-2.5">
                <div className="relative flex items-center justify-center">
                  <div className="w-full border-t border-[#2C3235]" />
                  <span className="bg-gf-panel px-2.5 text-[11px] uppercase tracking-wider text-[#6E7687] whitespace-nowrap">
                    or continue with
                  </span>
                  <div className="w-full border-t border-[#2C3235]" />
                </div>
                <div className="space-y-2">
                  {providers.map((p) => (
                    <a
                      key={p.id}
                      href={`/api/v1/auth/oidc/${encodeURIComponent(p.slug)}/login`}
                      className="w-full inline-flex items-center justify-center gap-2 rounded border border-[#2C3235] bg-[#141619] hover:bg-[#1E2228] hover:border-[#3E4552] px-3 py-2 text-xs font-medium text-[#E6E9F0] transition-colors"
                    >
                      <Globe className="w-3.5 h-3.5 text-[var(--velda-accent-dark)]" />
                      <span>Sign in with {p.name}</span>
                    </a>
                  ))}
                </div>
              </div>
            )}
          </>
        )}
      </div>
    </div>
  );
}
