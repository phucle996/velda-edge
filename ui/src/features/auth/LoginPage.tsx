import { useState, type FormEvent } from 'react';
import { toast } from 'sonner';
import { Lock } from 'lucide-react';
import { useAuth } from './AuthContext';
import { Button, Field, Input } from '../../components/ui';

export function LoginPage() {
  const { login } = useAuth();
  const [username, setUsername] = useState('admin');
  const [password, setPassword] = useState('');
  const [submitting, setSubmitting] = useState(false);

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setSubmitting(true);
    try {
      await login(username, password);
      toast.success('Signed in to Velda Edge Control Plane');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Sign-in failed');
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
            <h1 className="text-base font-semibold text-[#f0f2f5]">Velda Edge</h1>
            <p className="text-[11.5px] text-[#8e95a5]">Control Plane &amp; Sync Governance</p>
          </div>
        </div>

        <form onSubmit={handleSubmit} className="space-y-4">
          <Field label="Username">
            <Input
              autoFocus
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              placeholder="admin"
              required
            />
          </Field>
          <Field label="Password">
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
            <span>{submitting ? 'Signing in…' : 'Sign In'}</span>
          </Button>
        </form>
      </div>
    </div>
  );
}
