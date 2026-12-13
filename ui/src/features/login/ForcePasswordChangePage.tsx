import { useState, type FormEvent } from 'react';
import { toast } from 'sonner';
import { Eye, EyeOff, KeyRound } from 'lucide-react';
import { apiRequest } from '../../api/client';
import { useAuth } from '../../auth/AuthContext';
import { Button, Field, Input } from '../../components/ui';

export function ForcePasswordChangePage() {
  const { user, refresh, logout } = useAuth();
  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [confirm, setConfirm] = useState('');
  const [showPw, setShowPw] = useState(false);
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
    <div className="min-h-full flex items-center justify-center bg-[#F3F5F9] dark:bg-[#0B0D12] px-4">
      <div className="w-full max-w-md rounded-xl border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#14161B] overflow-hidden shadow-2xl">
        <div
          className="h-[3px] w-full"
          style={{
            backgroundImage: 'linear-gradient(to right, var(--velda-rail-from), var(--velda-rail-to))',
          }}
        />
        <div className="p-6">
          <div className="flex items-center gap-2.5 mb-2">
            <KeyRound className="w-5 h-5 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]" />
            <h1 className="text-base font-semibold text-[#24292E] dark:text-[#F0F2F5]">
              Password Change Required
            </h1>
          </div>
          <p className="text-[12px] text-slate-500 dark:text-[#8E95A5] mb-4">
            Account <span className="mono text-[#24292E] dark:text-[#F0F2F5]">{user?.username}</span> must set a new
            password before accessing the Control Plane.
          </p>

        <form onSubmit={handleSubmit} className="space-y-3.5">
          <Field label="Current Password">
            <Input
              type={showPw ? 'text' : 'password'}
              value={currentPassword}
              onChange={(e) => setCurrentPassword(e.target.value)}
              required
            />
          </Field>
          <Field label="New Password" hint="min 8 chars">
            <Input
              type={showPw ? 'text' : 'password'}
              value={newPassword}
              onChange={(e) => setNewPassword(e.target.value)}
              required
            />
          </Field>
          <Field label="Confirm New Password">
            <Input
              type={showPw ? 'text' : 'password'}
              value={confirm}
              onChange={(e) => setConfirm(e.target.value)}
              required
            />
          </Field>
          <div className="flex justify-end">
            <button
              type="button"
              onClick={() => setShowPw((v) => !v)}
              className="inline-flex items-center gap-1 text-[11.5px] text-slate-500 hover:text-[#24292E] dark:text-[#8E95A5] dark:hover:text-[#F0F2F5] cursor-pointer"
            >
              {showPw ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
              {showPw ? 'Hide passwords' : 'Show passwords'}
            </button>
          </div>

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
    </div>
  );
}
