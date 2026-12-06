import { useEffect, useMemo, useState, type FormEvent } from 'react';
import { toast } from 'sonner';
import {
  Plus,
  Trash2,
  Shield,
  UserPlus,
  Users,
  KeyRound,
  UserCog,
  Copy,
  Check,
  LockKeyhole,
  Pencil,
  RotateCcw,
} from 'lucide-react';
import { apiRequest, copyToClipboard, formatRelativeTime } from '../../api/client';
import type { APIToken, ListResponse, Role, User } from '../../api/types';
import { useAuth } from './AuthContext';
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

type TabKey = 'users' | 'roles' | 'tokens' | 'account';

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
    label: 'USERS, ROLES & TOKENS (IAM)',
    prefixes: ['users:', 'roles:', 'tokens:'],
  },
];

function hasSyncPermission(perms: string[] | undefined): boolean {
  if (!perms) return false;
  return perms.includes('*') || perms.includes('releases:read') || perms.includes('release:read');
}

export function AccessPage() {
  const { user: currentUser, can } = useAuth();
  const canUsersRead = can('users:read');
  const canUsersCreate = can('users:create');
  const canUsersUpdate = can('users:update');
  const canUsersDelete = can('users:delete');
  const canRolesRead = can('roles:read');
  const canRolesCreate = can('roles:create');
  const canRolesUpdate = can('roles:update');
  const canRolesDelete = can('roles:delete');
  const canTokensCreate = can('tokens:create');
  const canTokensDelete = can('tokens:delete');
  const canTokensView = canTokensCreate || canTokensDelete;

  const [tab, setTab] = useState<TabKey>(
    canUsersRead ? 'users' : canRolesRead ? 'roles' : canTokensView ? 'tokens' : 'account',
  );
  const [users, setUsers] = useState<User[]>([]);
  const [roles, setRoles] = useState<Role[]>([]);
  const [tokens, setTokens] = useState<APIToken[]>([]);
  const [permissions, setPermissions] = useState<string[]>([]);
  const [userSort, setUserSort] = useState<SortState | null>(null);
  const [roleSort, setRoleSort] = useState<SortState | null>(null);
  const [tokenSort, setTokenSort] = useState<SortState | null>(null);

  /* User Drawers */
  const [userCreateOpen, setUserCreateOpen] = useState(false);
  const [uName, setUName] = useState('');
  const [uPass, setUPass] = useState('');
  const [uRole, setURole] = useState('editor');
  const [uMustChange, setUMustChange] = useState(true);

  const [editUser, setEditUser] = useState<User | null>(null);
  const [editRole, setEditRole] = useState('viewer');
  const [editEnabled, setEditEnabled] = useState(true);

  const [resetUser, setResetUser] = useState<User | null>(null);
  const [resetPw, setResetPw] = useState('');
  const [resetForce, setResetForce] = useState(true);

  const [deleteUserTarget, setDeleteUserTarget] = useState<User | null>(null);

  const [roleDrawerOpen, setRoleDrawerOpen] = useState(false);
  const [editingRole, setEditingRole] = useState<Role | null>(null);
  const [rName, setRName] = useState('');
  const [rDesc, setRDesc] = useState('');
  const [rPerms, setRPerms] = useState<string[]>(['listeners:read', 'upstreams:read', 'routes:read', 'releases:read']);
  const [deleteRoleTarget, setDeleteRoleTarget] = useState<Role | null>(null);

  const [tokenDrawerOpen, setTokenDrawerOpen] = useState(false);
  const [tName, setTName] = useState('');
  const [tRole, setTRole] = useState('sync-agent');
  const [tDays, setTDays] = useState('90');
  const [issuedSecret, setIssuedSecret] = useState<{ name: string; role: string; plain: string } | null>(null);
  const [copied, setCopied] = useState(false);
  const [revokeTarget, setRevokeTarget] = useState<APIToken | null>(null);

  /* My Account Password */
  const [curPw, setCurPw] = useState('');
  const [newPw, setNewPw] = useState('');
  const [confirmPw, setConfirmPw] = useState('');
  const [pwSaving, setPwSaving] = useState(false);

  const load = async () => {
    try {
      const wantRoles = canRolesRead || canUsersCreate || canUsersUpdate || canTokensCreate;
      const wantPerms = canRolesRead || canRolesCreate || canRolesUpdate;
      const [uRes, rRes, pRes, tRes] = await Promise.all([
        canUsersRead ? apiRequest<ListResponse<User>>('/api/v1/users') : Promise.resolve({ items: [], total: 0 }),
        wantRoles
          ? apiRequest<ListResponse<Role>>('/api/v1/roles').catch(() => ({ items: [], total: 0 }))
          : Promise.resolve({ items: [], total: 0 }),
        wantPerms ? apiRequest<{ items: string[] }>('/api/v1/roles/permissions') : Promise.resolve({ items: [] }),
        canTokensView ? apiRequest<ListResponse<APIToken>>('/api/v1/auth/tokens') : Promise.resolve({ items: [], total: 0 }),
      ]);
      const loadedRoles = rRes.items ?? [];
      setUsers(uRes.items ?? []);
      setRoles(loadedRoles);
      setPermissions(pRes.items ?? []);
      setTokens(tRes.items ?? []);
      if (loadedRoles.length > 0 && !loadedRoles.some((r) => r.name === tRole)) {
        const defaultRole = loadedRoles.find((r) => r.name === 'sync-agent') ?? loadedRoles[0];
        setTRole(defaultRole.name);
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load access control data');
    }
  };

  useEffect(() => {
    void load();
  }, []);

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
    try {
      await apiRequest('/api/v1/users', {
        method: 'POST',
        body: { username: uName.trim(), password: uPass, role: uRole, must_change_password: uMustChange },
      });
      toast.success(`Created user ${uName}`);
      setUserCreateOpen(false);
      setUName('');
      setUPass('');
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to create user');
    }
  };

  const saveEditUser = async () => {
    if (!editUser) return;
    try {
      await apiRequest(`/api/v1/users/${encodeURIComponent(editUser.id)}`, {
        method: 'PUT',
        body: { role: editRole, enabled: editEnabled },
      });
      toast.success(`Updated user ${editUser.username}`);
      setEditUser(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update user');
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
    setRPerms(['listeners:read', 'upstreams:read', 'routes:read', 'releases:read']);
    setRoleDrawerOpen(true);
  };

  const openEditRole = (r: Role) => {
    setEditingRole(r);
    setRName(r.name);
    setRDesc(r.description);
    setRPerms([...r.permissions]);
    setRoleDrawerOpen(true);
  };

  const saveRole = async () => {
    try {
      if (editingRole) {
        await apiRequest(`/api/v1/roles/${encodeURIComponent(editingRole.id)}`, {
          method: 'PUT',
          body: { name: rName.trim(), description: rDesc.trim(), permissions: rPerms },
        });
        toast.success(`Updated role ${rName}`);
      } else {
        await apiRequest('/api/v1/roles', {
          method: 'POST',
          body: { name: rName.trim(), description: rDesc.trim(), permissions: rPerms },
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
    try {
      const days = Number(tDays);
      const res = await apiRequest<{ token: APIToken; plain: string }>('/api/v1/auth/tokens', {
        method: 'POST',
        body: {
          name: tName.trim(),
          role: tRole,
          expires_in_days: Number.isFinite(days) && days > 0 ? days : 0,
        },
      });
      setIssuedSecret({ name: res.token.name, role: res.token.role, plain: res.plain });
      setTokenDrawerOpen(false);
      setTName('');
      toast.success(`Issued "${res.token.role}" token "${res.token.name}"`);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to issue token');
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

  const copyPlain = async (val: string) => {
    const ok = await copyToClipboard(val);
    if (ok) {
      setCopied(true);
      toast.success('Copied token to clipboard');
      setTimeout(() => setCopied(false), 1800);
    } else {
      toast.error('Copy failed — please select and copy the token manually');
    }
  };

  const handlePasswordChange = async (e: FormEvent) => {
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
      toast.success('Password updated successfully');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update password');
    } finally {
      setPwSaving(false);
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
        title="Users & Access Control (RBAC)"
        subtitle="Manage operator accounts, granular role permissions, and RBAC-scoped API / Data Plane sync tokens"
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
                  const defaultRole = roles.find((r) => r.name === 'sync-agent') ?? roles[0];
                  if (defaultRole) setTRole(defaultRole.name);
                  setTokenDrawerOpen(true);
                }}
              >
                <KeyRound className="w-3.5 h-3.5" /> Issue Token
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
          { key: 'account', label: 'My Account', icon: UserCog, visible: true },
        ]}
      />

      {issuedSecret && (
        <div className="rounded-md border border-[#FF9830]/40 bg-[#FF9830]/10 p-4 space-y-2">
          <div className="flex items-center justify-between gap-2">
            <div className="text-[13px] font-semibold text-amber-900 dark:text-[#FF9830]">
              Copy your new "{issuedSecret.role}" token "{issuedSecret.name}" now — it will not be shown again
            </div>
            <Button size="sm" variant="ghost" onClick={() => setIssuedSecret(null)}>
              Dismiss
            </Button>
          </div>
          <div className="flex items-center gap-2">
            <code className="flex-1 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#0D0E12] px-3 py-1.5 text-[12px] break-all">
              {issuedSecret.plain}
            </code>
            <Button size="sm" variant="primary" onClick={() => void copyPlain(issuedSecret.plain)}>
              {copied ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
              {copied ? 'Copied' : 'Copy'}
            </Button>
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
                { label: 'Status', sortKey: 'status' },
                { label: 'Created', sortKey: 'created' },
                'Actions',
              ]}
            >
              {sortRows(users, userSort, {
                username: (u) => u.username,
                role: (u) => u.role,
                status: (u) => u.enabled,
                created: (u) => Date.parse(u.created_at),
              }).map((u) => {
                const isSystemAdmin = u.username === 'admin';
                const isSelf = u.id === currentUser?.id;
                return (
                <tr key={u.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                  <td className="py-2.5 px-3 font-medium text-[#24292E] dark:text-[#F0F2F5] mono">
                    <div className="flex items-center gap-1.5">
                      <span>{u.username}</span>
                      {isSystemAdmin && <Badge tone="purple">system</Badge>}
                    </div>
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone={u.role === 'admin' ? 'amber' : 'blue'}>{u.role}</Badge>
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
                    {isSystemAdmin ? (
                      <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">
                        Protected · manage in My Account
                      </span>
                    ) : canUsersUpdate || canUsersDelete ? (
                      <div className="flex items-center gap-1.5">
                        {canUsersUpdate && (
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
                        {!isSelf && canUsersUpdate && (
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
                        {!isSelf && canUsersDelete && (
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
        <Panel title="RBAC Roles & Permissions">
          <Table
            sort={roleSort}
            onSort={setRoleSort}
            headers={[
              { label: 'Role', sortKey: 'name' },
              { label: 'Type', sortKey: 'type' },
              { label: 'Permissions', sortKey: 'perms' },
              'Actions',
            ]}
          >
            {sortRows(roles, roleSort, {
              name: (r) => r.name,
              type: (r) => r.is_system,
              perms: (r) => r.permissions.length,
            }).map((r) => (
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
                <td className="py-2.5 px-3">
                  <Badge tone={r.is_system ? 'purple' : 'neutral'}>
                    {r.is_system ? 'system' : 'custom'}
                  </Badge>
                </td>
                <td className="py-2.5 px-3">
                  <div className="flex flex-wrap gap-1">
                    {r.permissions.map((p) => (
                      <Badge key={p} tone="blue">
                        {p}
                      </Badge>
                    ))}
                  </div>
                </td>
                <td className="py-2.5 px-3">
                  {r.is_system ? (
                    <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">Protected</span>
                  ) : canRolesUpdate || canRolesDelete ? (
                    <div className="flex items-center gap-1.5">
                      {canRolesUpdate && (
                        <Button size="sm" onClick={() => openEditRole(r)}>
                          <Pencil className="w-3 h-3" />
                        </Button>
                      )}
                      {canRolesDelete && (
                        <Button size="sm" variant="danger" onClick={() => setDeleteRoleTarget(r)}>
                          <Trash2 className="w-3 h-3" />
                        </Button>
                      )}
                    </div>
                  ) : (
                    <span className="text-[11.5px] text-slate-400 dark:text-[#8E95A5]">Read-only</span>
                  )}
                </td>
              </tr>
            ))}
          </Table>
        </Panel>
      )}

      {tab === 'tokens' && canTokensView && (
        <Panel
          title="API & Sync Bearer Tokens"
          subtitle="Any token assigned a role with releases:read can authenticate Data Plane velda-sync against the Sync port."
        >
          {tokens.length === 0 ? (
            <EmptyState
              icon={<KeyRound className="h-5 w-5" />}
              title="No DB-issued tokens yet"
              description="Click 'Issue Token' to mint a revocable RBAC bearer token."
            />
          ) : (
            <Table
              sort={tokenSort}
              onSort={setTokenSort}
              headers={[
                { label: 'Name', sortKey: 'name' },
                { label: 'Role', sortKey: 'role' },
                { label: 'Prefix', sortKey: 'prefix' },
                { label: 'Created By', sortKey: 'by' },
                { label: 'Expires', sortKey: 'expires' },
                { label: 'Last Used', sortKey: 'used' },
                'Actions',
              ]}
            >
              {sortRows(tokens, tokenSort, {
                name: (t) => t.name,
                role: (t) => t.role,
                prefix: (t) => t.prefix,
                by: (t) => t.created_by,
                expires: (t) => (t.expires_at ? Date.parse(t.expires_at) : Number.MAX_SAFE_INTEGER),
                used: (t) => (t.last_used_at ? Date.parse(t.last_used_at) : 0),
              }).map((tok) => {
                const perms = tok.permissions ?? [];
                const canSync = hasSyncPermission(perms);
                const permLabel = perms.includes('*')
                  ? 'all'
                  : `${perms.length} ${perms.length === 1 ? 'perm' : 'perms'}`;
                return (
                  <tr key={tok.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                    <td className="py-2.5 px-3 font-medium text-[#24292E] dark:text-[#F0F2F5]">{tok.name}</td>
                    <td className="py-2.5 px-3">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <Badge tone={tok.role === 'admin' ? 'amber' : 'blue'}>{tok.role}</Badge>
                        <span className="text-[11px] mono text-slate-500 dark:text-[#8E95A5]">{permLabel}</span>
                        {canSync && <Badge tone="emerald">DP Sync ✓</Badge>}
                      </div>
                    </td>
                    <td className="py-2.5 px-3 mono text-[12px]">{tok.prefix}…</td>
                    <td className="py-2.5 px-3 mono text-[12px]">{tok.created_by}</td>
                    <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                      {tok.expires_at ? new Date(tok.expires_at).toLocaleDateString() : 'Never'}
                    </td>
                    <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                      {formatRelativeTime(tok.last_used_at)}
                    </td>
                    <td className="py-2.5 px-3">
                      {canTokensDelete && (
                        <Button size="sm" variant="danger" onClick={() => setRevokeTarget(tok)}>
                          <Trash2 className="w-3.5 h-3.5" /> Revoke
                        </Button>
                      )}
                    </td>
                  </tr>
                );
              })}
            </Table>
          )}
        </Panel>
      )}

      {tab === 'account' && (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
          <Panel title="Current Principal" subtitle="Your active session identity and effective RBAC permissions">
            <div className="space-y-3 text-[12.5px]">
              <div className="flex items-center justify-between py-1.5 border-b border-slate-100 dark:border-[#23272e]">
                <span className="text-slate-500 dark:text-[#8E95A5]">Username</span>
                <span className="mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  {currentUser?.username}
                </span>
              </div>
              <div className="flex items-center justify-between py-1.5 border-b border-slate-100 dark:border-[#23272e]">
                <span className="text-slate-500 dark:text-[#8E95A5]">Role</span>
                <Badge tone="amber">{currentUser?.role}</Badge>
              </div>
              <div className="flex items-center justify-between py-1.5 border-b border-slate-100 dark:border-[#23272e]">
                <span className="text-slate-500 dark:text-[#8E95A5]">Auth Method</span>
                <span className="mono">{currentUser?.auth_type}</span>
              </div>
              <div>
                <div className="text-[11.5px] text-slate-500 dark:text-[#8E95A5] mb-1.5">
                  Effective Permissions
                </div>
                <div className="flex flex-wrap gap-1">
                  {(currentUser?.permissions ?? []).map((p) => (
                    <Badge key={p} tone="blue">
                      {p}
                    </Badge>
                  ))}
                </div>
              </div>
            </div>
          </Panel>

          <Panel title="Change Password" subtitle="Update your local operator password (min 8 characters)">
            <form onSubmit={handlePasswordChange} className="space-y-3.5">
              <Field label="Current Password" required>
                <Input type="password" value={curPw} onChange={(e) => setCurPw(e.target.value)} required />
              </Field>
              <Field label="New Password" hint="min 8 chars" required>
                <Input type="password" value={newPw} onChange={(e) => setNewPw(e.target.value)} required />
              </Field>
              <Field label="Confirm New Password" required>
                <Input type="password" value={confirmPw} onChange={(e) => setConfirmPw(e.target.value)} required />
              </Field>
              <div className="flex justify-end pt-1">
                <Button type="submit" variant="primary" disabled={pwSaving}>
                  <LockKeyhole className="w-3.5 h-3.5" />
                  {pwSaving ? 'Updating…' : 'Update Password'}
                </Button>
              </div>
            </form>
          </Panel>
        </div>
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
        <Field label="Role">
          <Select value={uRole} onChange={(e) => setURole(e.target.value)}>
            {roles.map((r) => (
              <option key={r.name} value={r.name}>
                {r.description ? `${r.name} — ${r.description}` : r.name}
              </option>
            ))}
          </Select>
        </Field>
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
        <Field label="Assigned Role">
          <Select value={editRole} onChange={(e) => setEditRole(e.target.value)}>
            {roles.map((r) => (
              <option key={r.name} value={r.name}>
                {r.description ? `${r.name} — ${r.description}` : r.name}
              </option>
            ))}
          </Select>
        </Field>
        <div className="flex items-center justify-between pt-1">
          <span className="text-xs text-[#24292E] dark:text-[#CCCCDC]">Account Enabled</span>
          <Switch checked={editEnabled} onChange={setEditEnabled} />
        </div>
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
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <Field label="Role Name" required>
            <Input
              value={rName}
              onChange={(e) => setRName(e.target.value)}
              disabled={Boolean(editingRole)}
              placeholder="release-auditor"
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
                    className="text-[11px] font-medium text-[#3871DC] dark:text-[#5794F2] hover:underline cursor-pointer"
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
        title="Issue RBAC API / Sync Bearer Token"
        width="max-w-md"
        footer={
          <>
            <Button onClick={() => setTokenDrawerOpen(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void issueToken()}>
              Issue Token
            </Button>
          </>
        }
      >
        <Field label="Token Name" required>
          <Input value={tName} onChange={(e) => setTName(e.target.value)} placeholder="velda-gw-prod-1" />
        </Field>
        <Field
          label="Role"
          hint="Any token assigned a role with releases:read can authenticate Data Plane velda-sync against the Sync port."
          required
        >
          <Select value={tRole} onChange={(e) => setTRole(e.target.value)}>
            {roles.map((r) => (
              <option key={r.name} value={r.name}>
                {r.description ? `${r.name} — ${r.description}` : r.name}
              </option>
            ))}
          </Select>
        </Field>
        <Field label="Expires In (Days)" hint="0 = never expires">
          <Input type="number" min={0} value={tDays} onChange={(e) => setTDays(e.target.value)} />
        </Field>
      </Drawer>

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

      <ConfirmDialog
        open={Boolean(revokeTarget)}
        title="Revoke Bearer Token?"
        message={`Revoke "${revokeTarget?.name}" (${revokeTarget?.prefix}…)? Any client authenticating with this token will receive 401 immediately.`}
        confirmLabel="Revoke Token"
        onCancel={() => setRevokeTarget(null)}
        onConfirm={() => void confirmRevokeToken()}
      />
    </div>
  );
}
