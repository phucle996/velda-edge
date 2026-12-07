import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { apiRequest } from '../api/client';
import type { Actor } from '../api/types';

export interface LoginResult {
  user?: Actor;
  mfa_required?: boolean;
  mfa_token?: string;
}

interface AuthContextValue {
  user: Actor | null;
  loading: boolean;
  login: (username: string, password: string) => Promise<LoginResult>;
  verifyMfa: (mfaToken: string, code: string) => Promise<Actor>;
  logout: () => Promise<void>;
  refresh: () => Promise<void>;
  can: (perm: string) => boolean;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
  const [user, setUser] = useState<Actor | null>(null);
  const [loading, setLoading] = useState(true);

  const refresh = async () => {
    try {
      const res = await apiRequest<{ user: Actor }>('/api/v1/auth/me');
      setUser(res.user);
    } catch {
      setUser(null);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void refresh();
    const onUnauthorized = () => setUser(null);
    window.addEventListener('velda:unauthorized', onUnauthorized);
    return () => window.removeEventListener('velda:unauthorized', onUnauthorized);
  }, []);

  const login = async (username: string, password: string): Promise<LoginResult> => {
    const res = await apiRequest<LoginResult>('/api/v1/auth/login', {
      method: 'POST',
      body: { username, password },
    });
    if (res.user) {
      setUser(res.user);
    }
    return res;
  };

  const verifyMfa = async (mfaToken: string, code: string): Promise<Actor> => {
    const res = await apiRequest<{ user: Actor }>('/api/v1/auth/login/mfa', {
      method: 'POST',
      body: { mfa_token: mfaToken, code },
    });
    setUser(res.user);
    return res.user;
  };

  const logout = async () => {
    try {
      await apiRequest('/api/v1/auth/logout', { method: 'POST' });
    } catch {
    }
    setUser(null);
  };

  const can = (perm: string) => {
    if (!user) return false;
    if (user.role === 'admin' || user.auth_type === 'admin_token') return true;
    return user.permissions.includes('*') || user.permissions.includes(perm);
  };

  return (
    <AuthContext.Provider value={{ user, loading, login, verifyMfa, logout, refresh, can }}>
      {children}
    </AuthContext.Provider>
  );
}

export function useAuth() {
  const ctx = useContext(AuthContext);
  if (!ctx) throw new Error('useAuth must be used inside AuthProvider');
  return ctx;
}
