export class ApiError extends Error {
  status: number;
  code: string;
  details?: unknown;

  constructor(status: number, code: string, message: string, details?: unknown) {
    super(message);
    this.status = status;
    this.code = code;
    this.details = details;
  }
}

export interface RequestOptions {
  method?: string;
  body?: unknown;
  headers?: Record<string, string>;
  etag?: string;
}

const SESSION_REFRESH_THRESHOLD_SECS = 900;
let refreshInFlight: Promise<void> | null = null;

function isAuthBootstrapPath(path: string): boolean {
  return (
    path.startsWith('/api/v1/auth/login') ||
    path === '/api/v1/auth/me' ||
    path.startsWith('/api/v1/auth/logout')
  );
}

function triggerSessionRefresh(): void {
  if (refreshInFlight) return;
  refreshInFlight = fetch('/api/v1/auth/refresh', {
    method: 'POST',
    credentials: 'include',
    headers: { Accept: 'application/json' },
  })
    .then((res) => {
      if (res.status === 401) {
        window.dispatchEvent(new Event('velda:unauthorized'));
      }
    })
    .catch(() => {})
    .finally(() => {
      refreshInFlight = null;
    });
}

function maybeRefreshSession(path: string, res: Response): void {
  if (path.startsWith('/api/v1/auth/refresh') || path.startsWith('/api/v1/auth/logout')) return;
  const raw = res.headers.get('X-Session-Expires-In');
  if (!raw) return;
  const remainingSecs = Number(raw);
  if (Number.isFinite(remainingSecs) && remainingSecs > 0 && remainingSecs <= SESSION_REFRESH_THRESHOLD_SECS) {
    triggerSessionRefresh();
  }
}

export async function apiRequest<T = unknown>(path: string, opts: RequestOptions = {}): Promise<T> {
  const headers: Record<string, string> = {
    Accept: 'application/json',
    ...opts.headers,
  };
  let body: BodyInit | undefined;
  if (opts.body !== undefined) {
    headers['Content-Type'] = 'application/json';
    body = JSON.stringify(opts.body);
  }
  if (opts.etag) {
    headers['If-Match'] = opts.etag;
  }

  const res = await fetch(path, {
    method: opts.method ?? 'GET',
    credentials: 'include',
    headers,
    body,
  });

  if (res.status === 204) {
    maybeRefreshSession(path, res);
    return undefined as T;
  }

  const text = await res.text();
  let parsed: Record<string, unknown> | null = null;
  if (text) {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = null;
    }
  }

  if (!res.ok) {
    if (res.status === 401 && !isAuthBootstrapPath(path)) {
      window.dispatchEvent(new Event('velda:unauthorized'));
    }
    const nestedErr =
      parsed?.error && typeof parsed.error === 'object'
        ? (parsed.error as Record<string, unknown>)
        : null;
    const code =
      typeof nestedErr?.code === 'string'
        ? nestedErr.code
        : typeof parsed?.error === 'string'
          ? parsed.error
          : typeof parsed?.code === 'string'
            ? parsed.code
            : `http_${res.status}`;
    const msg =
      typeof nestedErr?.message === 'string'
        ? nestedErr.message
        : typeof parsed?.message === 'string'
          ? parsed.message
          : typeof parsed?.error === 'string'
            ? parsed.error
            : text || `Request failed (${res.status})`;
    throw new ApiError(res.status, code, msg, nestedErr?.details ?? parsed?.details);
  }

  maybeRefreshSession(path, res);
  return (parsed as T) ?? (undefined as T);
}

export function formatRelativeTime(iso?: string | null): string {
  if (!iso) return '—';
  const ts = new Date(iso).getTime();
  if (Number.isNaN(ts)) return iso;
  const diff = Math.floor((Date.now() - ts) / 1000);
  if (diff < 5) return 'just now';
  if (diff < 60) return `${diff}s ago`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return `${Math.floor(diff / 86400)}d ago`;
}

export function shortHash(hash?: string | null, len = 12): string {
  if (!hash) return '—';
  return hash.length > len ? `${hash.slice(0, len)}…` : hash;
}

export async function copyToClipboard(text: string): Promise<boolean> {
  if (window.isSecureContext && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
    }
  }
  const el = document.createElement('textarea');
  el.value = text;
  el.setAttribute('readonly', '');
  el.style.position = 'fixed';
  el.style.left = '-9999px';
  el.style.top = '0';
  document.body.appendChild(el);
  el.focus();
  el.select();
  let ok = false;
  try {
    ok = document.execCommand('copy');
  } catch {
    ok = false;
  } finally {
    document.body.removeChild(el);
  }
  return ok;
}
