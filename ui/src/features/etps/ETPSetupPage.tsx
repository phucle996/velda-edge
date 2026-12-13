import { useEffect, useMemo, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  ArrowLeft,
  Code2,
  Copy,
  Layers,
  Plus,
  Shield,
  Sliders,
  Trash2,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { ETP, EtpSecurityMode, ListResponse, User } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { JsonEditor } from '../../components/JsonEditor';
import {
  Badge,
  Button,
  CommitButton,
  ConfirmDialog,
  Field,
  Input,
  Modal,
  Panel,
  Select,
  Switch,
  TabBar,
  Textarea,
} from '../../components/ui';
import {
  DEFAULT_ETP_POOL,
  findEtpProvider,
  type EtpFieldSpec,
  type EtpProviderSpec,
} from './catalog';

type SetupTab = 'settings' | 'pool' | 'security' | 'json';

interface PoolFormState {
  prewarm: number;
  connect_timeout_ms: number;
  idle_timeout_ms: number;
}

type EtpTlsVersion = 'auto' | '1.2' | '1.3';

interface TlsFormState {
  tls_version: EtpTlsVersion;
  server_name: string;
  pinned_cert_sha256: string;
  insecure_skip_verify: boolean;
  ca_cert_pem: string;
  client_cert_pem: string;
  client_key_pem: string;
}

const DEFAULT_TLS_FORM: TlsFormState = {
  tls_version: 'auto',
  server_name: '',
  pinned_cert_sha256: '',
  insecure_skip_verify: false,
  ca_cert_pem: '',
  client_cert_pem: '',
  client_key_pem: '',
};

const SECURITY_OPTIONS: Record<EtpSecurityMode, string> = {
  plain: 'plain — Cleartext TCP/UDP',
  tls: 'tls — TLS with server verification',
  mtls: 'mtls — Mutual TLS client certificate',
  start_tls: 'start_tls — Protocol-level STARTTLS upgrade',
};

function normalizeTlsVersion(raw: unknown): EtpTlsVersion {
  if (raw === '1.2' || raw === '1.3' || raw === 'auto') return raw;
  return 'auto';
}

function hydrateSettingsForKind(kind: string, raw?: Record<string, unknown>): Record<string, unknown> {
  const next: Record<string, unknown> = { ...(raw ?? {}) };
  if (kind === 'vault') {
    const authObj = next.auth && typeof next.auth === 'object' ? (next.auth as Record<string, unknown>) : null;
    if (authObj) {
      const authType = String(authObj.type ?? '').toLowerCase();
      if (authType === 'token') {
        next._auth_mode = 'token';
        if (typeof authObj.token === 'string') next.token = authObj.token;
      } else if (authType === 'app_role' || authType === 'approle') {
        next._auth_mode = 'approle';
        if (typeof authObj.role_id === 'string') next.role_id = authObj.role_id;
        if (typeof authObj.secret_id === 'string') next.secret_id = authObj.secret_id;
        if (typeof authObj.auth_mount === 'string') next.auth_mount = authObj.auth_mount;
      } else {
        next._auth_mode = 'none';
      }
      delete next.auth;
    } else if (typeof next.token === 'string' && next.token.trim()) {
      next._auth_mode = 'token';
    } else if (typeof next.role_id === 'string' && next.role_id.trim()) {
      next._auth_mode = 'approle';
    } else {
      next._auth_mode = 'none';
    }
  } else if (kind === 'gcp_memorystore') {
    if (typeof next.iam_token_endpoint === 'string' && next.iam_token_endpoint.trim()) {
      next._iam_mode = 'token_endpoint';
    } else {
      next._iam_mode = 'service_account';
    }
  }
  return next;
}

function numOr(raw: unknown, fallback: number): number {
  const n = typeof raw === 'number' ? raw : Number(raw);
  return Number.isFinite(n) ? n : fallback;
}

function hydratePool(raw?: Record<string, unknown>): PoolFormState {
  if (!raw) return { ...DEFAULT_ETP_POOL };
  return {
    prewarm: numOr(raw.prewarm, DEFAULT_ETP_POOL.prewarm),
    connect_timeout_ms: numOr(raw.connect_timeout_ms, DEFAULT_ETP_POOL.connect_timeout_ms),
    idle_timeout_ms: numOr(raw.idle_timeout_ms, DEFAULT_ETP_POOL.idle_timeout_ms),
  };
}

function hydrateTls(raw?: Record<string, unknown> | null): TlsFormState {
  if (!raw) return { ...DEFAULT_TLS_FORM };
  return {
    tls_version: normalizeTlsVersion(raw.tls_version),
    server_name: typeof raw.server_name === 'string' ? raw.server_name : '',
    pinned_cert_sha256: typeof raw.pinned_cert_sha256 === 'string' ? raw.pinned_cert_sha256 : '',
    insecure_skip_verify: Boolean(raw.insecure_skip_verify),
    ca_cert_pem: typeof raw.ca_cert_pem === 'string' ? raw.ca_cert_pem : '',
    client_cert_pem: typeof raw.client_cert_pem === 'string' ? raw.client_cert_pem : '',
    client_key_pem: typeof raw.client_key_pem === 'string' ? raw.client_key_pem : '',
  };
}

function buildTlsPayload(security: EtpSecurityMode, tls: TlsFormState): Record<string, unknown> | null {
  if (security === 'plain') return null;
  const out: Record<string, unknown> = {
    tls_version: tls.tls_version,
    insecure_skip_verify: tls.insecure_skip_verify,
  };
  if (tls.server_name.trim()) out.server_name = tls.server_name.trim();
  if (tls.pinned_cert_sha256.trim()) out.pinned_cert_sha256 = tls.pinned_cert_sha256.trim();
  if (tls.ca_cert_pem.trim()) out.ca_cert_pem = tls.ca_cert_pem.trim();
  if (security === 'mtls') {
    if (tls.client_cert_pem.trim()) out.client_cert_pem = tls.client_cert_pem.trim();
    if (tls.client_key_pem.trim()) out.client_key_pem = tls.client_key_pem.trim();
  }
  return out;
}

function cleanSettingsForPayload(
  spec: EtpProviderSpec,
  rawSettings: Record<string, unknown>,
): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  const knownKeys = new Set(spec.fields.map((f) => f.key));

  for (const field of spec.fields) {
    if (field.uiOnly) continue;
    if (field.showWhen && String(rawSettings[field.showWhen.key] ?? '') !== field.showWhen.equals) {
      continue;
    }
    const v = rawSettings[field.key];
    if (v === undefined || v === null) continue;
    if (field.type === 'text' || field.type === 'password' || field.type === 'textarea' || field.type === 'select') {
      const s = String(v).trim();
      if (s !== '') out[field.key] = s;
    } else if (field.type === 'number') {
      if (v !== '' && Number.isFinite(Number(v))) out[field.key] = Number(v);
    } else if (field.type === 'boolean') {
      out[field.key] = Boolean(v);
    } else if (field.type === 'string_list') {
      const arr = Array.isArray(v)
        ? v.map((x) => String(x).trim()).filter(Boolean)
        : String(v)
            .split(',')
            .map((x) => x.trim())
            .filter(Boolean);
      if (arr.length > 0) out[field.key] = arr;
    } else if (field.type === 'headers_map') {
      if (v && typeof v === 'object' && !Array.isArray(v)) {
        const cleaned: Record<string, string> = {};
        for (const [hk, hv] of Object.entries(v as Record<string, unknown>)) {
          if (hk.trim()) cleaned[hk.trim()] = String(hv ?? '');
        }
        if (Object.keys(cleaned).length > 0) out[field.key] = cleaned;
      }
    }
  }

  for (const [k, v] of Object.entries(rawSettings)) {
    if (!knownKeys.has(k) && !k.startsWith('_') && v !== undefined && v !== null) {
      out[k] = v;
    }
  }
  return out;
}

