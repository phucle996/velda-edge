import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Plus, Trash2, Shield, UserPlus } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { ListResponse, Role, User } from '../../api/types';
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
  Table,
} from '../../components/ui';

export function AccessPage() {
  const [tab, setTab] = useState<'users' | 'roles'>('users');
  const [users, setUsers] = useState<User[]>([]);
  const [roles, setRoles] = useState<Role[]>([]);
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

  const load = async () => {
    try {
      const [uRes, rRes, pRes] = await Promise.all([
        apiRequest<ListResponse<User>>('/api/v1/users'),
        apiRequest<ListResponse<Role>>('/api/v1/roles'),
        apiRequest<{ items: string[] }>('/api/v1/roles/permissions'),
      ]);
      setUsers(uRes.items ?? []);
      setRoles(rRes.items ?? []);
      setPermissions(pRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load RBAC');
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

  const togglePerm = (p: string) => {
    setRPerms((prev) => (prev.includes(p) ? prev.filter((x) => x !== p) : [...prev, p]));
  };

  return (
    <div className="space-y-4">
      <PageHeader
        title="Users & RBAC"
        subtitle="Manage operator accounts, roles, and granular permissions for Draft editing, PR review, and Release rollbacks"
        actions={
          <div className="flex items-center gap-2">
            <Button variant={tab === 'users' ? 'primary' : 'secondary'} onClick={() => setTab('users')}>
              Users ({users.length})
            </Button>
            <Button variant={tab === 'roles' ? 'primary' : 'secondary'} onClick={() => setTab('roles')}>
              Roles ({roles.length})
            </Button>
            {tab === 'users' ? (
              <Button variant="amber" onClick={() => setUserModal(true)}>
                <UserPlus className="w-3.5 h-3.5" /> New User
              </Button>
            ) : (
              <Button variant="amber" onClick={() => setRoleModal(true)}>
                <Plus className="w-3.5 h-3.5" /> New Role
              </Button>
            )}
          </div>
        }
      />

      {tab === 'users' ? (
        <Panel title="Accounts">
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
      ) : (
        <Panel title="RBAC Roles">
          <Table headers={['Role', 'Type', 'Permissions', 'Actions']}>
            {roles.map((r) => (
              <tr key={r.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2.5 px-3">
                  <div className="font-medium text-slate-900 dark:text-[#f0f2f5] flex items-center gap-1.5">
                    <Shield className="w-3.5 h-3.5 text-velda-400" />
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
    </div>
  );
}
