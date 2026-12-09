import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  Plus,
  Trash2,
  Shield,
  ShieldOff,
  UserCheck,
  UserPlus,
  UserX,
  Users,
  KeyRound,
  Globe,
  Copy,
  Check,
  Pencil,
  RotateCcw,
} from 'lucide-react';
import { apiRequest, copyToClipboard, formatRelativeTime } from '../../api/client';
import type { APIToken, ListResponse, OIDCProvider, Role, User } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  Drawer,
  EmptyState,
  Field,
  Input,
  PageHeader,
  Panel,
  Select,
  Switch,
  TabBar,
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';

type TabKey = 'users' | 'roles' | 'tokens' | 'oidc';

interface PermissionGroupDef {
  label: string;
  prefixes: string[];
}

const PERMISSION_GROUPS: PermissionGroupDef[] = [
  {
    label: 'GATEWAY CONFIGURATION',
    prefixes: ['listeners:', 'upstreams:', 'routes:', 'plugins:', 'etp:', 'tls:', 'config:'],
  },
  {
    label: 'CHANGE REQUESTS',
    prefixes: ['changes:'],
  },
  {
    label: 'RELEASES & DATA PLANE SYNC',
    prefixes: ['releases:'],
  },
  {
    label: 'OBSERVABILITY',
    prefixes: ['observability:'],
  },
  {
    label: 'AUDIT LOGS',
    prefixes: ['audit:'],
  },
  {
    label: 'USERS, ROLES, TOKENS & OIDC (IAM)',
    prefixes: ['users:', 'roles:', 'tokens:', 'oidc:'],
  },
];