function HeadersMapEditor({
  value,
  onChange,
}: {
  value: Record<string, string>;
  onChange: (next: Record<string, string>) => void;
}) {
  const entries = Object.entries(value);
  const updateAt = (idx: number, nextK: string, nextV: string) => {
    const next: Record<string, string> = {};
    entries.forEach(([k, v], i) => {
      const key = i === idx ? nextK : k;
      const val = i === idx ? nextV : v;
      next[key] = val;
    });
    onChange(next);
  };
  const removeAt = (idx: number) => {
    const next: Record<string, string> = {};
    entries.forEach(([k, v], i) => {
      if (i !== idx) next[k] = v;
    });
    onChange(next);
  };
  const addRow = () => {
    let idx = entries.length + 1;
    let key = `X-Custom-${idx}`;
    while (Object.prototype.hasOwnProperty.call(value, key)) {
      idx++;
      key = `X-Custom-${idx}`;
    }
    onChange({ ...value, [key]: '' });
  };

  return (
    <div className="space-y-2">
      {entries.length === 0 ? (
        <div className="text-xs text-slate-400 dark:text-[#6E7687]">No custom headers configured.</div>
      ) : (
        entries.map(([k, v], idx) => (
          <div key={idx} className="grid grid-cols-[1fr_1fr_auto] gap-2 items-center">
            <Input
              className="mono text-xs"
              value={k}
              onChange={(e) => updateAt(idx, e.target.value, v)}
              placeholder="Header name"
            />
            <Input
              className="mono text-xs"
              value={v}
              onChange={(e) => updateAt(idx, k, e.target.value)}
              placeholder="Header value"
            />
            <Button size="sm" variant="ghost" onClick={() => removeAt(idx)}>
              <Trash2 className="w-3.5 h-3.5 text-rose-500" />
            </Button>
          </div>
        ))
      )}
      <Button size="sm" variant="secondary" onClick={addRow}>
        <Plus className="w-3 h-3" /> Add Header
      </Button>
    </div>
  );
}

