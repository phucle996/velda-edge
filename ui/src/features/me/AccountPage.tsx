import { useCallback, useEffect, useRef, useState, type ChangeEvent, type FormEvent } from 'react';
import { useTranslation } from 'react-i18next';
import QRCode from 'qrcode';
import { toast } from 'sonner';
import {
  Camera,
  Check,
  Copy,
  Download,
  Globe,
  KeyRound,
  Link2,
  LogOut,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Smartphone,
  Trash2,
  Unlink,
  User as UserIcon,
} from 'lucide-react';
import { apiRequest, copyToClipboard, formatRelativeTime } from '../../api/client';
import type { ListResponse, PublicOIDCProvider, SessionInfo, UserIdentity } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  Field,
  Input,
  PageHeader,
  Panel,
  TabBar,
  Table,
  Textarea,
} from '../../components/ui';

type AccountTab = 'profile' | 'password' | '2fa' | 'oauth2';

async function compressAvatarFile(file: File): Promise<{ blob: Blob; mime: string }> {
  const url = URL.createObjectURL(file);
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error('Failed to decode image'));
      el.src = url;
    });
    const size = 128;
    const canvas = document.createElement('canvas');
    canvas.width = size;
    canvas.height = size;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('Canvas unavailable');

    const side = Math.min(img.width, img.height);
    const sx = (img.width - side) / 2;
    const sy = (img.height - side) / 2;
    ctx.drawImage(img, sx, sy, side, side, 0, 0, size, size);

    const toBlob = (type: string, quality: number) =>
      new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, type, quality));

    let blob = await toBlob('image/webp', 0.85);
    let mime = 'image/webp';
    if (!blob || blob.type !== 'image/webp' || blob.size > 60 * 1024) {
      blob = await toBlob('image/jpeg', 0.82);
      mime = 'image/jpeg';
    }
    if (!blob || blob.size > 64 * 1024) {
      throw new Error('Avatar image could not be compressed below 64 KiB');
    }
    return { blob, mime };
  } finally {
    URL.revokeObjectURL(url);
  }
}

function summarizeUserAgent(ua: string): string {
  if (!ua) return 'Unknown client';
  const browser = ua.includes('Edg/')
    ? 'Edge'
    : ua.includes('Chrome/')
      ? 'Chrome'
      : ua.includes('Firefox/')
        ? 'Firefox'
        : ua.includes('Safari/')
          ? 'Safari'
          : ua.includes('curl/')
            ? 'curl'
            : 'Browser';
  const os = ua.includes('Linux')
    ? 'Linux'
    : ua.includes('Mac OS')
      ? 'macOS'
      : ua.includes('Windows')
        ? 'Windows'
        : ua.includes('Android')
          ? 'Android'
          : ua.includes('iPhone')
            ? 'iOS'
            : '';
  return os ? `${browser} on ${os}` : browser;
}