export function AccessPage() {
  const { t } = useTranslation();
  const { user: currentUser, can } = useAuth();
  const UNRANKED_LEVEL = 1_000_000;
  const actorLevel = currentUser?.role_level ?? UNRANKED_LEVEL;
  const minChildLevel = actorLevel < 1000 ? actorLevel + 1 : 1000;
  const canManageRank = (targetLevel: number | null | undefined) => (targetLevel ?? UNRANKED_LEVEL) > actorLevel;
  const levelTone = (lvl: number | null | undefined): 'purple' | 'amber' | 'blue' | 'neutral' =>
    lvl === 0 ? 'purple' : lvl === 1 ? 'amber' : lvl != null ? 'blue' : 'neutral';

  const canUsersRead = can('users:read');
  const canUsersCreate = can('users:create');
  const canUsersUpdate = can('users:update');
  const canUsersDelete = can('users:delete');
  const canRolesRead = can('roles:read');
  const canRolesCreate = can('roles:create');
  const canRolesUpdate = can('roles:update');
  const canRolesDelete = can('roles:delete');
  const canRolesAssign = can('roles:assign');
  const canTokensCreate = can('tokens:create');
  const canTokensDelete = can('tokens:delete');
  const canTokensView = canTokensCreate || canTokensDelete;
  const canOidcRead = can('oidc:read');
  const canOidcWrite = can('oidc:write');

  const [tab, setTab] = useState<TabKey>(
    canUsersRead ? 'users' : canRolesRead ? 'roles' : canTokensView ? 'tokens' : 'oidc',
  );
  const [users, setUsers] = useState<User[]>([]);
  const [roles, setRoles] = useState<Role[]>([]);
  const [tokens, setTokens] = useState<APIToken[]>([]);
  const [oidcProviders, setOidcProviders] = useState<OIDCProvider[]>([]);
  const [permissions, setPermissions] = useState<string[]>([]);
  const [userSort, setUserSort] = useState<SortState | null>(null);
  const [roleSort, setRoleSort] = useState<SortState | null>(null);
  const [tokenSort, setTokenSort] = useState<SortState | null>(null);
  const [oidcSort, setOidcSort] = useState<SortState | null>(null);

  /* User Drawers */
  const [userCreateOpen, setUserCreateOpen] = useState(false);
  const [uName, setUName] = useState('');
  const [uPass, setUPass] = useState('');
  const [uRole, setURole] = useState('');
  const [uMustChange, setUMustChange] = useState(true);

  const [editUser, setEditUser] = useState<User | null>(null);
  const [editRole, setEditRole] = useState('');
  const [editEnabled, setEditEnabled] = useState(true);
  const [disableTarget, setDisableTarget] = useState<User | null>(null);

  const [resetUser, setResetUser] = useState<User | null>(null);
  const [resetPw, setResetPw] = useState('');
  const [resetForce, setResetForce] = useState(true);

  const [deleteUserTarget, setDeleteUserTarget] = useState<User | null>(null);
  const [reset2FATarget, setReset2FATarget] = useState<User | null>(null);

  const [roleDrawerOpen, setRoleDrawerOpen] = useState(false);
  const [editingRole, setEditingRole] = useState<Role | null>(null);
  const [rName, setRName] = useState('');
  const [rDesc, setRDesc] = useState('');
  const [rLevel, setRLevel] = useState('1');
  const [rPerms, setRPerms] = useState<string[]>(['listeners:read', 'upstreams:read', 'routes:read', 'releases:sync']);
  const [deleteRoleTarget, setDeleteRoleTarget] = useState<Role | null>(null);

  const [tokenDrawerOpen, setTokenDrawerOpen] = useState(false);
  const [tName, setTName] = useState('');
  const [tLevel, setTLevel] = useState('1');
  const [tPerms, setTPerms] = useState<string[]>(['releases:sync']);
  const [tDays, setTDays] = useState('90');
  const [issuedSecret, setIssuedSecret] = useState<{
    name: string;
    apiKey: string;
    apiSecret: string;
  } | null>(null);
  const [copiedField, setCopiedField] = useState<'key' | 'secret' | 'curl' | null>(null);
  const [revokeTarget, setRevokeTarget] = useState<APIToken | null>(null);

  /* OIDC Provider Drawer */
  const [oidcDrawerOpen, setOidcDrawerOpen] = useState(false);
  const [editingOidc, setEditingOidc] = useState<OIDCProvider | null>(null);
  const [oSlug, setOSlug] = useState('');
  const [oName, setOName] = useState('');
  const [oType, setOType] = useState<'oidc' | 'google' | 'github' | 'custom'>('oidc');
  const [oIssuer, setOIssuer] = useState('');
  const [oAuthUrl, setOAuthUrl] = useState('');
  const [oTokenUrl, setOTokenUrl] = useState('');
  const [oUserinfoUrl, setOUserinfoUrl] = useState('');
  const [oClientId, setOClientId] = useState('');
  const [oClientSecret, setOClientSecret] = useState('');
  const [oScopes, setOScopes] = useState('openid profile email');
  const [oEnabled, setOEnabled] = useState(true);
  const [deleteOidcTarget, setDeleteOidcTarget] = useState<OIDCProvider | null>(null);

  const load = async () => {
    try {
      const wantRoles = canRolesRead || canRolesAssign;
      const wantPerms = canRolesRead || canRolesCreate || canRolesUpdate || canTokensCreate;
      const [uRes, rRes, pRes, tRes, oRes] = await Promise.all([
        canUsersRead ? apiRequest<ListResponse<User>>('/api/v1/users') : Promise.resolve({ items: [], total: 0 }),
        wantRoles
          ? apiRequest<ListResponse<Role>>('/api/v1/roles').catch(() => ({ items: [], total: 0 }))
          : Promise.resolve({ items: [], total: 0 }),
        wantPerms
          ? apiRequest<{ items: string[] }>('/api/v1/roles/permissions').catch(() => ({ items: [] }))
          : Promise.resolve({ items: [] }),
        canTokensView ? apiRequest<ListResponse<APIToken>>('/api/v1/auth/tokens') : Promise.resolve({ items: [], total: 0 }),
        canOidcRead ? apiRequest<ListResponse<OIDCProvider>>('/api/v1/oidc/providers') : Promise.resolve({ items: [], total: 0 }),
      ]);
      setUsers(uRes.items ?? []);
      setRoles(rRes.items ?? []);
      setPermissions(pRes.items ?? []);
      setTokens(tRes.items ?? []);
      setOidcProviders(oRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load access control data');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const assignableRoles = useMemo(
    () => roles.filter((r) => r.assignable),
    [roles],
  );

  const grantablePermissions = useMemo(
    () => permissions.filter((p) => can(p)),
    [permissions, can],
  );

  const groupedGrantablePermissions = useMemo(() => {
    const claimed = new Set<string>();
    const out: [string, string[]][] = [];
    for (const def of PERMISSION_GROUPS) {
      const matched = grantablePermissions.filter((p) => def.prefixes.some((pre) => p.startsWith(pre)));
      if (matched.length > 0) {
        matched.forEach((p) => claimed.add(p));
        out.push([def.label, matched]);
      }
    }
    const rest = grantablePermissions.filter((p) => !claimed.has(p));
    if (rest.length > 0) out.push(['Other', rest]);
    return out;
  }, [grantablePermissions]);

  const groupedPermissions = useMemo(() => {
    const claimed = new Set<string>();
    const out: [string, string[]][] = [];
    for (const def of PERMISSION_GROUPS) {
      const matched = permissions.filter((p) => def.prefixes.some((pre) => p.startsWith(pre)));
      if (matched.length > 0) {
        matched.forEach((p) => claimed.add(p));
        out.push([def.label, matched]);
      }
    }
    const rest = permissions.filter((p) => !claimed.has(p));
    if (rest.length > 0) {
      out.push(['OTHER', rest]);
    }
    return out;
  }, [permissions]);

  const createUser = async () => {
    const trimmed = uName.trim();
    if (trimmed.length < 2 || trimmed.length > 64) {
      toast.error('Username must be between 2 and 64 characters');
      return;
    }
    if (uPass.length < 8) {
      toast.error('Initial password must be at least 8 characters');
      return;
    }
    try {
      await apiRequest('/api/v1/users', {
        method: 'POST',
        body: {
          username: trimmed,
          password: uPass,
          role: canRolesAssign ? uRole : '',
          must_change_password: uMustChange,
        },
      });
      toast.success(`Created user ${trimmed}`);
      setUserCreateOpen(false);
      setUName('');
      setUPass('');
      setURole('');
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to create user');
    }
  };

  const saveEditUser = async () => {
    if (!editUser) return;
    const body: Record<string, unknown> = {};
    if (canRolesAssign && editRole !== editUser.role) body.role = editRole;
    if (canUsersUpdate && editEnabled !== editUser.enabled) body.enabled = editEnabled;
    if (Object.keys(body).length === 0) {
      setEditUser(null);
      return;
    }
    try {
      await apiRequest(`/api/v1/users/${encodeURIComponent(editUser.id)}`, {
        method: 'PUT',
        body,
      });
      toast.success(`Updated user ${editUser.username}`);
      setEditUser(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update user');
    }
  };

  const setUserEnabled = async (u: User, enabled: boolean) => {
    try {
      await apiRequest(`/api/v1/users/${encodeURIComponent(u.id)}`, {
        method: 'PUT',
        body: { enabled },
      });
      toast.success(enabled ? `Enabled account ${u.username}` : `Disabled account ${u.username}`);
      setDisableTarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update account status');
    }
  };

  const saveResetPassword = async () => {
    if (!resetUser) return;
    try {
      await apiRequest(`/api/v1/users/${encodeURIComponent(resetUser.id)}/reset-password`, {
        method: 'POST',
        body: { password: resetPw, must_change_password: resetForce },
      });
      toast.success(`Reset password for ${resetUser.username}`);
      setResetUser(null);
      setResetPw('');
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to reset password');
    }
  };

  const confirmDeleteUser = async () => {
    if (!deleteUserTarget) return;
    try {
      await apiRequest(`/api/v1/users/${encodeURIComponent(deleteUserTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${deleteUserTarget.username}`);
      setDeleteUserTarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete user');
    }
  };

  const openCreateRole = () => {
    setEditingRole(null);
    setRName('');
    setRDesc('');
    setRLevel(String(minChildLevel));
    setRPerms(['listeners:read', 'upstreams:read', 'routes:read', 'releases:sync'].filter((p) => can(p)));
    setRoleDrawerOpen(true);
  };

  const openEditRole = async (r: Role) => {
    try {
      const detail = await apiRequest<Role>(`/api/v1/roles/${encodeURIComponent(r.id)}`);
      setEditingRole(detail);
      setRName(detail.name);
      setRDesc(detail.description);
      setRLevel(String(detail.level));
      setRPerms([...(detail.permissions ?? [])]);
      setRoleDrawerOpen(true);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load role for editing');
    }
  };

  const saveRole = async () => {
    const levelNum = Number(rLevel);
    if (!Number.isInteger(levelNum) || levelNum <= actorLevel || levelNum > 1000) {
      toast.error(`Role level must be an integer between ${minChildLevel} and 1000`);
      return;
    }
    try {
      if (editingRole) {
        await apiRequest(`/api/v1/roles/${encodeURIComponent(editingRole.id)}`, {
          method: 'PUT',
          body: { name: rName.trim(), description: rDesc.trim(), level: levelNum, permissions: rPerms },
        });
        toast.success(`Updated role ${rName}`);
      } else {
        await apiRequest('/api/v1/roles', {
          method: 'POST',
          body: { name: rName.trim(), description: rDesc.trim(), level: levelNum, permissions: rPerms },
        });
        toast.success(`Created role ${rName}`);
      }
      setRoleDrawerOpen(false);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save role');
    }
  };

  const confirmDeleteRole = async () => {
    if (!deleteRoleTarget) return;
    try {
      await apiRequest(`/api/v1/roles/${encodeURIComponent(deleteRoleTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted role ${deleteRoleTarget.name}`);
      setDeleteRoleTarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete role');
    }
  };

  const issueToken = async () => {
    if (tPerms.length === 0) {
      toast.error('Select at least one permission');
      return;
    }
    const levelNum = Number(tLevel);
    if (!Number.isInteger(levelNum) || levelNum <= actorLevel || levelNum > 1000) {
      toast.error(`Token level must be an integer between ${minChildLevel} and 1000`);
      return;
    }
    try {
      const days = Number(tDays);
      const res = await apiRequest<{ token: APIToken; api_key: string; api_secret: string }>('/api/v1/auth/tokens', {
        method: 'POST',
        body: {
          name: tName.trim(),
          level: levelNum,
          permissions: tPerms,
          expires_in_days: Number.isFinite(days) && days > 0 ? days : 0,
        },
      });
      setIssuedSecret({
        name: res.token.name,
        apiKey: res.api_key,
        apiSecret: res.api_secret,
      });
      setTokenDrawerOpen(false);
      setTName('');
      toast.success(`Created API token "${res.token.name}"`);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to create API token');
    }
  };

  const confirmRevokeToken = async () => {
    if (!revokeTarget) return;
    try {
      await apiRequest(`/api/v1/auth/tokens/${encodeURIComponent(revokeTarget.id)}`, { method: 'DELETE' });
      toast.success(`Revoked token ${revokeTarget.name}`);
      setRevokeTarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to revoke token');
    }
  };

  const copyCredential = async (field: 'key' | 'secret' | 'curl', val: string, label: string) => {
    const ok = await copyToClipboard(val);
    if (ok) {
      setCopiedField(field);
      toast.success(`Copied ${label}`);
      setTimeout(() => setCopiedField(null), 1800);
    } else {
      toast.error('Copy failed — please select and copy manually');
    }
  };

  const toggleTokenPerm = (p: string) => {
    setTPerms((prev) => (prev.includes(p) ? prev.filter((x) => x !== p) : [...prev, p]));
  };

  const toggleTokenGroupPerms = (perms: string[]) => {
    setTPerms((prev) => {
      const allSelected = perms.every((p) => prev.includes(p));
      if (allSelected) return prev.filter((p) => !perms.includes(p));
      return Array.from(new Set([...prev, ...perms]));
    });
  };

  const confirmReset2FA = async () => {
    if (!reset2FATarget) return;
    try {
      await apiRequest(`/api/v1/users/${encodeURIComponent(reset2FATarget.id)}/reset-2fa`, { method: 'POST' });
      toast.success(`Reset 2FA for ${reset2FATarget.username}`);
      setReset2FATarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to reset 2FA');
    }
  };

  const openCreateOidc = () => {
    setEditingOidc(null);
    setOSlug('');
    setOName('');
    setOType('oidc');
    setOIssuer('');
    setOAuthUrl('');
    setOTokenUrl('');
    setOUserinfoUrl('');
    setOClientId('');
    setOClientSecret('');
    setOScopes('openid profile email');
    setOEnabled(true);
    setOidcDrawerOpen(true);
  };

  const openEditOidc = (p: OIDCProvider) => {
    setEditingOidc(p);
    setOSlug(p.slug);
    setOName(p.name);
    setOType(p.provider_type);
    setOIssuer(p.issuer_url);
    setOAuthUrl(p.auth_url);
    setOTokenUrl(p.token_url);
    setOUserinfoUrl(p.userinfo_url);
    setOClientId(p.client_id);
    setOClientSecret('');
    setOScopes(p.scopes);
    setOEnabled(p.enabled);
    setOidcDrawerOpen(true);
  };

  const applyOidcPreset = (next: 'oidc' | 'google' | 'github' | 'custom') => {
    setOType(next);
    if (next === 'google') {
      if (!oSlug) setOSlug('google');
      if (!oName) setOName('Google');
      setOIssuer('https://accounts.google.com');
      setOScopes('openid profile email');
    } else if (next === 'github') {
      if (!oSlug) setOSlug('github');
      if (!oName) setOName('GitHub');
      setOIssuer('');
      setOScopes('read:user user:email');
    } else if (next === 'oidc') {
      setOScopes('openid profile email');
    }
  };

  const saveOidcProvider = async () => {
    try {
      if (editingOidc) {
        const body: Record<string, unknown> = {
          name: oName.trim(),
          provider_type: oType,
          issuer_url: oIssuer.trim(),
          auth_url: oAuthUrl.trim(),
          token_url: oTokenUrl.trim(),
          userinfo_url: oUserinfoUrl.trim(),
          client_id: oClientId.trim(),
          scopes: oScopes.trim(),
          enabled: oEnabled,
        };
        if (oClientSecret.trim()) body.client_secret = oClientSecret.trim();
        await apiRequest(`/api/v1/oidc/providers/${encodeURIComponent(editingOidc.id)}`, {
          method: 'PUT',
          body,
        });
        toast.success(`Updated OIDC provider ${oName}`);
      } else {
        await apiRequest('/api/v1/oidc/providers', {
          method: 'POST',
          body: {
            slug: oSlug.trim().toLowerCase(),
            name: oName.trim(),
            provider_type: oType,
            issuer_url: oIssuer.trim(),
            auth_url: oAuthUrl.trim(),
            token_url: oTokenUrl.trim(),
            userinfo_url: oUserinfoUrl.trim(),
            client_id: oClientId.trim(),
            client_secret: oClientSecret.trim(),
            scopes: oScopes.trim(),
            enabled: oEnabled,
          },
        });
        toast.success(`Created OIDC provider ${oName}`);
      }
      setOidcDrawerOpen(false);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save OIDC provider');
    }
  };

  const confirmDeleteOidc = async () => {
    if (!deleteOidcTarget) return;
    try {
      await apiRequest(`/api/v1/oidc/providers/${encodeURIComponent(deleteOidcTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted OIDC provider ${deleteOidcTarget.name}`);
      setDeleteOidcTarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete OIDC provider');
    }
  };

  const togglePerm = (p: string) => {
    setRPerms((prev) => (prev.includes(p) ? prev.filter((x) => x !== p) : [...prev, p]));
  };

  const toggleGroupPerms = (perms: string[]) => {
    const allSelected = perms.every((p) => rPerms.includes(p));
    if (allSelected) {
      setRPerms((prev) => prev.filter((p) => !perms.includes(p)));
    } else {
      setRPerms((prev) => Array.from(new Set([...prev, ...perms])));
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.access.title')}
        subtitle={t('pages.access.subtitle')}
        actions={
          <>
            {tab === 'users' && canUsersCreate && (
              <Button variant="primary" onClick={() => setUserCreateOpen(true)}>
                <UserPlus className="w-3.5 h-3.5" /> New User
              </Button>
            )}
            {tab === 'roles' && canRolesCreate && (
              <Button variant="primary" onClick={openCreateRole}>
                <Plus className="w-3.5 h-3.5" /> New Role
              </Button>
            )}
            {tab === 'tokens' && canTokensCreate && (
              <Button
                variant="primary"
                onClick={() => {
                  const defaultPerms = grantablePermissions.includes('releases:sync')
                    ? ['releases:sync']
                    : grantablePermissions.slice(0, 1);
                  setTLevel(String(minChildLevel));
                  setTPerms(defaultPerms);
                  setTokenDrawerOpen(true);
                }}
              >
                <KeyRound className="w-3.5 h-3.5" /> New API Token
              </Button>
            )}
            {tab === 'oidc' && canOidcWrite && (
              <Button variant="primary" onClick={openCreateOidc}>
                <Plus className="w-3.5 h-3.5" /> Add Provider
              </Button>
            )}
          </>
        }
      />

      <TabBar<TabKey>
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'users', label: 'Users', icon: Users, count: users.length, visible: canUsersRead },
          { key: 'roles', label: 'Roles & Permissions', icon: Shield, count: roles.length, visible: canRolesRead },
          { key: 'tokens', label: 'API Tokens', icon: KeyRound, count: tokens.length, visible: canTokensView },
          { key: 'oidc', label: 'OIDC Providers', icon: Globe, count: oidcProviders.length, visible: canOidcRead },
        ]}
      />

      {issuedSecret && (
        <div className="rounded-md border border-[#FF9830]/40 bg-[#FF9830]/10 p-4 space-y-3">
          <div className="flex items-center justify-between gap-2">
            <div className="text-[13px] font-semibold text-amber-900 dark:text-[#FF9830]">
              Save the API Secret for "{issuedSecret.name}" now — it will not be shown again
            </div>
            <Button size="sm" variant="ghost" onClick={() => setIssuedSecret(null)}>
              Dismiss
            </Button>
          </div>
          <div className="grid grid-cols-1 gap-2">
            <div className="space-y-1">
              <div className="text-[11px] font-medium uppercase tracking-wider text-slate-600 dark:text-[#8E95A5]">
                API Key (<span className="mono">X-Velda-Api-Key</span>)
              </div>
              <div className="flex items-center gap-2">
                <code className="flex-1 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#0D0E12] px-3 py-1.5 text-[12px] break-all">
                  {issuedSecret.apiKey}
                </code>
                <Button
                  size="sm"
                  onClick={() => void copyCredential('key', issuedSecret.apiKey, 'API Key')}
                >
                  {copiedField === 'key' ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
                  {copiedField === 'key' ? 'Copied' : 'Copy Key'}
                </Button>
              </div>
            </div>
            <div className="space-y-1">
              <div className="text-[11px] font-medium uppercase tracking-wider text-amber-900 dark:text-[#FF9830]">
                API Secret (<span className="mono">X-Velda-Api-Secret</span> · shown once)
              </div>
              <div className="flex items-center gap-2">
                <code className="flex-1 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#0D0E12] px-3 py-1.5 text-[12px] break-all">
                  {issuedSecret.apiSecret}
                </code>
                <Button
                  size="sm"
                  variant="primary"
                  onClick={() => void copyCredential('secret', issuedSecret.apiSecret, 'API Secret')}
                >
                  {copiedField === 'secret' ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
                  {copiedField === 'secret' ? 'Copied' : 'Copy Secret'}
                </Button>
              </div>
            </div>
            <div className="flex items-center justify-between gap-2 pt-1">
              <code className="text-[11px] text-slate-700 dark:text-[#CCCCDC] truncate">
                curl -H "X-Velda-Api-Key: {issuedSecret.apiKey}" -H "X-Velda-Api-Secret: {issuedSecret.apiSecret}" {window.location.origin}/api/v1/auth/me
              </code>
              <Button
                size="sm"
                variant="ghost"
                className="shrink-0 whitespace-nowrap"
                onClick={() =>
                  void copyCredential(
                    'curl',
                    `curl -H "X-Velda-Api-Key: ${issuedSecret.apiKey}" -H "X-Velda-Api-Secret: ${issuedSecret.apiSecret}" ${window.location.origin}/api/v1/auth/me`,
                    'curl command',
                  )
                }
              >
                {copiedField === 'curl' ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
                Copy curl
              </Button>
            </div>
          </div>
        </div>
      )}

      {tab === 'users' && canUsersRead && (
        <Panel title="Operator Accounts">
          {users.length === 0 ? (
            <EmptyState icon={<Users className="h-5 w-5" />} title="No users found" />
          ) : (
            <Table
              sort={userSort}
              onSort={setUserSort}
              headers={[
                { label: 'Username', sortKey: 'username' },
                { label: 'Role', sortKey: 'role' },
                { label: 'Level', sortKey: 'level' },
                { label: 'Status', sortKey: 'status' },
                { label: 'Created', sortKey: 'created' },
                'Actions',
              ]}
            >
              {sortRows(users, userSort, {
                username: (u) => u.username,
                role: (u) => u.role,
                level: (u) => u.role_level ?? UNRANKED_LEVEL,
                status: (u) => u.enabled,
                created: (u) => Date.parse(u.created_at),
              }).map((u) => {
                const isSelf = u.id === currentUser?.id;
                const manageable = !isSelf && canManageRank(u.role_level);
                return (
                <tr key={u.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                  <td className="py-2.5 px-3 font-medium text-[#24292E] dark:text-[#F0F2F5] mono">
                    <div className="flex items-center gap-1.5">
                      <span>{u.username}</span>
                      {isSelf && <Badge tone="neutral">you</Badge>}
                      {u.totp_enabled && <Badge tone="emerald">2FA</Badge>}
                    </div>
                  </td>
                  <td className="py-2.5 px-3">
                    {u.role ? (
                      <Badge tone={levelTone(u.role_level)}>{u.role}</Badge>
                    ) : (
                      <Badge tone="neutral">unassigned</Badge>
                    )}
                  </td>
                  <td className="py-2.5 px-3 mono">
                    {u.role_level !== null && u.role_level !== undefined ? (
                      <Badge tone={levelTone(u.role_level)}>L{u.role_level}</Badge>
                    ) : (
                      <span className="text-slate-400 dark:text-[#6E7687]">—</span>
                    )}
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone={u.enabled ? 'emerald' : 'rose'}>
                      {u.enabled ? 'enabled' : 'disabled'}
                    </Badge>
                  </td>
                  <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                    {formatRelativeTime(u.created_at)}
                  </td>
                  <td className="py-2.5 px-3">
                    {isSelf ? (
                      <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">
                        Your account · My Account
                      </span>
                    ) : !manageable ? (
                      <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">
                        Same rank · read-only
                      </span>
                    ) : canUsersUpdate || canRolesAssign || canUsersDelete ? (
                      <div className="flex flex-wrap items-center gap-1.5">
                        {(canUsersUpdate || canRolesAssign) && (
                          <Button
                            size="sm"
                            onClick={() => {
                              setEditUser(u);
                              setEditRole(u.role);
                              setEditEnabled(u.enabled);
                            }}
                          >
                            <Pencil className="w-3 h-3" /> Edit
                          </Button>
                        )}
                        {canUsersUpdate && (
                          u.enabled ? (
                            <Button size="sm" variant="secondary" onClick={() => setDisableTarget(u)}>
                              <UserX className="w-3 h-3" /> Disable
                            </Button>
                          ) : (
                            <Button size="sm" variant="primary" onClick={() => void setUserEnabled(u, true)}>
                              <UserCheck className="w-3 h-3" /> Enable
                            </Button>
                          )
                        )}
                        {canUsersUpdate && (
                          <Button
                            size="sm"
                            onClick={() => {
                              setResetUser(u);
                              setResetPw('');
                              setResetForce(true);
                            }}
                          >
                            <RotateCcw className="w-3 h-3" /> Reset PW
                          </Button>
                        )}
                        {canUsersUpdate && u.totp_enabled && (
                          <Button size="sm" variant="secondary" onClick={() => setReset2FATarget(u)}>
                            <ShieldOff className="w-3 h-3" /> Reset 2FA
                          </Button>
                        )}
                        {canUsersDelete && (
                          <Button size="sm" variant="danger" onClick={() => setDeleteUserTarget(u)}>
                            <Trash2 className="w-3 h-3" />
                          </Button>
                        )}
                      </div>
                    ) : (
                      <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">Read-only</span>
                    )}
                  </td>
                </tr>
                );
              })}
            </Table>
          )}
        </Panel>
      )}

      {tab === 'roles' && canRolesRead && (
        <Panel title="RBAC Roles">
          <Table
            sort={roleSort}
            onSort={setRoleSort}
            headers={[
              { label: 'Role', sortKey: 'name' },
              { label: 'Level', sortKey: 'level' },
              'Actions',
            ]}
          >
            {sortRows(roles, roleSort, {
              name: (r) => r.name,
              level: (r) => r.level,
            }).map((r) => {
              const manageable = canManageRank(r.level);
              return (
              <tr key={r.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                <td className="py-2.5 px-3">
                  <div className="font-medium text-[#24292E] dark:text-[#F0F2F5] flex items-center gap-1.5">
                    <Shield className="w-3.5 h-3.5 text-[#FF9830]" />
                    {r.name}
                  </div>
                  {r.description && (
                    <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">{r.description}</div>
                  )}
                </td>
                <td className="py-2.5 px-3 mono">
                  <Badge tone={levelTone(r.level)}>
                    {r.level === 0 ? 'L0 · root' : `L${r.level}`}
                  </Badge>
                </td>
                <td className="py-2.5 px-3">
                  {!manageable ? (
                    <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">Same / higher rank</span>
                  ) : (canRolesUpdate || canRolesDelete) && r.assignable ? (
                    <div className="flex items-center gap-1.5">
                      {canRolesUpdate && (
                        <Button size="sm" onClick={() => void openEditRole(r)}>
                          <Pencil className="w-3 h-3" />
                        </Button>
                      )}
                      {canRolesDelete && (
                        <Button size="sm" variant="danger" onClick={() => setDeleteRoleTarget(r)}>
                          <Trash2 className="w-3 h-3" />
                        </Button>
                      )}
                    </div>
                  ) : canRolesUpdate || canRolesDelete ? (
                    <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">Outside your permissions</span>
                  ) : (
                    <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">Read-only</span>
                  )}
                </td>
              </tr>
              );
            })}
          </Table>
        </Panel>
      )}

      {tab === 'tokens' && canTokensView && (
        <Panel
          title="API Tokens"
          subtitle="Revocable API keys scoped to fine-grained permissions. Permissions are hidden from listings to prevent scope disclosure."
        >
          {tokens.length === 0 ? (
            <EmptyState
              icon={<KeyRound className="h-5 w-5" />}
              title="No API tokens yet"
              description="Click 'New API Token' to create a fine-grained API key & secret scoped to your permissions."
            />
          ) : (
            <Table
              sort={tokenSort}
              onSort={setTokenSort}
              headers={[
                { label: 'Name', sortKey: 'name' },
                { label: 'Level', sortKey: 'level' },
                { label: 'API Key', sortKey: 'key' },
                { label: 'Created By', sortKey: 'by' },
                { label: 'Expires', sortKey: 'expires' },
                { label: 'Last Used', sortKey: 'used' },
                'Actions',
              ]}
            >
              {sortRows(tokens, tokenSort, {
                name: (t) => t.name,
                level: (t) => t.level,
                key: (t) => t.api_key,
                by: (t) => t.created_by,
                expires: (t) => (t.expires_at ? Date.parse(t.expires_at) : Number.MAX_SAFE_INTEGER),
                used: (t) => (t.last_used_at ? Date.parse(t.last_used_at) : 0),
              }).map((tok) => (
                <tr key={tok.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                  <td className="py-2.5 px-3 font-medium text-[#24292E] dark:text-[#F0F2F5]">{tok.name}</td>
                  <td className="py-2.5 px-3 mono">
                    <Badge tone={levelTone(tok.level)}>L{tok.level}</Badge>
                  </td>
                  <td className="py-2.5 px-3">
                    <div className="inline-flex items-center gap-1.5">
                      <code className="mono text-[11.5px] text-slate-700 dark:text-[#CCCCDC]">{tok.api_key}</code>
                      <button
                        type="button"
                        onClick={async () => {
                          if (await copyToClipboard(tok.api_key)) toast.success('Copied API Key');
                        }}
                        className="text-slate-400 hover:text-slate-700 dark:hover:text-[#F0F2F5] cursor-pointer"
                        title="Copy API Key"
                      >
                        <Copy className="w-3 h-3" />
                      </button>
                    </div>
                  </td>
                  <td className="py-2.5 px-3 mono text-[12px]">{tok.created_by}</td>
                  <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                    {tok.expires_at ? new Date(tok.expires_at).toLocaleDateString() : 'Never'}
                  </td>
                  <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                    {formatRelativeTime(tok.last_used_at)}
                  </td>
                  <td className="py-2.5 px-3">
                    {canTokensDelete && canManageRank(tok.level) ? (
                      <Button size="sm" variant="danger" onClick={() => setRevokeTarget(tok)}>
                        <Trash2 className="w-3.5 h-3.5" /> Revoke
                      </Button>
                    ) : canTokensDelete ? (
                      <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">Same / higher rank</span>
                    ) : null}
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Panel>
      )}

      {tab === 'oidc' && canOidcRead && (
        <Panel
          title="OAuth2 / OIDC Identity Providers"
          subtitle="Configure external IdPs (Keycloak, Google, GitHub, Authentik). Users must link their account under My Account -> OAuth2 before signing in via SSO."
        >
          {oidcProviders.length === 0 ? (
            <EmptyState
              icon={<Globe className="h-5 w-5" />}
              title="No OIDC providers configured"
              description="Add an OIDC or OAuth2 provider so provisioned operators can link their external identity."
              action={
                canOidcWrite && (
                  <Button variant="primary" size="sm" onClick={openCreateOidc}>
                    <Plus className="w-3.5 h-3.5" /> Add Provider
                  </Button>
                )
              }
            />
          ) : (
            <Table
              sort={oidcSort}
              onSort={setOidcSort}
              headers={[
                { label: 'Provider', sortKey: 'name' },
                { label: 'Type', sortKey: 'type' },
                { label: 'Issuer / Client ID', sortKey: 'issuer' },
                { label: 'Status', sortKey: 'enabled' },
                'Actions',
              ]}
            >
              {sortRows(oidcProviders, oidcSort, {
                name: (p) => p.name,
                type: (p) => p.provider_type,
                issuer: (p) => p.issuer_url || p.auth_url,
                enabled: (p) => p.enabled,
              }).map((p) => {
                const cbUrl = `${window.location.origin}/api/v1/auth/oidc/${encodeURIComponent(p.slug)}/callback`;
                return (
                  <tr key={p.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                    <td className="py-2.5 px-3">
                      <div className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{p.name}</div>
                      <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5]">slug={p.slug}</div>
                    </td>
                    <td className="py-2.5 px-3">
                      <Badge tone="blue">{p.provider_type}</Badge>
                    </td>
                    <td className="py-2.5 px-3 mono text-[11.5px]">
                      <div className="truncate max-w-xs text-[#24292E] dark:text-[#CCCCDC]">
                        {p.issuer_url || p.auth_url || 'GitHub OAuth2'}
                      </div>
                      <div className="text-slate-500 dark:text-[#8E95A5]">client_id={p.client_id}</div>
                    </td>
                    <td className="py-2.5 px-3">
                      <Badge tone={p.enabled ? 'emerald' : 'neutral'}>{p.enabled ? 'enabled' : 'disabled'}</Badge>
                    </td>
                    <td className="py-2.5 px-3">
                      <div className="flex items-center gap-1.5">
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={async () => {
                            if (await copyToClipboard(cbUrl)) toast.success('Copied callback URL');
                          }}
                        >
                          <Copy className="w-3 h-3" /> Callback
                        </Button>
                        {canOidcWrite && (
                          <>
                            <Button size="sm" onClick={() => openEditOidc(p)}>
                              <Pencil className="w-3 h-3" />
                            </Button>
                            <Button size="sm" variant="danger" onClick={() => setDeleteOidcTarget(p)}>
                              <Trash2 className="w-3 h-3" />
                            </Button>
                          </>
                        )}
                      </div>
                    </td>
                  </tr>
                );
              })}
            </Table>
          )}
        </Panel>
      )}

      {/* Create User Drawer */}
      <Drawer
        open={userCreateOpen}
        onClose={() => setUserCreateOpen(false)}
        title="Create Operator User"
        width="max-w-md"
        footer={
          <>
            <Button onClick={() => setUserCreateOpen(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void createUser()}>
              Create User
            </Button>
          </>
        }
      >
        <Field label="Username" required>
          <Input value={uName} onChange={(e) => setUName(e.target.value)} placeholder="operator-1" />
        </Field>
        <Field label="Initial Password" hint="min 8 chars" required>
          <Input type="password" value={uPass} onChange={(e) => setUPass(e.target.value)} />
        </Field>
        {canRolesAssign ? (
          <Field
            label="Role"
            hint={uRole ? roles.find((r) => r.name === uRole)?.description || undefined : 'Unassigned accounts sign in with zero permissions until a role is granted.'}
          >
            <Select value={uRole} onChange={(e) => setURole(e.target.value)}>
              <option value="">No role (unassigned — 0 permissions)</option>
              {assignableRoles.map((r) => (
                <option key={r.name} value={r.name}>
                  {r.name} (L{r.level})
                </option>
              ))}
            </Select>
          </Field>
        ) : (
          <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] px-3 py-2 text-[11.5px] text-slate-600 dark:text-[#8E95A5]">
            Account will be created without a role (0 permissions). An operator with <code className="mono">roles:assign</code> can grant access later.
          </div>
        )}
        <div className="flex items-center justify-between pt-1">
          <span className="text-xs text-[#24292E] dark:text-[#CCCCDC]">Force password change on first login</span>
          <Switch checked={uMustChange} onChange={setUMustChange} />
        </div>
      </Drawer>

      {/* Edit User Drawer */}
      <Drawer
        open={Boolean(editUser)}
        onClose={() => setEditUser(null)}
        title={editUser ? `Edit User: ${editUser.username}` : ''}
        width="max-w-md"
        footer={
          <>
            <Button onClick={() => setEditUser(null)}>Cancel</Button>
            <Button variant="primary" onClick={() => void saveEditUser()}>
              Save Changes
            </Button>
          </>
        }
      >
        <Field
          label="Assigned Role"
          hint={canRolesAssign ? undefined : 'Requires roles:assign permission to change.'}
        >
          <Select value={editRole} onChange={(e) => setEditRole(e.target.value)} disabled={!canRolesAssign}>
            <option value="">No role (unassigned — 0 permissions)</option>
            {editUser?.role && !assignableRoles.some((r) => r.name === editUser.role) && (
              <option value={editUser.role}>{editUser.role}</option>
            )}
            {assignableRoles.map((r) => (
              <option key={r.name} value={r.name}>
                {r.description ? `${r.name} (L${r.level}) — ${r.description}` : `${r.name} (L${r.level})`}
              </option>
            ))}
          </Select>
        </Field>
        {canUsersUpdate && (
          <div className="flex items-center justify-between pt-1">
            <span className="text-xs text-[#24292E] dark:text-[#CCCCDC]">Account Enabled</span>
            <Switch checked={editEnabled} onChange={setEditEnabled} />
          </div>
        )}
      </Drawer>

      {/* Reset Password Drawer */}
      <Drawer
        open={Boolean(resetUser)}
        onClose={() => setResetUser(null)}
        title={resetUser ? `Reset Password: ${resetUser.username}` : ''}
        width="max-w-md"
        footer={
          <>
            <Button onClick={() => setResetUser(null)}>Cancel</Button>
            <Button variant="amber" onClick={() => void saveResetPassword()}>
              Reset Password
            </Button>
          </>
        }
      >
        <Field label="New Temporary Password" hint="min 8 chars" required>
          <Input type="password" value={resetPw} onChange={(e) => setResetPw(e.target.value)} />
        </Field>
        <div className="flex items-center justify-between pt-1">
          <span className="text-xs text-[#24292E] dark:text-[#CCCCDC]">Require change at next sign-in</span>
          <Switch checked={resetForce} onChange={setResetForce} />
        </div>
      </Drawer>

      {/* Create / Edit Role Drawer with Grouped Permission Matrix */}
      <Drawer
        open={roleDrawerOpen}
        onClose={() => setRoleDrawerOpen(false)}
        title={editingRole ? `Edit Role: ${editingRole.name}` : 'Create Custom Role'}
        width="max-w-2xl"
        footer={
          <>
            <Button onClick={() => setRoleDrawerOpen(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void saveRole()}>
              Save Role
            </Button>
          </>
        }
      >
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
          <Field label="Role Name" required>
            <Input
              value={rName}
              onChange={(e) => setRName(e.target.value)}
              disabled={Boolean(editingRole)}
              placeholder="release-auditor"
            />
          </Field>
          <Field label="Hierarchy Level" hint={`min ${minChildLevel} (smaller = higher)`} required>
            <Input
              type="number"
              min={minChildLevel}
              max={1000}
              value={rLevel}
              onChange={(e) => setRLevel(e.target.value)}
            />
          </Field>
          <Field label="Description">
            <Input value={rDesc} onChange={(e) => setRDesc(e.target.value)} placeholder="Read-only release auditor" />
          </Field>
        </div>

        <div className="space-y-3 pt-1">
          <div className="flex items-center justify-between">
            <div className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
              Permission Matrix ({rPerms.length} / {permissions.length} selected)
            </div>
            <div className="flex items-center gap-2">
              <Button size="sm" variant="ghost" onClick={() => setRPerms([...permissions])}>
                Select All
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setRPerms([])}>
                Clear All
              </Button>
            </div>
          </div>
          {groupedPermissions.map(([group, perms]) => {
            const selectedCount = perms.filter((p) => rPerms.includes(p)).length;
            const allSelected = selectedCount === perms.length;
            return (
              <div
                key={group}
                className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-3 space-y-2"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                    {group}{' '}
                    <span className="mono font-normal">
                      ({selectedCount}/{perms.length})
                    </span>
                  </div>
                  <button
                    type="button"
                    onClick={() => toggleGroupPerms(perms)}
                    className="text-[11px] font-medium text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] hover:underline cursor-pointer"
                  >
                    {allSelected ? 'Clear' : 'Select All'}
                  </button>
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                  {perms.map((p) => (
                    <label
                      key={p}
                      className="flex items-center gap-2 rounded bg-slate-50 dark:bg-[#111217] px-2.5 py-1.5 text-xs cursor-pointer"
                    >
                      <input type="checkbox" checked={rPerms.includes(p)} onChange={() => togglePerm(p)} />
                      <span className="mono truncate">{p}</span>
                    </label>
                  ))}
                </div>
              </div>
            );
          })}
        </div>
      </Drawer>

      <Drawer
        open={tokenDrawerOpen}
        onClose={() => setTokenDrawerOpen(false)}
        title="New API Token"
        width="max-w-2xl"
        footer={
          <>
            <Button onClick={() => setTokenDrawerOpen(false)}>Cancel</Button>
            <Button variant="primary" disabled={tPerms.length === 0 || tName.trim().length < 2} onClick={() => void issueToken()}>
              Create API Token
            </Button>
          </>
        }
      >
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
          <Field label="Token Name" required>
            <Input value={tName} onChange={(e) => setTName(e.target.value)} placeholder="velda-gw-prod-1" />
          </Field>
          <Field label="Hierarchy Level" hint={`min ${minChildLevel} (smaller = higher)`} required>
            <Input
              type="number"
              min={minChildLevel}
              max={1000}
              value={tLevel}
              onChange={(e) => setTLevel(e.target.value)}
            />
          </Field>
          <Field label="Expires In (Days)" hint="0 = never expires">
            <Input type="number" min={0} value={tDays} onChange={(e) => setTDays(e.target.value)} />
          </Field>
        </div>

        <div className="space-y-3 pt-1">
          <div>
            <div className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
              Permissions ({tPerms.length} / {grantablePermissions.length} selected)
            </div>
            <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
              Only permissions held by your account can be granted.
            </div>
          </div>

          {groupedGrantablePermissions.map(([group, perms]) => {
            const selectedCount = perms.filter((p) => tPerms.includes(p)).length;
            const allSelected = selectedCount === perms.length;
            return (
              <div
                key={group}
                className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-3 space-y-2"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                    {group}{' '}
                    <span className="mono font-normal">
                      ({selectedCount}/{perms.length})
                    </span>
                  </div>
                  <button
                    type="button"
                    onClick={() => toggleTokenGroupPerms(perms)}
                    className="text-[11px] font-medium text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] hover:underline cursor-pointer"
                  >
                    {allSelected ? 'Clear' : 'Select All'}
                  </button>
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                  {perms.map((p) => (
                    <label
                      key={p}
                      className="flex items-center gap-2 rounded bg-slate-50 dark:bg-[#111217] px-2.5 py-1.5 text-xs cursor-pointer"
                    >
                      <input type="checkbox" checked={tPerms.includes(p)} onChange={() => toggleTokenPerm(p)} />
                      <span className="mono truncate">{p}</span>
                    </label>
                  ))}
                </div>
              </div>
            );
          })}
        </div>
      </Drawer>

      <ConfirmDialog
        open={Boolean(disableTarget)}
        title="Disable Operator Account?"
        message={`Disable "${disableTarget?.username}"? All active sessions for this account will be terminated immediately and sign-in will be blocked until re-enabled.`}
        confirmLabel="Disable Account"
        onCancel={() => setDisableTarget(null)}
        onConfirm={() => {
          if (disableTarget) void setUserEnabled(disableTarget, false);
        }}
      />

      <ConfirmDialog
        open={Boolean(deleteUserTarget)}
        title="Delete Operator User?"
        message={`Delete user "${deleteUserTarget?.username}"? All active sessions for this user will be immediately terminated.`}
        confirmLabel="Delete User"
        onCancel={() => setDeleteUserTarget(null)}
        onConfirm={() => void confirmDeleteUser()}
      />

      <ConfirmDialog
        open={Boolean(deleteRoleTarget)}
        title="Delete Custom Role?"
        message={`Delete role "${deleteRoleTarget?.name}"?`}
        confirmLabel="Delete Role"
        onCancel={() => setDeleteRoleTarget(null)}
        onConfirm={() => void confirmDeleteRole()}
      />

      <Drawer
        open={oidcDrawerOpen}
        onClose={() => setOidcDrawerOpen(false)}
        title={editingOidc ? `Edit OIDC Provider: ${editingOidc.name}` : 'Add OAuth2 / OIDC Provider'}
        width="max-w-lg"
        footer={
          <>
            <Button onClick={() => setOidcDrawerOpen(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void saveOidcProvider()}>
              Save Provider
            </Button>
          </>
        }
      >
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <Field label="Provider Type">
            <Select
              value={oType}
              onChange={(e) => applyOidcPreset(e.target.value as 'oidc' | 'google' | 'github' | 'custom')}
            >
              <option value="oidc">OIDC Discovery — Keycloak, Okta, Authentik, Azure AD</option>
              <option value="google">Google — accounts.google.com</option>
              <option value="github">GitHub — github.com OAuth2</option>
              <option value="custom">Custom OAuth2 — manual endpoints</option>
            </Select>
          </Field>
          <Field label="Slug" hint="lowercase id" required>
            <Input
              value={oSlug}
              onChange={(e) => setOSlug(e.target.value)}
              disabled={Boolean(editingOidc)}
              placeholder="keycloak"
              className="mono"
            />
          </Field>
        </div>
        <Field label="Display Name" required>
          <Input value={oName} onChange={(e) => setOName(e.target.value)} placeholder="Corp Keycloak SSO" />
        </Field>
        {oSlug.trim() && (
          <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-2.5 space-y-1">
            <div className="text-[11px] font-medium text-slate-500 dark:text-[#8E95A5]">
              Redirect / Callback URL (register in your IdP)
            </div>
            <div className="flex items-center gap-2">
              <code className="flex-1 text-[11.5px] mono break-all text-[#24292E] dark:text-[#CCCCDC]">
                {`${window.location.origin}/api/v1/auth/oidc/${encodeURIComponent(oSlug.trim().toLowerCase())}/callback`}
              </code>
              <Button
                size="sm"
                variant="secondary"
                onClick={async () => {
                  const url = `${window.location.origin}/api/v1/auth/oidc/${encodeURIComponent(oSlug.trim().toLowerCase())}/callback`;
                  if (await copyToClipboard(url)) toast.success('Copied callback URL');
                }}
              >
                <Copy className="w-3 h-3" />
              </Button>
            </div>
          </div>
        )}
        {oType !== 'github' && (
          <Field label="Issuer URL" hint="for /.well-known/openid-configuration">
            <Input
              value={oIssuer}
              onChange={(e) => setOIssuer(e.target.value)}
              placeholder="https://sso.example.com/realms/edge"
              className="mono"
            />
          </Field>
        )}
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <Field label="Client ID" required>
            <Input value={oClientId} onChange={(e) => setOClientId(e.target.value)} className="mono" />
          </Field>
          <Field
            label="Client Secret"
            hint={editingOidc?.has_client_secret ? 'leave blank to keep existing' : 'encrypted when secret key set'}
          >
            <Input
              type="password"
              value={oClientSecret}
              onChange={(e) => setOClientSecret(e.target.value)}
              placeholder={editingOidc?.has_client_secret ? '••••••••' : ''}
            />
          </Field>
        </div>
        <Field label="Scopes">
          <Input value={oScopes} onChange={(e) => setOScopes(e.target.value)} className="mono" />
        </Field>
        {oType === 'custom' && (
          <div className="space-y-3 pt-1">
            <Field label="Authorization URL">
              <Input value={oAuthUrl} onChange={(e) => setOAuthUrl(e.target.value)} className="mono" />
            </Field>
            <Field label="Token URL">
              <Input value={oTokenUrl} onChange={(e) => setOTokenUrl(e.target.value)} className="mono" />
            </Field>
            <Field label="UserInfo URL">
              <Input value={oUserinfoUrl} onChange={(e) => setOUserinfoUrl(e.target.value)} className="mono" />
            </Field>
          </div>
        )}
        <div className="flex items-center justify-between pt-1">
          <span className="text-xs text-[#24292E] dark:text-[#CCCCDC]">Provider Enabled</span>
          <Switch checked={oEnabled} onChange={setOEnabled} />
        </div>
      </Drawer>

      <ConfirmDialog
        open={Boolean(reset2FATarget)}
        title="Reset User 2FA?"
        message={`Disable two-factor authentication for "${reset2FATarget?.username}"? They will be able to sign in with password only until they re-enable 2FA.`}
        confirmLabel="Reset 2FA"
        onCancel={() => setReset2FATarget(null)}
        onConfirm={() => void confirmReset2FA()}
      />

      <ConfirmDialog
        open={Boolean(deleteOidcTarget)}
        title="Delete OIDC Provider?"
        message={`Delete provider "${deleteOidcTarget?.name}" (${deleteOidcTarget?.slug})? All linked user identities for this provider will also be removed.`}
        confirmLabel="Delete Provider"
        onCancel={() => setDeleteOidcTarget(null)}
        onConfirm={() => void confirmDeleteOidc()}
      />

      <ConfirmDialog
        open={Boolean(revokeTarget)}
        title="Revoke API Token?"
        message={`Revoke "${revokeTarget?.name}" (${revokeTarget?.api_key})? Any client authenticating with this API key will receive 401 immediately.`}
        confirmLabel="Revoke Token"
        onCancel={() => setRevokeTarget(null)}
        onConfirm={() => void confirmRevokeToken()}
      />
    </div>
  );
}