export function ETPSetupPage() {
  const { kind: kindParam, id: idParam } = useParams<{ kind?: string; id?: string }>();
  const navigate = useNavigate();
  const { user, can } = useAuth();
  const canWrite = can('etp:write');
  const canCommit = can('changes:commit');
  const canReadUsers = can('users:read');

  const [loading, setLoading] = useState(Boolean(idParam));
  const [editing, setEditing] = useState<ETP | null>(null);
  const [tab, setTab] = useState<SetupTab>('settings');
  const [saving, setSaving] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [visibleUsers, setVisibleUsers] = useState<User[]>([]);
  const [ownerId, setOwnerId] = useState('');
  const [createdCreds, setCreatedCreds] = useState<{
    id: string;
    connection_key: string;
    connection_secret: string;
  } | null>(null);

  const [id, setId] = useState('');
  const [kind, setKind] = useState(kindParam ?? 'redis');
  const [security, setSecurity] = useState<EtpSecurityMode>('plain');
  const [settings, setSettings] = useState<Record<string, unknown>>({});
  const [pool, setPool] = useState<PoolFormState>({ ...DEFAULT_ETP_POOL });
  const [tls, setTls] = useState<TlsFormState>({ ...DEFAULT_TLS_FORM });
  const [rawJsonDraft, setRawJsonDraft] = useState('');

  const spec: EtpProviderSpec | undefined = useMemo(() => findEtpProvider(kind), [kind]);
  const allowedSecurity: EtpSecurityMode[] = useMemo(
    () => spec?.allowedSecurity ?? ['plain', 'tls', 'mtls'],
    [spec],
  );

  useEffect(() => {
    if (canReadUsers) {
      apiRequest<ListResponse<User>>('/api/v1/users')
        .then((res) => setVisibleUsers(res.items ?? []))
        .catch(() => {});
    }
  }, [canReadUsers]);

  const delegatableUsers = useMemo(
    () => visibleUsers.filter((u) => u.id === user?.id || u.manageable),
    [visibleUsers, user],
  );

  useEffect(() => {
    if (idParam) {
      setLoading(true);
      apiRequest<ListResponse<ETP>>('/api/v1/etps?limit=500')
        .then((res) => {
          const found = res.items.find((e) => e.id === idParam);
          if (!found) {
            toast.error(`ETP "${idParam}" not found`);
            navigate('/etps', { replace: true });
            return;
          }
          setEditing(found);
          setId(found.id);
          setKind(found.kind);
          setOwnerId(found.owner_id ?? '');
          setSecurity(found.security);
          setSettings(hydrateSettingsForKind(found.kind, found.settings));
          setPool(hydratePool(found.pool));
          setTls(hydrateTls(found.tls));
        })
        .catch((err) => {
          toast.error(err instanceof Error ? err.message : 'Failed to load ETP');
          navigate('/etps', { replace: true });
        })
        .finally(() => setLoading(false));
      return;
    }

    const foundSpec = findEtpProvider(kindParam ?? '');
    if (!foundSpec) {
      toast.error(`Unknown ETP kind "${kindParam}"`);
      navigate('/etps', { replace: true });
      return;
    }
    setEditing(null);
    setId(`${foundSpec.kind.replace(/_/g, '-')}-main`);
    setKind(foundSpec.kind);
    setOwnerId(user?.id ?? '');
    setSecurity(foundSpec.defaultSecurity);
    setSettings({ ...foundSpec.defaultSettings });
    setPool({ ...DEFAULT_ETP_POOL });
    setTls({ ...DEFAULT_TLS_FORM });
  }, [idParam, kindParam, navigate, user?.id]);

  const compiledPayload = useMemo(() => {
    const cleanedSettings = spec ? cleanSettingsForPayload(spec, settings) : settings;
    const prewarm = Number(pool.prewarm);
    const connTimeout = Number(pool.connect_timeout_ms);
    const idleTimeout = Number(pool.idle_timeout_ms);
    const payload: Record<string, unknown> = {
      id: id.trim(),
      kind,
      security,
      pool: {
        prewarm: Number.isFinite(prewarm) && prewarm >= 0 ? Math.trunc(prewarm) : DEFAULT_ETP_POOL.prewarm,
        connect_timeout_ms: Number.isFinite(connTimeout) && connTimeout > 0 ? connTimeout : DEFAULT_ETP_POOL.connect_timeout_ms,
        idle_timeout_ms: Number.isFinite(idleTimeout) && idleTimeout >= 0 ? idleTimeout : DEFAULT_ETP_POOL.idle_timeout_ms,
      },
      tls: buildTlsPayload(security, tls),
      settings: cleanedSettings,
      enabled: true,
    };
    if (ownerId.trim()) {
      payload.owner_id = ownerId.trim();
    }
    return payload as {
      id: string;
      kind: string;
      security: EtpSecurityMode;
      owner_id?: string;
      pool: { prewarm: number; connect_timeout_ms: number; idle_timeout_ms: number };
      tls: Record<string, unknown> | null;
      settings: Record<string, unknown>;
      enabled: boolean;
    };
  }, [id, kind, ownerId, security, pool, tls, settings, spec]);

  // Sync Raw JSON editor whenever entering the JSON tab
  useEffect(() => {
    if (tab === 'json') {
      setRawJsonDraft(JSON.stringify(compiledPayload, null, 2));
    }
  }, [tab]);

  const applyRawJson = () => {
    try {
      const parsed = JSON.parse(rawJsonDraft) as Record<string, unknown>;
      if (typeof parsed.id === 'string' && !editing) setId(parsed.id);
      if (
        parsed.security === 'plain' ||
        parsed.security === 'tls' ||
        parsed.security === 'mtls' ||
        parsed.security === 'start_tls'
      ) {
        setSecurity(parsed.security);
      }
      if (parsed.pool && typeof parsed.pool === 'object') {
        setPool(hydratePool(parsed.pool as Record<string, unknown>));
      }
      if (parsed.tls && typeof parsed.tls === 'object') {
        setTls(hydrateTls(parsed.tls as Record<string, unknown>));
      } else if (parsed.tls === null) {
        setTls({ ...DEFAULT_TLS_FORM });
      }
      if (parsed.settings && typeof parsed.settings === 'object') {
        setSettings(hydrateSettingsForKind(kind, parsed.settings as Record<string, unknown>));
      }
      toast.success('Applied JSON changes to form');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Invalid JSON');
    }
  };

  const commit = async (message: string) => {
    let body = compiledPayload;
    if (tab === 'json') {
      try {
        const parsed = JSON.parse(rawJsonDraft) as typeof compiledPayload;
        body = {
          ...parsed,
          id: editing ? editing.id : String(parsed.id ?? '').trim(),
          kind: editing ? editing.kind : String(parsed.kind ?? kind).trim(),
          enabled: true,
        };
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Invalid JSON payload');
        return;
      }
    } else if (spec) {
      for (const field of spec.fields) {
        if (field.uiOnly || !field.required) continue;
        if (field.showWhen && String(settings[field.showWhen.key] ?? '') !== field.showWhen.equals) {
          continue;
        }
        const val = body.settings[field.key];
        const empty =
          val === undefined ||
          val === null ||
          (typeof val === 'string' && val.trim() === '') ||
          (Array.isArray(val) && val.length === 0);
        if (empty) {
          toast.error(`${field.label} is required`);
          return;
        }
      }
      if (body.pool.prewarm < 0 || body.pool.prewarm > 64) {
        toast.error(`Prewarm (${body.pool.prewarm}) must be between 0 and 64 (per L3 lane 64-slot arena)`);
        return;
      }
      if (body.security === 'mtls' && (!tls.client_cert_pem.trim() || !tls.client_key_pem.trim())) {
        toast.error('mTLS requires both Client Certificate PEM and Client Private Key PEM');
        return;
      }
    }
    if (!body.id) {
      toast.error('ETP ID is required');
      return;
    }

    setSaving(true);
    try {
      const msg = message.trim() || `etp: ${editing ? 'update' : 'add'} ${body.id}`;
      const headers = { 'X-Commit-Message': msg };
      if (editing) {
        await apiRequest(`/api/v1/etps/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body,
          etag: `"${editing.version}"`,
          headers,
        });
        toast.success(`Committed ETP ${body.id} ("${msg}")`);
        window.dispatchEvent(new Event('velda:draft-changed'));
        navigate('/etps');
      } else {
        const created = await apiRequest<{
          id?: string;
          connection_key?: string;
          connection_secret?: string;
        }>('/api/v1/etps', { method: 'POST', body, headers });
        toast.success(`Committed ETP ${body.id} ("${msg}")`);
        window.dispatchEvent(new Event('velda:draft-changed'));
        if (created?.connection_key && created?.connection_secret) {
          setCreatedCreds({
            id: created.id || body.id,
            connection_key: created.connection_key,
            connection_secret: created.connection_secret,
          });
        } else {
          navigate('/etps');
        }
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to commit ETP');
    } finally {
      setSaving(false);
    }
  };

  const confirmDelete = async () => {
    if (!editing) return;
    try {
      await apiRequest(`/api/v1/etps/${encodeURIComponent(editing.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ETP ${editing.id}`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/etps');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete ETP');
    }
  };

  const renderField = (field: EtpFieldSpec) => {
    if (field.showWhen && String(settings[field.showWhen.key] ?? '') !== field.showWhen.equals) {
      return null;
    }
    const val = settings[field.key];
    const setVal = (next: unknown) => setSettings((prev) => ({ ...prev, [field.key]: next }));

    if (field.type === 'boolean') {
      return (
        <div
          key={field.key}
          className="sm:col-span-2 flex items-center justify-between rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#141619] px-3 py-2.5"
        >
          <div>
            <div className="text-[12.5px] font-medium text-[#24292E] dark:text-[#F0F2F5]">{field.label}</div>
            {field.hint && <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">{field.hint}</div>}
          </div>
          <Switch checked={Boolean(val)} onChange={(checked) => setVal(checked)} disabled={!canWrite} />
        </div>
      );
    }

    if (field.type === 'headers_map') {
      const obj =
        val && typeof val === 'object' && !Array.isArray(val)
          ? (val as Record<string, string>)
          : {};
      return (
        <div key={field.key} className="sm:col-span-2">
          <Field label={field.label} hint={field.hint}>
            <HeadersMapEditor value={obj} onChange={(next) => setVal(next)} />
          </Field>
        </div>
      );
    }

    if (field.type === 'select' && field.options) {
      return (
        <Field key={field.key} label={field.label} hint={field.hint} required={field.required}>
          <Select
            value={String(val ?? field.options[0]?.value ?? '')}
            onChange={(e) => setVal(e.target.value)}
            disabled={!canWrite}
          >
            {field.options.map((o) => (
              <option key={o.value} value={o.value}>
                {o.label}
              </option>
            ))}
          </Select>
        </Field>
      );
    }

    if (field.type === 'string_list') {
      const str = Array.isArray(val) ? val.join(', ') : String(val ?? '');
      return (
        <div key={field.key} className="sm:col-span-2">
          <Field label={field.label} hint={field.hint} required={field.required}>
            <Input
              className="mono"
              value={str}
              onChange={(e) =>
                setVal(
                  e.target.value
                    .split(',')
                    .map((s) => s.trim())
                    .filter(Boolean),
                )
              }
              placeholder={field.placeholder}
              disabled={!canWrite}
            />
          </Field>
        </div>
      );
    }

    if (field.type === 'textarea') {
      return (
        <div key={field.key} className="sm:col-span-2">
          <Field label={field.label} hint={field.hint} required={field.required}>
            <Textarea
              className="mono text-xs"
              rows={4}
              value={val === undefined || val === null ? '' : String(val)}
              onChange={(e) => setVal(e.target.value)}
              placeholder={field.placeholder}
              disabled={!canWrite}
            />
          </Field>
        </div>
      );
    }

    return (
      <Field key={field.key} label={field.label} hint={field.hint} required={field.required}>
        <Input
          type={field.type === 'number' ? 'number' : field.type === 'password' ? 'password' : 'text'}
          className={field.type === 'number' || field.key.includes('host') || field.key.includes('path') ? 'mono' : ''}
          value={val === undefined || val === null ? '' : String(val)}
          onChange={(e) =>
            setVal(field.type === 'number' ? (e.target.value === '' ? '' : Number(e.target.value)) : e.target.value)
          }
          placeholder={field.placeholder}
          disabled={!canWrite}
        />
      </Field>
    );
  };

  if (loading || !spec) {
    return (
      <div className="py-16 text-center text-sm text-slate-500 dark:text-[#8E95A5]">
        Loading ETP transport configuration…
      </div>
    );
  }

  const endpointFields = spec.fields.filter((f) => f.section === 'endpoint');
  const authFields = spec.fields.filter((f) => f.section === 'auth');
  const optionFields = spec.fields.filter((f) => f.section === 'options');

  return (
    <div className="space-y-4">
      {/* Top Setup Header Bar (mirrors /obs/connections setup page) */}
      <div className="flex flex-wrap items-center justify-between gap-3 pb-3 border-b border-[#DCE1E7] dark:border-[#2C3235]">
        <div className="flex items-center gap-3 min-w-0">
          <Button size="sm" variant="ghost" onClick={() => navigate('/etps')}>
            <ArrowLeft className="w-3.5 h-3.5" /> Back
          </Button>
          <div className="w-10 h-10 rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#1E222A] p-2 flex items-center justify-center shrink-0">
            <img src={spec.iconUrl} alt={spec.name} className="w-full h-full object-contain" />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-base font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate">
                {editing ? editing.id : `New ${spec.name} Transport`}
              </h1>
              <Badge tone="blue">{spec.kind}</Badge>
              <Badge tone="neutral">{spec.category}</Badge>
              <Badge tone="amber">Data Plane</Badge>
            </div>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5] truncate">{spec.tagline}</p>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {editing && canWrite && (
            <Button variant="danger" onClick={() => setDeleteOpen(true)} disabled={saving}>
              <Trash2 className="w-3.5 h-3.5" /> Delete
            </Button>
          )}
          {canWrite && (
            <CommitButton
              canCommit={canCommit}
              loading={saving}
              defaultMessage={`etp: ${editing ? 'update' : 'add'} ${id.trim() || spec.kind}`}
              onCommit={(msg) => void commit(msg)}
            />
          )}
        </div>
      </div>

      {/* 4 Setup Tabs */}
      <TabBar<SetupTab>
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'settings', label: `${spec.name} Settings`, icon: Sliders },
          { key: 'pool', label: 'Connection Pool', icon: Layers },
          { key: 'security', label: 'Security & TLS / mTLS', icon: Shield },
          { key: 'json', label: 'JSON Editor', icon: Code2 },
        ]}
      />

      {tab === 'settings' && (
        <div className="space-y-4">
          <Panel title="Transport Identity" subtitle="Unique identifier referenced by Velda Edge plugins (etp_id)">
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-3.5">
              <Field label="ETP ID" hint="immutable slug" required>
                <Input
                  className="mono"
                  value={id}
                  onChange={(e) => setId(e.target.value)}
                  disabled={Boolean(editing) || !canWrite}
                  placeholder={`${spec.kind.replace(/_/g, '-')}-main`}
                />
              </Field>
              <Field label="Provider Kind" hint="fixed by provider">
                <Input className="mono" value={spec.kind} disabled />
              </Field>
              <Field
                label="Owner"
                hint={delegatableUsers.length > 1 ? 'self or subordinate delegation' : 'hierarchical owner'}
              >
                {delegatableUsers.length > 0 ? (
                  <Select
                    value={ownerId || user?.id || ''}
                    onChange={(e) => setOwnerId(e.target.value)}
                    disabled={!canWrite}
                  >
                    {delegatableUsers.map((u) => (
                      <option key={u.id} value={u.id}>
                        {u.username}
                        {u.id === user?.id ? ' (you)' : ''}
                        {u.role ? ` — ${u.role}` : ''}
                      </option>
                    ))}
                  </Select>
                ) : (
                  <Input
                    className="mono"
                    value={ownerId ? (ownerId === user?.id ? `${user.username} (you)` : ownerId) : user?.username ?? 'you'}
                    disabled
                  />
                )}
              </Field>
            </div>
          </Panel>

          {endpointFields.length > 0 && (
            <Panel
              title={`${spec.name} Endpoint & Protocol`}
              subtitle={`Dedicated connection fields defined by velda-etp::${spec.kind}`}
            >
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                {endpointFields.map(renderField)}
              </div>
            </Panel>
          )}

          {authFields.length > 0 && (
            <Panel
              title="Authentication & Credentials"
              subtitle={`Credentials consumed by ${spec.name} ETP driver`}
            >
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                {authFields.map(renderField)}
              </div>
            </Panel>
          )}

          {optionFields.length > 0 && (
            <Panel
              title={`${spec.name} Options`}
              subtitle="Provider-specific behavioral tuning"
            >
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                {optionFields.map(renderField)}
              </div>
            </Panel>
          )}
        </div>
      )}

      {tab === 'pool' && (
        <Panel
          title="EtpPoolSettings"
          subtitle="L3-aligned 64-slot u64 arena pool (⌈cores/8⌉ lanes per L3; healthy sockets stay pooled until idle timeout)"
        >
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3.5">
            <Field label="Prewarm (per L3 lane)" hint="0 = on-demand · max 64/lane">
              <Input
                type="number"
                className="mono"
                min={0}
                max={64}
                value={pool.prewarm}
                onChange={(e) => setPool((p) => ({ ...p, prewarm: Number(e.target.value) }))}
                disabled={!canWrite}
              />
            </Field>
            <Field label="Connect Timeout (ms)" hint="TCP/TLS dial timeout">
              <Input
                type="number"
                className="mono"
                min={100}
                value={pool.connect_timeout_ms}
                onChange={(e) => setPool((p) => ({ ...p, connect_timeout_ms: Number(e.target.value) }))}
                disabled={!canWrite}
              />
            </Field>
            <Field label="Idle Timeout (ms)" hint="evict idle pooled sockets">
              <Input
                type="number"
                className="mono"
                min={1000}
                value={pool.idle_timeout_ms}
                onChange={(e) => setPool((p) => ({ ...p, idle_timeout_ms: Number(e.target.value) }))}
                disabled={!canWrite}
              />
            </Field>
          </div>
        </Panel>
      )}

      {tab === 'security' && (
        <Panel
          title="Transport Security (EtpTlsConfig)"
          subtitle="Choose plain TCP, TLS server verification, or mutual TLS (mTLS)"
        >
          <div className="space-y-4">
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-3.5">
              <Field label="Transport Security">
                <Select
                  value={security}
                  onChange={(e) => setSecurity(e.target.value as EtpSecurityMode)}
                  disabled={!canWrite || allowedSecurity.length <= 1}
                >
                  {allowedSecurity.map((mode) => (
                    <option key={mode} value={mode}>
                      {SECURITY_OPTIONS[mode]}
                    </option>
                  ))}
                </Select>
              </Field>
              {security !== 'plain' && (
                <>
                  <Field label="TLS Version">
                    <Select
                      value={tls.tls_version}
                      onChange={(e) => setTls((t) => ({ ...t, tls_version: e.target.value as EtpTlsVersion }))}
                      disabled={!canWrite}
                    >
                      <option value="auto">auto — TLS 1.3 &amp; 1.2 (Recommended)</option>
                      <option value="1.3">1.3 — TLS 1.3 only</option>
                      <option value="1.2">1.2 — TLS 1.2 only</option>
                    </Select>
                  </Field>
                  <Field label="SNI / Server Name" hint="optional override">
                    <Input
                      className="mono"
                      value={tls.server_name}
                      onChange={(e) => setTls((t) => ({ ...t, server_name: e.target.value }))}
                      placeholder="internal.service.local"
                      disabled={!canWrite}
                    />
                  </Field>
                </>
              )}
            </div>

            {security !== 'plain' && (
              <>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                  <Field label="Pinned Leaf Cert SHA-256" hint="optional hex fingerprint">
                    <Input
                      className="mono"
                      value={tls.pinned_cert_sha256}
                      onChange={(e) => setTls((t) => ({ ...t, pinned_cert_sha256: e.target.value }))}
                      placeholder="64-char hex SHA-256"
                      disabled={!canWrite}
                    />
                  </Field>
                  <div className="flex items-center justify-between rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#141619] px-3 py-2">
                    <div>
                      <div className="text-[12.5px] font-medium text-[#24292E] dark:text-[#F0F2F5]">
                        Insecure Skip Verify
                      </div>
                      <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                        Disable CA chain verification (dev/staging only)
                      </div>
                    </div>
                    <Switch
                      checked={tls.insecure_skip_verify}
                      onChange={(v) => setTls((t) => ({ ...t, insecure_skip_verify: v }))}
                      disabled={!canWrite}
                    />
                  </div>
                </div>

                <Field label="Custom CA Certificate PEM" hint="optional custom root CA">
                  <Textarea
                    rows={4}
                    className="font-mono text-[11.5px]"
                    value={tls.ca_cert_pem}
                    onChange={(e) => setTls((t) => ({ ...t, ca_cert_pem: e.target.value }))}
                    placeholder="-----BEGIN CERTIFICATE-----"
                    disabled={!canWrite}
                  />
                </Field>

                {security === 'mtls' && (
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                    <Field label="Client Certificate PEM" required>
                      <Textarea
                        rows={4}
                        className="font-mono text-[11.5px]"
                        value={tls.client_cert_pem}
                        onChange={(e) => setTls((t) => ({ ...t, client_cert_pem: e.target.value }))}
                        placeholder="-----BEGIN CERTIFICATE-----"
                        disabled={!canWrite}
                      />
                    </Field>
                    <Field label="Client Private Key PEM" required>
                      <Textarea
                        rows={4}
                        className="font-mono text-[11.5px]"
                        value={tls.client_key_pem}
                        onChange={(e) => setTls((t) => ({ ...t, client_key_pem: e.target.value }))}
                        placeholder="-----BEGIN PRIVATE KEY-----"
                        disabled={!canWrite}
                      />
                    </Field>
                  </div>
                )}
              </>
            )}
          </div>
        </Panel>
      )}

      {tab === 'json' && (
        <Panel
          title="Full ETP JSON Definition"
          subtitle="Edit raw JSON directly — click Apply to Form to sync back, or Commit directly from JSON"
          actions={
            <Button size="sm" variant="secondary" onClick={applyRawJson}>
              Apply to Form
            </Button>
          }
        >
          <JsonEditor label="ETP JSON Payload" value={rawJsonDraft} onChange={setRawJsonDraft} rows={20} />
        </Panel>
      )}

      <Modal
        open={Boolean(createdCreds)}
        onClose={() => {
          setCreatedCreds(null);
          navigate('/etps');
        }}
        title={`ETP Connection Credentials — ${createdCreds?.id ?? ''}`}
      >
        {createdCreds && (
          <div className="space-y-3 text-xs">
            <p className="text-slate-600 dark:text-[#A5AEBE]">
              Copy <span className="mono font-medium">connection_secret</span> now — it is shown{' '}
              <span className="font-semibold text-amber-600 dark:text-amber-400">once only</span>. Closing or refreshing
              this page hides it permanently (use Rotate Key to issue a new pair).
            </p>
            <Field label="Connection Key (public ID)">
              <div className="flex items-center gap-2">
                <Input readOnly value={createdCreds.connection_key} className="mono" />
                <Button
                  size="sm"
                  onClick={() => {
                    void navigator.clipboard.writeText(createdCreds.connection_key);
                    toast.success('Copied connection_key');
                  }}
                >
                  <Copy className="w-3.5 h-3.5" />
                </Button>
              </div>
            </Field>
            <Field label="Connection Secret (shown once)">
              <div className="flex items-center gap-2">
                <Input readOnly value={createdCreds.connection_secret} className="mono" />
                <Button
                  size="sm"
                  onClick={() => {
                    void navigator.clipboard.writeText(createdCreds.connection_secret);
                    toast.success('Copied connection_secret');
                  }}
                >
                  <Copy className="w-3.5 h-3.5" />
                </Button>
              </div>
            </Field>
            <Field label="velda-pack Link Command (replace host:port with your ETP Listener)">
              <div className="flex items-center gap-2">
                <Input
                  readOnly
                  value={`velda-pack link "velda://${createdCreds.connection_key}:${createdCreds.connection_secret}@${window.location.hostname}:9443/${createdCreds.id}"`}
                  className="mono"
                />
                <Button
                  size="sm"
                  onClick={() => {
                    const cmd = `velda-pack link "velda://${createdCreds.connection_key}:${createdCreds.connection_secret}@${window.location.hostname}:9443/${createdCreds.id}"`;
                    void navigator.clipboard.writeText(cmd);
                    toast.success('Copied velda-pack link command');
                  }}
                >
                  <Copy className="w-3.5 h-3.5" />
                </Button>
              </div>
            </Field>
            <div className="flex justify-end pt-2">
              <Button
                variant="primary"
                onClick={() => {
                  setCreatedCreds(null);
                  navigate('/etps');
                }}
              >
                I have copied the secret — Done
              </Button>
            </div>
          </div>
        )}
      </Modal>

      <ConfirmDialog
        open={deleteOpen}
        title="Delete ETP Transport?"
        message={`Delete ETP "${editing?.id}" (${editing?.kind}) from the Working Draft?`}
        confirmLabel="Delete ETP"
        onCancel={() => setDeleteOpen(false)}
        onConfirm={() => void confirmDelete()}
      />
    </div>
  );
}