export function AccountPage() {
  const { user, refresh } = useAuth();
  const { t } = useTranslation();

  const initialTab = (): AccountTab => {
    const raw = new URLSearchParams(window.location.search).get('tab');
    if (raw === 'password' || raw === '2fa' || raw === 'oauth2') return raw;
    return 'profile';
  };
  const [tab, setTab] = useState<AccountTab>(initialTab);

  // Profile state
  const [firstName, setFirstName] = useState(user?.first_name ?? '');
  const [lastName, setLastName] = useState(user?.last_name ?? '');
  const [email, setEmail] = useState(user?.email ?? '');
  const [phone, setPhone] = useState(user?.phone ?? '');
  const [department, setDepartment] = useState(user?.department ?? '');
  const [bio, setBio] = useState(user?.bio ?? '');
  const [profileSaving, setProfileSaving] = useState(false);
  const [avatarBusy, setAvatarBusy] = useState(false);
  const fileInputRef = useRef<HTMLInputElement>(null);

  // Password & Sessions state
  const [curPw, setCurPw] = useState('');
  const [newPw, setNewPw] = useState('');
  const [confirmPw, setConfirmPw] = useState('');
  const [pwSaving, setPwSaving] = useState(false);
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  const [sessionsLoading, setSessionsLoading] = useState(false);

  // 2FA state
  const [totpEnabled, setTotpEnabled] = useState(Boolean(user?.totp_enabled));
  const [recoveryRemaining, setRecoveryRemaining] = useState(0);
  const [setupSecret, setSetupSecret] = useState<string | null>(null);
  const [setupQrUrl, setSetupQrUrl] = useState<string | null>(null);
  const [setupCode, setSetupCode] = useState('');
  const [freshRecoveryCodes, setFreshRecoveryCodes] = useState<string[] | null>(null);
  const [copiedSecret, setCopiedSecret] = useState(false);
  const [copiedCodes, setCopiedCodes] = useState(false);
  const [mfaBusy, setMfaBusy] = useState(false);
  const [disablePw, setDisablePw] = useState('');
  const [disableCode, setDisableCode] = useState('');
  const [regenPw, setRegenPw] = useState('');
  const [regenCode, setRegenCode] = useState('');

  // OAuth2 / OIDC state
  const [oidcProviders, setOidcProviders] = useState<PublicOIDCProvider[]>([]);
  const [identities, setIdentities] = useState<UserIdentity[]>([]);
  const [unlinkTarget, setUnlinkTarget] = useState<UserIdentity | null>(null);

  useEffect(() => {
    setFirstName(user?.first_name ?? '');
    setLastName(user?.last_name ?? '');
    setEmail(user?.email ?? '');
    setPhone(user?.phone ?? '');
    setDepartment(user?.department ?? '');
    setBio(user?.bio ?? '');
    setTotpEnabled(Boolean(user?.totp_enabled));
  }, [user]);

  useEffect(() => {
    const params = new URLSearchParams(window.location.search);
    const linked = params.get('linked');
    const oidcErr = params.get('oidc_error');
    if (linked) {
      toast.success(`Connected ${linked} account`);
      setTab('oauth2');
    }
    if (oidcErr) {
      toast.error(oidcErr);
      setTab('oauth2');
    }
    if (linked || oidcErr) {
      params.delete('linked');
      params.delete('oidc_error');
      const next = params.toString();
      window.history.replaceState({}, '', window.location.pathname + (next ? `?${next}` : ''));
    }
  }, []);

  const loadSessions = useCallback(async () => {
    setSessionsLoading(true);
    try {
      const res = await apiRequest<ListResponse<SessionInfo>>('/api/v1/auth/me/sessions');
      setSessions(res.items ?? []);
    } catch {
      setSessions([]);
    } finally {
      setSessionsLoading(false);
    }
  }, []);

  const load2FA = useCallback(async () => {
    try {
      const res = await apiRequest<{ enabled: boolean; recovery_codes_remaining: number }>('/api/v1/auth/me/2fa');
      setTotpEnabled(res.enabled);
      setRecoveryRemaining(res.recovery_codes_remaining ?? 0);
    } catch {
      // Ignore if token-based auth
    }
  }, []);

  const loadIdentities = useCallback(async () => {
    try {
      const res = await apiRequest<{ providers: PublicOIDCProvider[]; identities: UserIdentity[] }>(
        '/api/v1/auth/me/identities',
      );
      setOidcProviders(res.providers ?? []);
      setIdentities(res.identities ?? []);
    } catch {
      setOidcProviders([]);
      setIdentities([]);
    }
  }, []);

  useEffect(() => {
    if (tab === 'password') void loadSessions();
    if (tab === '2fa') void load2FA();
    if (tab === 'oauth2') void loadIdentities();
  }, [tab, loadSessions, load2FA, loadIdentities]);

  const handleSaveProfile = async (e: FormEvent) => {
    e.preventDefault();
    setProfileSaving(true);
    try {
      await apiRequest('/api/v1/auth/me/profile', {
        method: 'PUT',
        body: {
          first_name: firstName.trim(),
          last_name: lastName.trim(),
          email: email.trim(),
          phone: phone.trim(),
          department: department.trim(),
          bio: bio.trim(),
        },
      });
      await refresh();
      toast.success('Profile updated');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update profile');
    } finally {
      setProfileSaving(false);
    }
  };

  const handleAvatarSelected = async (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = '';
    if (!file) return;
    setAvatarBusy(true);
    try {
      const { blob, mime } = await compressAvatarFile(file);
      const res = await fetch('/api/v1/auth/me/avatar', {
        method: 'PUT',
        credentials: 'include',
        headers: { 'Content-Type': mime },
        body: blob,
      });
      if (!res.ok) {
        const body = await res.json().catch(() => ({}));
        throw new Error(body.message || `Upload failed (HTTP ${res.status})`);
      }
      await refresh();
      toast.success('Avatar saved');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to upload avatar');
    } finally {
      setAvatarBusy(false);
    }
  };

  const handleRemoveAvatar = async () => {
    setAvatarBusy(true);
    try {
      await apiRequest('/api/v1/auth/me/avatar', { method: 'DELETE' });
      await refresh();
      toast.success('Avatar removed');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to remove avatar');
    } finally {
      setAvatarBusy(false);
    }
  };

  const handleChangePassword = async (e: FormEvent) => {
    e.preventDefault();
    if (newPw.length < 8) {
      toast.error('New password must be at least 8 characters');
      return;
    }
    if (newPw !== confirmPw) {
      toast.error('New password confirmation does not match');
      return;
    }
    setPwSaving(true);
    try {
      await apiRequest('/api/v1/auth/change-password', {
        method: 'POST',
        body: { current_password: curPw, new_password: newPw },
      });
      setCurPw('');
      setNewPw('');
      setConfirmPw('');
      toast.success('Password updated; all other sessions were signed out');
      await loadSessions();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update password');
    } finally {
      setPwSaving(false);
    }
  };

  const handleRevokeSession = async (sessionId: string) => {
    try {
      await apiRequest(`/api/v1/auth/me/sessions/${encodeURIComponent(sessionId)}`, { method: 'DELETE' });
      toast.success('Session revoked');
      await loadSessions();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to revoke session');
    }
  };

  const handleRevokeOtherSessions = async () => {
    try {
      const res = await apiRequest<{ revoked: number }>('/api/v1/auth/me/sessions/revoke-others', {
        method: 'POST',
      });
      toast.success(`Signed out ${res.revoked} other session(s)`);
      await loadSessions();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to sign out other sessions');
    }
  };

  const handleStart2FASetup = async () => {
    setMfaBusy(true);
    try {
      const res = await apiRequest<{ secret: string; otpauth_uri: string }>('/api/v1/auth/me/2fa/setup', {
        method: 'POST',
      });
      const dataUrl = await QRCode.toDataURL(res.otpauth_uri, {
        width: 200,
        margin: 1,
        color: { dark: '#111217', light: '#FFFFFF' },
      });
      setSetupSecret(res.secret);
      setSetupQrUrl(dataUrl);
      setSetupCode('');
      setFreshRecoveryCodes(null);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to start 2FA setup');
    } finally {
      setMfaBusy(false);
    }
  };

  const handleConfirm2FA = async (e: FormEvent) => {
    e.preventDefault();
    setMfaBusy(true);
    try {
      const res = await apiRequest<{ enabled: boolean; recovery_codes: string[] }>('/api/v1/auth/me/2fa/confirm', {
        method: 'POST',
        body: { code: setupCode.trim() },
      });
      setSetupSecret(null);
      setSetupQrUrl(null);
      setSetupCode('');
      setFreshRecoveryCodes(res.recovery_codes);
      setTotpEnabled(true);
      setRecoveryRemaining(res.recovery_codes.length);
      await refresh();
      toast.success('Two-factor authentication enabled');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Verification failed');
    } finally {
      setMfaBusy(false);
    }
  };

  const handleRegenerateCodes = async (e: FormEvent) => {
    e.preventDefault();
    setMfaBusy(true);
    try {
      const res = await apiRequest<{ recovery_codes: string[] }>('/api/v1/auth/me/2fa/recovery-codes', {
        method: 'POST',
        body: { current_password: regenPw, code: regenCode.trim() },
      });
      setRegenPw('');
      setRegenCode('');
      setFreshRecoveryCodes(res.recovery_codes);
      setRecoveryRemaining(res.recovery_codes.length);
      toast.success('Generated 8 new recovery codes (previous codes invalidated)');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to regenerate recovery codes');
    } finally {
      setMfaBusy(false);
    }
  };

  const handleDisable2FA = async (e: FormEvent) => {
    e.preventDefault();
    setMfaBusy(true);
    try {
      await apiRequest('/api/v1/auth/me/2fa/disable', {
        method: 'POST',
        body: { current_password: disablePw, code: disableCode.trim() },
      });
      setDisablePw('');
      setDisableCode('');
      setFreshRecoveryCodes(null);
      setTotpEnabled(false);
      setRecoveryRemaining(0);
      await refresh();
      toast.success('Two-factor authentication disabled');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to disable 2FA');
    } finally {
      setMfaBusy(false);
    }
  };

  const handleUnlinkIdentity = async () => {
    if (!unlinkTarget) return;
    try {
      await apiRequest(`/api/v1/auth/me/identities/${encodeURIComponent(unlinkTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Disconnected ${unlinkTarget.provider_name}`);
      setUnlinkTarget(null);
      await loadIdentities();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to disconnect account');
    }
  };

  const downloadRecoveryCodes = (codes: string[]) => {
    const content = `Velda Edge Control Plane — 2FA Recovery Codes (${user?.username})\nGenerated: ${new Date().toISOString()}\n\n${codes.join('\n')}\n`;
    const blob = new Blob([content], { type: 'text/plain;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `velda-2fa-recovery-${user?.username || 'account'}.txt`;
    a.click();
    URL.revokeObjectURL(url);
  };

  const fullName = [user?.first_name, user?.last_name].filter(Boolean).join(' ') || user?.username || '';
  const initialLetter = (user?.first_name?.[0] || user?.username?.[0] || 'U').toUpperCase();
  const otherSessionCount = sessions.filter((s) => !s.current).length;

  return (
    <div className="max-w-5xl space-y-4">
      <PageHeader
        title={t('pages.account.title')}
        subtitle={t('pages.account.subtitle')}
      />

      <TabBar<AccountTab>
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'profile', label: t('pages.account.tabProfile'), icon: UserIcon },
          { key: 'password', label: t('pages.account.tabPassword'), icon: KeyRound },
          { key: '2fa', label: t('pages.account.tab2fa'), icon: Smartphone },
          { key: 'oauth2', label: t('pages.account.tabOauth2'), icon: Globe },
        ]}
      />

      {tab === 'profile' && (
        <div className="grid grid-cols-1 lg:grid-cols-3 gap-4 items-start">
          <div className="lg:col-span-2 space-y-4 min-w-0">
            <Panel title="Personal Profile" subtitle="Stored in Control Plane database; displayed in the sidebar and audit views">
              <div className="flex flex-col sm:flex-row sm:items-center gap-4 pb-4 mb-4 border-b border-[#DCE1E7] dark:border-[#2C3235]">
                {user?.has_avatar ? (
                  <img
                    src={`/api/v1/auth/me/avatar?v=${encodeURIComponent(user.avatar_etag || '1')}`}
                    alt={fullName}
                    className="w-16 h-16 rounded-full object-cover ring-2 ring-[#DCE1E7] dark:ring-[#30363D] shrink-0"
                  />
                ) : (
                  <div className="w-16 h-16 rounded-full bg-gradient-to-br from-[#FF780A] to-[#3871DC] flex items-center justify-center text-xl font-bold text-white shadow-sm shrink-0">
                    {initialLetter}
                  </div>
                )}
                <div className="space-y-1.5 min-w-0 flex-1">
                  <div className="text-sm font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate">
                    {fullName}
                  </div>
                  <div className="text-[11.5px] text-slate-500 dark:text-[#8E95A5]">
                    PNG, JPEG, or WebP · automatically cropped &amp; compressed to 128×128 in DB (≤ 64 KiB)
                  </div>
                  <div className="flex flex-wrap items-center gap-2 pt-0.5">
                    <input
                      ref={fileInputRef}
                      type="file"
                      accept="image/png,image/jpeg,image/webp"
                      className="hidden"
                      onChange={(e) => void handleAvatarSelected(e)}
                    />
                    <Button
                      size="sm"
                      variant="secondary"
                      disabled={avatarBusy}
                      onClick={() => fileInputRef.current?.click()}
                    >
                      <Camera className="w-3.5 h-3.5" />
                      {avatarBusy ? 'Uploading…' : 'Upload Avatar'}
                    </Button>
                    {user?.has_avatar && (
                      <Button size="sm" variant="ghost" disabled={avatarBusy} onClick={() => void handleRemoveAvatar()}>
                        <Trash2 className="w-3.5 h-3.5" /> Remove
                      </Button>
                    )}
                  </div>
                </div>
              </div>

              <form onSubmit={handleSaveProfile} className="space-y-3.5">
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="First Name">
                    <Input
                      value={firstName}
                      onChange={(e) => setFirstName(e.target.value)}
                      placeholder="Phuc"
                    />
                  </Field>
                  <Field label="Last Name">
                    <Input
                      value={lastName}
                      onChange={(e) => setLastName(e.target.value)}
                      placeholder="Le"
                    />
                  </Field>
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="Email">
                    <Input
                      type="email"
                      value={email}
                      onChange={(e) => setEmail(e.target.value)}
                      placeholder="operator@example.com"
                    />
                  </Field>
                  <Field label="Phone">
                    <Input
                      value={phone}
                      onChange={(e) => setPhone(e.target.value)}
                      placeholder="+84 900 000 000"
                    />
                  </Field>
                </div>
                <Field label="Department / Title">
                  <Input
                    value={department}
                    onChange={(e) => setDepartment(e.target.value)}
                    placeholder="Platform Engineering · SRE"
                  />
                </Field>
                <Field label="Bio" hint={`${bio.length}/500`}>
                  <Textarea
                    rows={3}
                    value={bio}
                    maxLength={500}
                    onChange={(e) => setBio(e.target.value)}
                    placeholder="Short note about your role or on-call responsibilities…"
                  />
                </Field>
                <div className="flex justify-end pt-1">
                  <Button type="submit" variant="primary" disabled={profileSaving} className="w-full sm:w-auto justify-center">
                    {profileSaving ? 'Saving…' : 'Save Profile'}
                  </Button>
                </div>
              </form>
            </Panel>
          </div>

          <div className="min-w-0">
            <Panel title="Access Identity" subtitle="Your active Control Plane principal and effective RBAC permissions">
              <div className="space-y-3 text-[12.5px]">
                <div className="flex items-center justify-between gap-3 py-1.5 border-b border-slate-100 dark:border-[#23272e]">
                  <span className="text-slate-500 dark:text-[#8E95A5] shrink-0">Username</span>
                  <span className="mono font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">{user?.username}</span>
                </div>
                <div className="flex items-center justify-between gap-3 py-1.5 border-b border-slate-100 dark:border-[#23272e]">
                  <span className="text-slate-500 dark:text-[#8E95A5] shrink-0">Role</span>
                  <Badge tone={user?.role === 'admin' ? 'amber' : 'blue'}>{user?.role}</Badge>
                </div>
                <div className="flex items-center justify-between gap-3 py-1.5 border-b border-slate-100 dark:border-[#23272e]">
                  <span className="text-slate-500 dark:text-[#8E95A5] shrink-0">Auth Method</span>
                  <span className="mono truncate">{user?.auth_type}</span>
                </div>
                <div className="flex items-center justify-between gap-3 py-1.5 border-b border-slate-100 dark:border-[#23272e]">
                  <span className="text-slate-500 dark:text-[#8E95A5] shrink-0">2FA Protection</span>
                  <Badge tone={totpEnabled ? 'emerald' : 'neutral'}>
                    {totpEnabled ? 'Enabled' : 'Not enabled'}
                  </Badge>
                </div>
                <div>
                  <div className="text-[11.5px] text-slate-500 dark:text-[#8E95A5] mb-1.5">
                    Effective Permissions
                  </div>
                  <div className="flex flex-wrap gap-1 max-h-48 overflow-y-auto pr-0.5">
                    {(user?.permissions ?? []).map((p) => (
                      <Badge key={p} tone="blue">
                        {p}
                      </Badge>
                    ))}
                  </div>
                </div>
              </div>
            </Panel>
          </div>
        </div>
      )}

      {tab === 'password' && (
        <div className="space-y-4">
          <div className="max-w-2xl">
            <Panel
              title="Change Password"
              subtitle="Updating your password keeps this browser signed in and immediately revokes all other active sessions."
            >
              <form onSubmit={handleChangePassword} className="space-y-3.5">
                <Field label="Current Password" required>
                  <Input
                    type="password"
                    value={curPw}
                    onChange={(e) => setCurPw(e.target.value)}
                    autoComplete="current-password"
                    required
                  />
                </Field>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="New Password" hint="min 8 chars" required>
                    <Input
                      type="password"
                      value={newPw}
                      onChange={(e) => setNewPw(e.target.value)}
                      autoComplete="new-password"
                      required
                    />
                  </Field>
                  <Field label="Confirm New Password" required>
                    <Input
                      type="password"
                      value={confirmPw}
                      onChange={(e) => setConfirmPw(e.target.value)}
                      autoComplete="new-password"
                      required
                    />
                  </Field>
                </div>
                <div className="flex justify-end pt-1">
                  <Button type="submit" variant="primary" disabled={pwSaving} className="w-full sm:w-auto justify-center">
                    {pwSaving ? 'Updating…' : 'Update Password'}
                  </Button>
                </div>
              </form>
            </Panel>
          </div>

          <Panel
            title="Active Sessions"
            subtitle="All active browser sessions currently authenticated to your account"
            actions={
              <div className="flex flex-wrap items-center gap-2">
                <Button size="sm" onClick={() => void loadSessions()} disabled={sessionsLoading}>
                  <RefreshCw className="w-3.5 h-3.5" /> Refresh
                </Button>
                {otherSessionCount > 0 && (
                  <Button size="sm" variant="danger" onClick={() => void handleRevokeOtherSessions()}>
                    <LogOut className="w-3.5 h-3.5" /> Sign Out Others ({otherSessionCount})
                  </Button>
                )}
              </div>
            }
          >
            {sessions.length === 0 ? (
              <EmptyState title="No active cookie sessions" />
            ) : (
              <>
                <div className="hidden md:block">
                  <Table headers={['Client / Device', 'Remote IP', 'Created', 'Expires', 'Actions']}>
                    {sessions.map((s) => (
                      <tr key={s.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                        <td className="py-2.5 px-3">
                          <div className="flex items-center gap-2">
                            <span className="font-medium text-[#24292E] dark:text-[#F0F2F5]">
                              {summarizeUserAgent(s.user_agent)}
                            </span>
                            {s.current && <Badge tone="emerald">Current</Badge>}
                          </div>
                          <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] truncate max-w-sm mono">
                            {s.user_agent || s.id}
                          </div>
                        </td>
                        <td className="py-2.5 px-3 mono text-[12px] whitespace-nowrap">{s.remote_ip || '—'}</td>
                        <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">
                          {formatRelativeTime(s.created_at)}
                        </td>
                        <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">
                          {new Date(s.expires_at).toLocaleString()}
                        </td>
                        <td className="py-2.5 px-3 whitespace-nowrap">
                          {s.current ? (
                            <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">This session</span>
                          ) : (
                            <Button size="sm" variant="danger" onClick={() => void handleRevokeSession(s.id)}>
                              <Trash2 className="w-3 h-3" /> Revoke
                            </Button>
                          )}
                        </td>
                      </tr>
                    ))}
                  </Table>
                </div>

                <div className="md:hidden space-y-2.5">
                  {sessions.map((s) => (
                    <div
                      key={s.id}
                      className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] p-3 space-y-2"
                    >
                      <div className="flex items-start justify-between gap-2">
                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                              {summarizeUserAgent(s.user_agent)}
                            </span>
                            {s.current && <Badge tone="emerald">Current</Badge>}
                          </div>
                          <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] mono break-all mt-0.5">
                            {s.remote_ip || '—'} · {formatRelativeTime(s.created_at)}
                          </div>
                        </div>
                        {!s.current && (
                          <Button size="sm" variant="danger" onClick={() => void handleRevokeSession(s.id)}>
                            <Trash2 className="w-3 h-3" /> Revoke
                          </Button>
                        )}
                      </div>
                      <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] truncate mono">
                        Expires: {new Date(s.expires_at).toLocaleString()}
                      </div>
                    </div>
                  ))}
                </div>
              </>
            )}
          </Panel>
        </div>
      )}

      {tab === '2fa' && (
        <div className="max-w-3xl space-y-4">
          {freshRecoveryCodes && (
            <div className="rounded-md border border-[#FF9830]/40 bg-[#FF9830]/10 p-4 space-y-3">
              <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2.5">
                <div className="text-[13px] font-semibold text-amber-900 dark:text-[#FF9830]">
                  Save your one-time 2FA Recovery Codes now — they will not be shown again
                </div>
                <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={async () => {
                      const ok = await copyToClipboard(freshRecoveryCodes.join('\n'));
                      if (ok) {
                        setCopiedCodes(true);
                        toast.success('Recovery codes copied');
                        setTimeout(() => setCopiedCodes(false), 2000);
                      }
                    }}
                  >
                    {copiedCodes ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
                    {copiedCodes ? 'Copied' : 'Copy All'}
                  </Button>
                  <Button size="sm" variant="secondary" onClick={() => downloadRecoveryCodes(freshRecoveryCodes)}>
                    <Download className="w-3.5 h-3.5" /> Download .txt
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => setFreshRecoveryCodes(null)}>
                    Dismiss
                  </Button>
                </div>
              </div>
              <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
                {freshRecoveryCodes.map((code) => (
                  <code
                    key={code}
                    className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#0D0E12] px-2.5 py-1.5 text-center text-xs mono font-semibold text-[#24292E] dark:text-[#F0F2F5]"
                  >
                    {code}
                  </code>
                ))}
              </div>
            </div>
          )}

          {!totpEnabled ? (
            <Panel
              title="Two-Factor Authentication (TOTP)"
              subtitle="Protect your account with a 6-digit authenticator code (Google Authenticator, 1Password, Bitwarden, Authy)"
            >
              {!setupSecret ? (
                <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-4">
                  <div className="flex items-start gap-3 min-w-0">
                    <ShieldAlert className="w-5 h-5 text-[#FF9830] shrink-0 mt-0.5" />
                    <div className="text-xs text-slate-600 dark:text-[#CCCCDC] space-y-1">
                      <div className="font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                        2FA is currently disabled
                      </div>
                      <p className="leading-relaxed">
                        Enabling TOTP requires a 6-digit rotating code on password sign-in and generates 8 single-use
                        recovery codes in case you lose your device.
                      </p>
                    </div>
                  </div>
                  <Button
                    variant="primary"
                    disabled={mfaBusy}
                    onClick={() => void handleStart2FASetup()}
                    className="w-full sm:w-auto justify-center shrink-0"
                  >
                    <Smartphone className="w-3.5 h-3.5" /> Enable 2FA
                  </Button>
                </div>
              ) : (
                <div className="flex flex-col sm:flex-row gap-6 items-center sm:items-start">
                  <div className="w-full sm:w-[228px] shrink-0 flex flex-col items-center gap-2 rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#111217] p-4">
                    <span className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                      Step 1 · Scan QR Code
                    </span>
                    <div className="rounded-md bg-white p-2.5 border border-[#DCE1E7] shadow-xs">
                      {setupQrUrl && <img src={setupQrUrl} alt="TOTP QR Code" className="w-40 h-40 sm:w-44 sm:h-44 block" />}
                    </div>
                    <span className="text-[11px] text-slate-500 dark:text-[#8E95A5] text-center">
                      Google Authenticator, 1Password, Bitwarden
                    </span>
                  </div>

                  <form onSubmit={handleConfirm2FA} className="w-full flex-1 min-w-0 space-y-4">
                    <div className="space-y-1.5">
                      <div className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                        Step 2 · Or Enter Key Manually
                      </div>
                      <div className="flex flex-col xs:flex-row sm:flex-row items-stretch sm:items-center gap-2">
                        <code className="flex-1 min-w-0 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#0D0E12] px-3 py-2 text-xs mono font-medium tracking-[0.12em] text-[#24292E] dark:text-[#F0F2F5] break-all select-all">
                          {setupSecret}
                        </code>
                        <Button
                          type="button"
                          size="sm"
                          variant="secondary"
                          className="shrink-0 justify-center"
                          onClick={async () => {
                            const ok = await copyToClipboard(setupSecret);
                            if (ok) {
                              setCopiedSecret(true);
                              toast.success('Setup key copied');
                              setTimeout(() => setCopiedSecret(false), 2000);
                            }
                          }}
                        >
                          {copiedSecret ? <Check className="w-3.5 h-3.5 text-emerald-500" /> : <Copy className="w-3.5 h-3.5" />}
                          {copiedSecret ? 'Copied' : 'Copy'}
                        </Button>
                      </div>
                    </div>

                    <div className="pt-1 border-t border-slate-100 dark:border-[#23272e] space-y-3">
                      <div className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                        Step 3 · Confirm Verification Code
                      </div>
                      <Field label="Enter 6-digit verification code" hint="rotates every 30s" required>
                        <Input
                          value={setupCode}
                          onChange={(e) => setSetupCode(e.target.value.replace(/\s+/g, ''))}
                          placeholder="000000"
                          inputMode="numeric"
                          autoComplete="one-time-code"
                          maxLength={6}
                          className="mono text-center text-sm tracking-[0.35em] max-w-[200px]"
                          required
                        />
                      </Field>
                      <div className="flex flex-wrap items-center gap-2 pt-1">
                        <Button type="submit" variant="primary" disabled={mfaBusy} className="w-full sm:w-auto justify-center">
                          <ShieldCheck className="w-3.5 h-3.5" />
                          {mfaBusy ? 'Verifying…' : 'Verify & Activate 2FA'}
                        </Button>
                        <Button
                          type="button"
                          variant="ghost"
                          className="w-full sm:w-auto justify-center"
                          onClick={() => {
                            setSetupSecret(null);
                            setSetupQrUrl(null);
                          }}
                        >
                          Cancel
                        </Button>
                      </div>
                    </div>
                  </form>
                </div>
              )}
            </Panel>
          ) : (
            <div className="space-y-4">
              <Panel title="Two-Factor Authentication Status">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="flex items-center gap-3 min-w-0">
                    <ShieldCheck className="w-5 h-5 text-[#73BF69] shrink-0" />
                    <div className="text-xs min-w-0">
                      <div className="font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                        2FA is active on your account
                      </div>
                      <div className="text-slate-500 dark:text-[#8E95A5]">
                        Recovery codes remaining:{' '}
                        <span className="mono font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                          {recoveryRemaining}
                        </span>
                      </div>
                    </div>
                  </div>
                  <Badge tone="emerald">Protected</Badge>
                </div>
              </Panel>

              <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                <Panel
                  title="Regenerate Recovery Codes"
                  subtitle="Invalidates all previous recovery codes and issues 8 new one-time codes."
                >
                  <form onSubmit={handleRegenerateCodes} className="space-y-3">
                    <Field label="Current Password" required>
                      <Input
                        type="password"
                        value={regenPw}
                        onChange={(e) => setRegenPw(e.target.value)}
                        required
                      />
                    </Field>
                    <Field label="Current 6-digit Code or Recovery Code" required>
                      <Input
                        value={regenCode}
                        onChange={(e) => setRegenCode(e.target.value)}
                        placeholder="123456"
                        className="mono"
                        required
                      />
                    </Field>
                    <div className="flex justify-end pt-1">
                      <Button type="submit" variant="secondary" disabled={mfaBusy} className="w-full sm:w-auto justify-center">
                        <RefreshCw className="w-3.5 h-3.5" /> Regenerate Codes
                      </Button>
                    </div>
                  </form>
                </Panel>

                <Panel
                  title="Disable Two-Factor Authentication"
                  subtitle="Requires your current password and a valid TOTP or recovery code."
                >
                  <form onSubmit={handleDisable2FA} className="space-y-3">
                    <Field label="Current Password" required>
                      <Input
                        type="password"
                        value={disablePw}
                        onChange={(e) => setDisablePw(e.target.value)}
                        required
                      />
                    </Field>
                    <Field label="Current 6-digit Code or Recovery Code" required>
                      <Input
                        value={disableCode}
                        onChange={(e) => setDisableCode(e.target.value)}
                        placeholder="123456"
                        className="mono"
                        required
                      />
                    </Field>
                    <div className="flex justify-end pt-1">
                      <Button type="submit" variant="danger" disabled={mfaBusy} className="w-full sm:w-auto justify-center">
                        Disable 2FA
                      </Button>
                    </div>
                  </form>
                </Panel>
              </div>
            </div>
          )}
        </div>
      )}

      {tab === 'oauth2' && (
        <div className="max-w-3xl">
          <Panel
            title="Linked OAuth2 / OIDC Accounts"
            subtitle="Connect an external identity provider to sign in directly to this provisioned account without creating new users."
          >
            {oidcProviders.length === 0 ? (
              <EmptyState
                icon={<Globe className="w-5 h-5" />}
                title="No OAuth2 / OIDC providers configured"
                description="Ask an administrator to configure an OIDC provider (Keycloak, Google, GitHub, Authentik) under Users & Access -> OIDC Providers."
              />
            ) : (
              <div className="space-y-3">
                {oidcProviders.map((prov) => {
                  const linked = identities.find((i) => i.provider_id === prov.id);
                  return (
                    <div
                      key={prov.id}
                      className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] px-4 py-3"
                    >
                      <div className="space-y-1 min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <Globe className="w-4 h-4 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] shrink-0" />
                          <span className="text-[13px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                            {prov.name}
                          </span>
                          <Badge tone="neutral">{prov.provider_type}</Badge>
                          {linked ? (
                            <Badge tone="emerald">Connected</Badge>
                          ) : (
                            <Badge tone="neutral">Not connected</Badge>
                          )}
                        </div>
                        {linked ? (
                          <div className="text-[11.5px] text-slate-500 dark:text-[#8E95A5] mono break-words">
                            {linked.external_email || linked.external_name || linked.subject} · sub={linked.subject} ·
                            linked {formatRelativeTime(linked.linked_at)}
                            {linked.last_login_at ? ` · last sign-in ${formatRelativeTime(linked.last_login_at)}` : ''}
                          </div>
                        ) : (
                          <div className="text-[11.5px] text-slate-500 dark:text-[#8E95A5]">
                            Link your {prov.name} identity to sign in directly to "{user?.username}".
                          </div>
                        )}
                      </div>
                      <div className="flex items-center gap-2 shrink-0">
                        {linked ? (
                          <Button
                            size="sm"
                            variant="danger"
                            className="w-full sm:w-auto justify-center"
                            onClick={() => setUnlinkTarget(linked)}
                          >
                            <Unlink className="w-3.5 h-3.5" /> Disconnect
                          </Button>
                        ) : (
                          <a
                            href={`/api/v1/auth/oidc/${encodeURIComponent(prov.slug)}/link`}
                            className="w-full sm:w-auto inline-flex items-center justify-center gap-1.5 rounded bg-[var(--velda-accent)] hover:bg-[var(--velda-accent-hover)] dark:bg-[var(--velda-accent-dark)] dark:hover:bg-[var(--velda-accent-dark-hover)] px-3 py-1.5 text-xs font-medium text-white transition-colors"
                          >
                            <Link2 className="w-3.5 h-3.5" /> Connect {prov.name}
                          </a>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </Panel>
        </div>
      )}

      <ConfirmDialog
        open={Boolean(unlinkTarget)}
        title="Disconnect External Account?"
        message={`Disconnect ${unlinkTarget?.provider_name} (${unlinkTarget?.external_email || unlinkTarget?.subject}) from your Velda account? You will no longer be able to sign in with it until reconnected.`}
        confirmLabel="Disconnect"
        danger
        onCancel={() => setUnlinkTarget(null)}
        onConfirm={() => void handleUnlinkIdentity()}
      />
    </div>
  );
}
