import { useEffect, useState, type FormEvent } from 'react';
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
} from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { APIToken, ListResponse, Role, User } from '../../api/types';
import { useAuth } from './AuthContext';
import {
  Badge,
  Button,
  EmptyState,
  Field,
  Input,
  Modal,
  PageHeader,
  Panel,
  Select,
  TabBar,
  Table,
} from '../../components/ui';

type TabKey = 'users' | 'roles' | 'tokens' | 'account';

export function AccessPage() {
  const { user: currentUser, can } = useAuth();
  const canUsers = can('users:manage');
  const canRoles = can('roles:manage');

  const [tab, setTab] = useState<TabKey>(canUsers ? 'users' : canRoles ? 'roles' : 'account');
  const [users, setUsers] = useState<User[]>([]);
  const [roles, setRoles] = useState<Role[]>([]);
  const [tokens, setTokens] = useState<APIToken[]>([]);
  const [permissions, setPermissions] = useState<string[]>([]);

  const [userModal, setUserModal] = useState(false);
  const [uName, setUName] = useState('');
  const [uPass, setUPass] = useState('');
  const [uRole, setURole] = useState('editor');
  const [uMustChange, setUMustChange] = useState(true);

  const [roleModal, setRoleModal] = useState(false);
  const [rName, setRName] = useState('');
  const [rDesc, setRDesc] = useState('');
  const [rPerms, setRPerms] = useState<string[]>(['config:read', 'release:read']);

  const [tokenModal, setTokenModal] = useState(false);
  const [tName, setTName] = useState('');
  const [tScope, setTScope] = useState<'sync' | 'admin'>('sync');
  const [tDays, setTDays] = useState('90');
  const [issuedSecret, setIssuedSecret] = useState<{ name: string; scope: string; plain: string } | null>(null);
  const [copied, setCopied] = useState(false);

  const [curPw, setCurPw] = useState('');
  const [newPw, setNewPw] = useState('');
  const [confirmPw, setConfirmPw] = useState('');
  const [pwSaving, setPwSaving] = useState(false);

  const load = async () => {
    try {
      const [uRes, rRes, pRes, tRes] = await Promise.all([
        canUsers ? apiRequest<ListResponse<User>>('/api/v1/users') : Promise.resolve({ items: [], total: 0 }),
        canRoles ? apiRequest<ListResponse<Role>>('/api/v1/roles') : Promise.resolve({ items: [], total: 0 }),
        canRoles ? apiRequest<{ items: string[] }>('/api/v1/roles/permissions') : Promise.resolve({ items: [] }),
        canUsers ? apiRequest<ListResponse<APIToken>>('/api/v1/auth/tokens') : Promise.resolve({ items: [], total: 0 }),
      ]);
      setUsers(uRes.items ?? []);
      setRoles(rRes.items ?? []);
      setPermissions(pRes.items ?? []);
      setTokens(tRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load access control data');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const createUser = async () => {
    try {
      await apiRequest('/api/v1/users', {
        method: 'POST',
        body: {
          username: uName.trim(),
          password: uPass,
          role: uRole,
          must_change_password: uMustChange,
        },
      });
      toast.success(`Created user ${uName}`);
      setUserModal(false);
      setUName('');
      setUPass('');
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to create user');
    }
  };

  const toggleUserEnabled = async (u: User) => {
    try {
      await apiRequest(`/api/v1/users/${encodeURIComponent(u.id)}`, {
        method: 'PUT',
        body: { enabled: !u.enabled },
      });
      toast.success(`${u.username} ${u.enabled ? 'disabled' : 'enabled'}`);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update user');
    }
  };

  const deleteUser = async (u: User) => {
    if (!confirm(`Delete user "${u.username}"?`)) return;
    try {
      await apiRequest(`/api/v1/users/${encodeURIComponent(u.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${u.username}`);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete user');
    }
  };

  const createRole = async () => {
    try {
      await apiRequest('/api/v1/roles', {
        method: 'POST',
        body: { name: rName.trim(), description: rDesc.trim(), permissions: rPerms },
      });
      toast.success(`Created role ${rName}`);
      setRoleModal(false);
      setRName('');
      setRDesc('');
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to create role');
    }
  };

  const deleteRole = async (r: Role) => {
    if (!confirm(`Delete custom role "${r.name}"?`)) return;
    try {
      await apiRequest(`/api/v1/roles/${encodeURIComponent(r.id)}`, { method: 'DELETE' });
      toast.success(`Deleted role ${r.name}`);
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
          scope: tScope,
          expires_in_days: Number.isFinite(days) && days > 0 ? days : 0,
        },
      });
      setIssuedSecret({ name: res.token.name, scope: res.token.scope, plain: res.plain });
      setTokenModal(false);
      setTName('');
      toast.success(`Issued ${res.token.scope} token "${res.token.name}"`);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to issue token');
    }
  };

  const revokeToken = async (tok: APIToken) => {
    if (!confirm(`Revoke API token "${tok.name}"? Clients using it will immediately receive 401.`)) return;
    try {
      await apiRequest(`/api/v1/auth/tokens/${encodeURIComponent(tok.id)}`, { method: 'DELETE' });
      toast.success(`Revoked token ${tok.name}`);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to revoke token');
    }
  };

  const copyPlain = async (val: string) => {
    await navigator.clipboard.writeText(val);
    setCopied(true);
    setTimeout(() => setCopied(false), 1800);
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

  return (
    <div className="space-y-4">
      <PageHeader
        title="Users & Access Control (RBAC)"
        subtitle="Manage operator accounts, fine-grained role permissions, and least-privilege Admin / Sync bearer tokens"
        actions={
          <>
            {tab === 'users' && canUsers && (
              <Button variant="primary" onClick={() => setUserModal(true)}>
                <UserPlus className="w-3.5 h-3.5" /> New User
              </Button>
            )}
            {tab === 'roles' && canRoles && (
              <Button variant="primary" onClick={() => setRoleModal(true)}>
                <Plus className="w-3.5 h-3.5" /> New Role
              </Button>
            )}
            {tab === 'tokens' && canUsers && (
              <Button variant="primary" onClick={() => setTokenModal(true)}>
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
          { key: 'users', label: 'Users', icon: Users, count: users.length, visible: canUsers },
          { key: 'roles', label: 'Roles & Permissions', icon: Shield, count: roles.length, visible: canRoles },
          { key: 'tokens', label: 'API Tokens', icon: KeyRound, count: tokens.length, visible: canUsers },
          { key: 'account', label: 'My Account', icon: UserCog, visible: true },
        ]}
      />

      {issuedSecret && (
        <div className="rounded-md border border-[#FF9830]/40 bg-[#FF9830]/10 p-4 space-y-2">
          <div className="flex items-center justify-between gap-2">
            <div className="text-[13px] font-semibold text-amber-900 dark:text-[#FF9830]">
              Copy your new {issuedSecret.scope} token "{issuedSecret.name}" now — it will not be shown again
            </div>
            <Button size="sm" variant="ghost" onClick={() => setIssuedSecret(null)}>
              Dismiss
            </Button>
          </div>
          <div className="flex items-center gap-2">
            <code className="flex-1 rounded border border-slate-300 dark:border-gf-border bg-white dark:bg-[#0d0e12] px-3 py-1.5 text-[12px] break-all">
              {issuedSecret.plain}
            </code>
            <Button size="sm" variant="primary" onClick={() => void copyPlain(issuedSecret.plain)}>
              {copied ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
              {copied ? 'Copied' : 'Copy'}
            </Button>
          </div>
        </div>
      )}

      {tab === 'users' && canUsers && (
        <Panel title="Operator Accounts">
          {users.length === 0 ? (
            <EmptyState title="No users found" />
          ) : (
            <Table headers={['Username', 'Role', 'Status', 'Created', 'Actions']}>
              {users.map((u) => (
                <tr key={u.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                  <td className="py-2.5 px-3 font-medium text-slate-900 dark:text-[#f0f2f5] mono">
                    {u.username}
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone={u.role === 'admin' ? 'amber' : 'blue'}>{u.role}</Badge>
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone={u.enabled ? 'green' : 'red'}>
                      {u.enabled ? 'enabled' : 'disabled'}
                    </Badge>
                  </td>
                  <td className="py-2.5 px-3 text-slate-500 dark:text-[#8e95a5]">
                    {formatRelativeTime(u.created_at)}
                  </td>
                  <td className="py-2.5 px-3 flex items-center gap-2">
                    <Button size="sm" onClick={() => void toggleUserEnabled(u)}>
                      {u.enabled ? 'Disable' : 'Enable'}
                    </Button>
                    <Button size="sm" variant="danger" onClick={() => void deleteUser(u)}>
                      <Trash2 className="w-3.5 h-3.5" />
                    </Button>
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Panel>
      )}

      {tab === 'roles' && canRoles && (
        <Panel title="RBAC Roles & Permissions">
          <Table headers={['Role', 'Type', 'Permissions', 'Actions']}>
            {roles.map((r) => (
              <tr key={r.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2.5 px-3">
                  <div className="font-medium text-slate-900 dark:text-[#f0f2f5] flex items-center gap-1.5">
                    <Shield className="w-3.5 h-3.5 text-[#FF9830]" />
                    {r.name}
                  </div>
                  {r.description && (
                    <div className="text-[11px] text-slate-500 dark:text-[#8e95a5]">{r.description}</div>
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
                  {!r.is_system && (
                    <Button size="sm" variant="danger" onClick={() => void deleteRole(r)}>
                      <Trash2 className="w-3.5 h-3.5" />
                    </Button>
                  )}
                </td>
              </tr>
            ))}
          </Table>
        </Panel>
      )}

      {tab === 'tokens' && canUsers && (
        <Panel
          title="API & Sync Bearer Tokens"
          subtitle="Use scope=sync tokens in velda-sync (VELDA_SYNC_TOKEN) on the dedicated Sync port, or scope=admin for CI/CD automation"
        >
          {tokens.length === 0 ? (
            <EmptyState
              title="No DB-issued tokens yet"
              description="Click 'Issue Token' to mint a revocable sync or admin bearer token."
            />
          ) : (
            <Table headers={['Name', 'Scope', 'Prefix', 'Created By', 'Expires', 'Last Used', 'Actions']}>
              {tokens.map((tok) => (
                <tr key={tok.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                  <td className="py-2.5 px-3 font-medium text-slate-900 dark:text-[#f0f2f5]">{tok.name}</td>
                  <td className="py-2.5 px-3">
                    <Badge tone={tok.scope === 'sync' ? 'green' : 'amber'}>{tok.scope}</Badge>
                  </td>
                  <td className="py-2.5 px-3 mono text-[12px]">{tok.prefix}…</td>
                  <td className="py-2.5 px-3 mono text-[12px]">{tok.created_by}</td>
                  <td className="py-2.5 px-3 text-slate-500 dark:text-[#8e95a5]">
                    {tok.expires_at ? new Date(tok.expires_at).toLocaleDateString() : 'Never'}
                  </td>
                  <td className="py-2.5 px-3 text-slate-500 dark:text-[#8e95a5]">
                    {formatRelativeTime(tok.last_used_at)}
                  </td>
                  <td className="py-2.5 px-3">
                    <Button size="sm" variant="danger" onClick={() => void revokeToken(tok)}>
                      <Trash2 className="w-3.5 h-3.5" /> Revoke
                    </Button>
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Panel>
      )}

      {tab === 'account' && (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
          <Panel title="Current Principal" subtitle="Your active session identity and effective RBAC permissions">
            <div className="space-y-3 text-[12.5px]">
              <div className="flex items-center justify-between py-1.5 border-b border-slate-100 dark:border-[#23272e]">
                <span className="text-slate-500 dark:text-[#8e95a5]">Username</span>
                <span className="mono font-medium text-slate-900 dark:text-[#f0f2f5]">
                  {currentUser?.username}
                </span>
              </div>
              <div className="flex items-center justify-between py-1.5 border-b border-slate-100 dark:border-[#23272e]">
                <span className="text-slate-500 dark:text-[#8e95a5]">Role</span>
                <Badge tone="amber">{currentUser?.role}</Badge>
              </div>
              <div className="flex items-center justify-between py-1.5 border-b border-slate-100 dark:border-[#23272e]">
                <span className="text-slate-500 dark:text-[#8e95a5]">Auth Method</span>
                <span className="mono">{currentUser?.auth_type}</span>
              </div>
              <div>
                <div className="text-[11.5px] text-slate-500 dark:text-[#8e95a5] mb-1.5">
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
              <Field label="Current Password">
                <Input
                  type="password"
                  value={curPw}
                  onChange={(e) => setCurPw(e.target.value)}
                  required
                />
              </Field>
              <Field label="New Password" hint="min 8 chars">
                <Input
                  type="password"
                  value={newPw}
                  onChange={(e) => setNewPw(e.target.value)}
                  required
                />
              </Field>
              <Field label="Confirm New Password">
                <Input
                  type="password"
                  value={confirmPw}
                  onChange={(e) => setConfirmPw(e.target.value)}
                  required
                />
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

      <Modal open={userModal} title="Create User" onClose={() => setUserModal(false)} width="max-w-md">
        <div className="space-y-3.5">
          <Field label="Username">
            <Input value={uName} onChange={(e) => setUName(e.target.value)} placeholder="operator-1" />
          </Field>
          <Field label="Initial Password" hint="min 8 chars">
            <Input type="password" value={uPass} onChange={(e) => setUPass(e.target.value)} />
          </Field>
          <Field label="Role">
            <Select value={uRole} onChange={(e) => setURole(e.target.value)}>
              {roles.map((r) => (
                <option key={r.name} value={r.name}>
                  {r.name}
                </option>
              ))}
            </Select>
          </Field>
          <label className="flex items-center gap-2 text-[12px]">
            <input
              type="checkbox"
              checked={uMustChange}
              onChange={(e) => setUMustChange(e.target.checked)}
            />
            <span>Force password change on first login</span>
          </label>
          <div className="flex justify-end gap-2 pt-2">
            <Button onClick={() => setUserModal(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void createUser()}>
              Create User
            </Button>
          </div>
        </div>
      </Modal>

      <Modal open={roleModal} title="Create Custom Role" onClose={() => setRoleModal(false)}>
        <div className="space-y-3.5">
          <Field label="Role Name">
            <Input value={rName} onChange={(e) => setRName(e.target.value)} placeholder="release-auditor" />
          </Field>
          <Field label="Description">
            <Input value={rDesc} onChange={(e) => setRDesc(e.target.value)} />
          </Field>
          <Field label="Permissions">
            <div className="grid grid-cols-2 sm:grid-cols-3 gap-2 pt-1">
              {permissions.map((p) => (
                <label
                  key={p}
                  className="flex items-center gap-2 px-2.5 py-1.5 rounded border border-slate-200 dark:border-gf-border text-[12px] cursor-pointer"
                >
                  <input
                    type="checkbox"
                    checked={rPerms.includes(p)}
                    onChange={() => togglePerm(p)}
                  />
                  <span className="mono">{p}</span>
                </label>
              ))}
            </div>
          </Field>
          <div className="flex justify-end gap-2 pt-2">
            <Button onClick={() => setRoleModal(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void createRole()}>
              Create Role
            </Button>
          </div>
        </div>
      </Modal>

      <Modal open={tokenModal} title="Issue API / Sync Token" onClose={() => setTokenModal(false)} width="max-w-md">
        <div className="space-y-3.5">
          <Field label="Token Name">
            <Input value={tName} onChange={(e) => setTName(e.target.value)} placeholder="velda-gw-prod-1" />
          </Field>
          <Field label="Scope">
            <Select value={tScope} onChange={(e) => setTScope(e.target.value as 'sync' | 'admin')}>
              <option value="sync">sync (velda-sync snapshot port only)</option>
              <option value="admin">admin (full Control Plane Admin API)</option>
            </Select>
          </Field>
          <Field label="Expires In (Days)" hint="0 = never expires">
            <Input type="number" min={0} value={tDays} onChange={(e) => setTDays(e.target.value)} />
          </Field>
          <div className="flex justify-end gap-2 pt-2">
            <Button onClick={() => setTokenModal(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void issueToken()}>
              Issue Token
            </Button>
          </div>
        </div>
      </Modal>
    </div>
  );
}
