import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { apiRequest } from '../../api/client';
import type { Actor } from '../../api/types';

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

const LEGACY_ALIASES: Record<string, string[]> = {
  'listeners:read': ['config:read'],
  'listeners:write': ['config:write'],
  'upstreams:read': ['config:read'],
  'upstreams:write': ['config:write'],
  'routes:read': ['config:read'],
  'routes:write': ['config:write'],
  'plugins:read': ['config:read'],
  'plugins:write': ['config:write'],
  'etp:read': ['config:read'],
  'etp:write': ['config:write'],
  'tls:read': ['config:read'],
  'tls:write': ['config:write'],
  'config:export': ['config:read'],
  'config:validate': ['config:read'],
  'config:import': ['config:write'],
  'changes:read': ['config:read'],
  'changes:commit': ['change:create'],
  'changes:pr:create': ['change:create'],
  'changes:pr:comment': ['config:read', 'change:create', 'change:review'],
  'changes:pr:review': ['change:review'],
  'changes:pr:merge': ['change:merge'],
  'releases:read': ['release:read'],
  'releases:rollback': ['release:rollback'],
  'observability:metrics:read': ['obs:read'],
  'observability:logs:read': ['obs:read'],
  'observability:traces:read': ['obs:read'],
  'observability:connections:read': ['obs:read'],
  'observability:connections:write': ['obs:write'],
  'users:read': ['users:manage'],
  'users:create': ['users:write', 'users:manage'],
  'users:update': ['users:write', 'users:manage'],
  'users:delete': ['users:write', 'users:manage'],
  'roles:read': ['roles:manage'],
  'roles:create': ['roles:write', 'roles:manage'],
  'roles:update': ['roles:write', 'roles:manage'],
  'roles:delete': ['roles:write', 'roles:manage'],
  'tokens:create': ['tokens:write', 'users:manage'],
  'tokens:delete': ['tokens:write', 'users:manage'],
  'oidc:read': ['roles:manage', 'users:manage'],
  'oidc:write': ['roles:manage', 'users:manage'],
};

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
      // Clear local session regardless.
    }
    setUser(null);
  };

  const can = (perm: string) => {
    if (!user) return false;
    if (user.role === 'admin' || user.auth_type === 'admin_token') return true;
    if (user.permissions.includes('*') || user.permissions.includes(perm)) return true;
    const aliases = LEGACY_ALIASES[perm];
    return aliases ? aliases.some((a) => user.permissions.includes(a)) : false;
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
