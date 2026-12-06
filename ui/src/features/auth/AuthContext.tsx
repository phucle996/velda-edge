import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { apiRequest } from '../../api/client';
import type { Actor } from '../../api/types';

interface AuthContextValue {
  user: Actor | null;
  loading: boolean;
  login: (username: string, password: string) => Promise<Actor>;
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
  }, []);

  const login = async (username: string, password: string) => {
    const res = await apiRequest<{ user: Actor }>('/api/v1/auth/login', {
      method: 'POST',
      body: { username, password },
    });
    setUser(res.user);
    return res.user;
  };

  const logout = async () => {
    try {
      await apiRequest('/api/v1/auth/logout', { method: 'POST' });
    } catch {
      // Clear local session regardless.
    }
    setUser(null);
  };

  const can = (perm: string) => {
    if (!user) return false;
    if (user.role === 'admin' || user.auth_type === 'admin_token') return true;
    return user.permissions.includes('*') || user.permissions.includes(perm);
  };

  return (
    <AuthContext.Provider value={{ user, loading, login, logout, refresh, can }}>
      {children}
    </AuthContext.Provider>
  );
}

export function useAuth() {
  const ctx = useContext(AuthContext);
  if (!ctx) throw new Error('useAuth must be used inside AuthProvider');
  return ctx;
}
