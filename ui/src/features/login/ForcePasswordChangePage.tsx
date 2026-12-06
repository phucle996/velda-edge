import { useState, type FormEvent } from 'react';
import { toast } from 'sonner';
import { KeyRound } from 'lucide-react';
import { apiRequest } from '../../api/client';
import { useAuth } from '../../auth/AuthContext';
import { Button, Field, Input } from '../../components/ui';

export function ForcePasswordChangePage() {
  const { user, refresh, logout } = useAuth();
  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [confirm, setConfirm] = useState('');
  const [saving, setSaving] = useState(false);

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (newPassword.length < 8) {
      toast.error('New password must be at least 8 characters');
      return;
    }
    if (newPassword !== confirm) {
      toast.error('Password confirmation does not match');
      return;
    }
    setSaving(true);
    try {
      await apiRequest('/api/v1/auth/change-password', {
        method: 'POST',
        body: { current_password: currentPassword, new_password: newPassword },
      });
      toast.success('Password updated');
      await refresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update password');
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="min-h-full flex items-center justify-center bg-[#111217] px-4">
      <div className="w-full max-w-md rounded-md border border-gf-border bg-gf-panel p-6 shadow-2xl">
        <div className="flex items-center gap-2.5 mb-2">
          <KeyRound className="w-5 h-5 text-ember-400" />
          <h1 className="text-base font-semibold text-[#f0f2f5]">Password Change Required</h1>
        </div>
        <p className="text-[12px] text-[#8e95a5] mb-4">
          Account <span className="mono text-[#f0f2f5]">{user?.username}</span> must set a new
          password before accessing the Control Plane.
        </p>

        <form onSubmit={handleSubmit} className="space-y-3.5">
          <Field label="Current Password">
            <Input
              type="password"
              value={currentPassword}
              onChange={(e) => setCurrentPassword(e.target.value)}
              required
            />
          </Field>
          <Field label="New Password" hint="min 8 chars">
            <Input
              type="password"
              value={newPassword}
              onChange={(e) => setNewPassword(e.target.value)}
              required
            />
          </Field>
          <Field label="Confirm New Password">
            <Input
              type="password"
              value={confirm}
              onChange={(e) => setConfirm(e.target.value)}
              required
            />
          </Field>

          <div className="flex items-center justify-between pt-2">
            <Button type="button" variant="ghost" onClick={() => void logout()}>
              Sign out
            </Button>
            <Button type="submit" variant="primary" disabled={saving}>
              {saving ? 'Updating…' : 'Update Password'}
            </Button>
          </div>
        </form>
      </div>
    </div>
  );
}
