import { useEffect, useMemo, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  ArrowLeft,
  Code2,
  Globe,
  Plus,
  Route as RouteIcon,
  Sliders,
  Trash2,
  X,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { ETP, ListResponse, Plugin, Route, Upstream } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { JsonEditor } from '../../components/JsonEditor';
import {
  Badge,
  Button,
  CommitButton,
  ConfirmDialog,
  Field,
  Input,
  Panel,
  Select,
  Switch,
  TabBar,
} from '../../components/ui';
import {
  categoryIcon,
  findPluginSpec,
  phaseDescription,
  phaseTone,
  type PluginFieldSpec,
} from './catalog';

type SetupTab = 'form' | 'json';

function StringListEditor({
  value,
  placeholder,
  onChange,
}: {
  value: string[];
  placeholder?: string;
  onChange: (next: string[]) => void;
}) {
  const [draft, setDraft] = useState('');

  const addItem = () => {
    const clean = draft.trim();
    if (!clean) return;
    if (!value.includes(clean)) {
      onChange([...value, clean]);
    }
    setDraft('');
  };

  return (
    <div className="space-y-2">
      {value.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {value.map((item) => (
            <span
              key={item}
              className="inline-flex items-center gap-1 rounded border border-[#DCE1E7] dark:border-[#30363D] bg-slate-50 dark:bg-[#141619] px-2 py-0.5 text-xs mono text-[#24292E] dark:text-[#E6E9F0]"
            >
              <span>{item}</span>
              <button
                type="button"
                onClick={() => onChange(value.filter((v) => v !== item))}
                className="text-slate-400 hover:text-rose-500 cursor-pointer"
              >
                <X className="w-3 h-3" />
              </button>
            </span>
          ))}
        </div>
      )}
      <div className="flex items-center gap-2">
        <Input
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              addItem();
            }
          }}
          placeholder={placeholder ?? 'Add value and press Enter…'}
          className="mono"
        />
        <Button type="button" size="sm" onClick={addItem}>
          <Plus className="w-3.5 h-3.5" /> Add
        </Button>
      </div>
    </div>
  );
}

function KvMapEditor({
  value,
  onChange,
}: {
  value: Record<string, string>;
  onChange: (next: Record<string, string>) => void;
}) {
  const entries = Object.entries(value);
  const [newKey, setNewKey] = useState('');
  const [newVal, setNewVal] = useState('');

  const addEntry = () => {
    const k = newKey.trim();
    if (!k) return;
    onChange({ ...value, [k]: newVal });
    setNewKey('');
    setNewVal('');
  };

  const updateVal = (key: string, val: string) => {
    onChange({ ...value, [key]: val });
  };

  const removeKey = (key: string) => {
    const copy = { ...value };
    delete copy[key];
    onChange(copy);
  };

  return (
    <div className="space-y-2">
      {entries.map(([k, v]) => (
        <div key={k} className="grid grid-cols-[1fr_1fr_auto] gap-2 items-center">
          <Input value={k} disabled className="mono text-xs" />
          <Input
            value={v}
            onChange={(e) => updateVal(k, e.target.value)}
            className="mono text-xs"
          />
          <Button type="button" size="sm" variant="danger" onClick={() => removeKey(k)}>
            <Trash2 className="w-3 h-3" />
          </Button>
        </div>
      ))}
      <div className="grid grid-cols-[1fr_1fr_auto] gap-2 items-center">
        <Input
          value={newKey}
          onChange={(e) => setNewKey(e.target.value)}
          placeholder="header-or-claim"
          className="mono text-xs"
        />
        <Input
          value={newVal}
          onChange={(e) => setNewVal(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              addEntry();
            }
          }}
          placeholder="value"
          className="mono text-xs"
        />
        <Button type="button" size="sm" onClick={addEntry}>
          <Plus className="w-3.5 h-3.5" /> Add
        </Button>
      </div>
    </div>
  );
}

function JsonFieldEditor({
  label,
  hint,
  value,
  onChange,
}: {
  label: string;
  hint?: string;
  value: unknown;
  onChange: (next: unknown) => void;
}) {
  const [text, setText] = useState(() => JSON.stringify(value ?? null, null, 2));
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    setText(JSON.stringify(value ?? null, null, 2));
    setErr(null);
  }, [value]);

  return (
    <div className="space-y-1">
      <JsonEditor
        label={label}
        hint={hint}
        value={text}
        onChange={(nextText) => {
          setText(nextText);
          try {
            const parsed = JSON.parse(nextText);
            setErr(null);
            onChange(parsed);
          } catch (e) {
            setErr(e instanceof Error ? e.message : 'Invalid JSON');
          }
        }}
        rows={6}
      />
      {err && <div className="text-[11px] text-rose-600 dark:text-[#FF7383] mono">{err}</div>}
    </div>
  );
}

export function PluginSetupPage() {
  const { kind: kindParam, id: editId } = useParams<{ kind?: string; id?: string }>();
  const navigate = useNavigate();
  const { can } = useAuth();
  const canWrite = can('plugins:write');
  const canCommit = can('changes:commit');

  const isEdit = Boolean(editId);

  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);

  const [pluginId, setPluginId] = useState('');
  const [kind, setKind] = useState(kindParam ?? '');
  const [config, setConfig] = useState<Record<string, unknown>>({});
  const [rawJson, setRawJson] = useState('{}');
  const [tab, setTab] = useState<SetupTab>('form');

  const [etps, setEtps] = useState<ETP[]>([]);
  const [upstreams, setUpstreams] = useState<Upstream[]>([]);
  const [routes, setRoutes] = useState<Route[]>([]);

  useEffect(() => {
    let active = true;
    const init = async () => {
      setLoading(true);
      try {
        const [etpRes, upRes, routeRes] = await Promise.all([
          can('etp:read')
            ? apiRequest<ListResponse<ETP>>('/api/v1/etps?limit=200').catch(() => ({ items: [] as ETP[] }))
            : Promise.resolve({ items: [] as ETP[] }),
          can('upstreams:read')
            ? apiRequest<ListResponse<Upstream>>('/api/v1/upstreams?limit=200').catch(() => ({
                items: [] as Upstream[],
              }))
            : Promise.resolve({ items: [] as Upstream[] }),
          can('routes:read')
            ? apiRequest<ListResponse<Route>>('/api/v1/routes?limit=500').catch(() => ({
                items: [] as Route[],
              }))
            : Promise.resolve({ items: [] as Route[] }),
        ]);
        if (!active) return;
        setEtps(etpRes.items ?? []);
        setUpstreams(upRes.items ?? []);
        setRoutes(routeRes.items ?? []);

        if (editId) {
          const all = await apiRequest<ListResponse<Plugin>>('/api/v1/plugins?limit=500');
          const found = (all.items ?? []).find((p) => p.id === editId);
          if (!found) {
            toast.error(`Plugin "${editId}" not found`);
            navigate('/plugins', { replace: true });
            return;
          }
          if (!active) return;
          setPluginId(found.id);
          setKind(found.kind);
          const cfg = found.config ?? {};
          setConfig(cfg);
          setRawJson(JSON.stringify(cfg, null, 2));
        } else if (kindParam) {
          const spec = findPluginSpec(kindParam);
          setKind(kindParam);
          setPluginId(spec?.defaultId ?? kindParam.replace(/_/g, '-'));
          const def = structuredClone(spec?.defaultConfig ?? {});
          setConfig(def);
          setRawJson(JSON.stringify(def, null, 2));
        }
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Failed to load plugin');
      } finally {
        if (active) setLoading(false);
      }
    };
    void init();
    return () => {
      active = false;
    };
  }, [editId, kindParam, can, navigate]);

  const spec = useMemo(() => findPluginSpec(kind), [kind]);
  const Icon = categoryIcon(spec?.category ?? '');

  const attachedRoutes = useMemo(() => {
    if (!isEdit || !pluginId) return [];
    return routes.filter(
      (r) =>
        (r.plugins?.pre_route ?? []).includes(pluginId) ||
        (r.plugins?.pre_upstream ?? []).includes(pluginId) ||
        (r.plugins?.post_response ?? []).includes(pluginId),
    );
  }, [isEdit, pluginId, routes]);

  const setField = (key: string, val: unknown) => {
    setConfig((prev) => {
      const next = { ...prev };
      if (val === undefined) {
        delete next[key];
      } else {
        next[key] = val;
      }
      setRawJson(JSON.stringify(next, null, 2));
      return next;
    });
  };

  const switchTab = (next: SetupTab) => {
    if (next === 'json') {
      setRawJson(JSON.stringify(config, null, 2));
      setTab('json');
      return;
    }
    try {
      const parsed = JSON.parse(rawJson || '{}');
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
        throw new Error('Plugin config must be a JSON object');
      }
      setConfig(parsed as Record<string, unknown>);
      setTab('form');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Fix JSON syntax before switching to Form');
    }
  };

  const handleCommit = async (commitMessage: string) => {
    const cleanId = pluginId.trim();
    if (!cleanId) {
      toast.error('Plugin ID is required');
      return;
    }
    let finalConfig = config;
    if (tab === 'json') {
      try {
        const parsed = JSON.parse(rawJson || '{}');
        if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
          throw new Error('Plugin config must be a JSON object');
        }
        finalConfig = parsed as Record<string, unknown>;
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Invalid JSON config');
        return;
      }
    }

    setSaving(true);
    try {
      await apiRequest(`/api/v1/plugins/${encodeURIComponent(cleanId)}`, {
        method: 'PUT',
        body: {
          kind,
          config: finalConfig,
          enabled: true,
        },
      });
      if (canCommit) {
        await apiRequest('/api/v1/changes/commits', {
          method: 'POST',
          body: {
            message: commitMessage.trim() || `plugins: ${isEdit ? 'update' : 'add'} ${cleanId}`,
            mode: 'merge',
            payload: { plugins: [{ id: cleanId, kind, config: finalConfig, enabled: true }] },
          },
        });
      }
      toast.success(isEdit ? `Updated plugin ${cleanId}` : `Created plugin ${cleanId}`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/plugins');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save plugin');
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!editId) return;
    try {
      await apiRequest(`/api/v1/plugins/${encodeURIComponent(editId)}`, { method: 'DELETE' });
      toast.success(`Deleted plugin ${editId}`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/plugins');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Delete failed');
    }
  };

  const renderField = (field: PluginFieldSpec) => {
    const raw = config[field.key];
    switch (field.type) {
      case 'boolean':
        return (
          <div className="flex items-center justify-between gap-3 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#141619] px-3 py-2">
            <span className="text-xs font-medium text-[#24292E] dark:text-[#CCCCDC]">
              {field.label}
            </span>
            <Switch
              checked={Boolean(raw)}
              onChange={(checked) => setField(field.key, checked)}
              label={field.label}
            />
          </div>
        );

      case 'number':
        return (
          <Field label={field.label} hint={field.hint}>
            <Input
              type="number"
              className="mono"
              min={field.min}
              max={field.max}
              step={field.step ?? 1}
              value={typeof raw === 'number' && Number.isFinite(raw) ? raw : ''}
              onChange={(e) => {
                const v = e.target.value;
                setField(field.key, v === '' ? undefined : Number(v));
              }}
              placeholder={field.placeholder}
            />
          </Field>
        );

      case 'select':
        return (
          <Field label={field.label} hint={field.hint}>
            <Select
              value={String(raw ?? field.options?.[0]?.value ?? '')}
              onChange={(e) => {
                const v = e.target.value;
                const numeric = field.key === 'status_code' ? Number(v) : v;
                setField(field.key, numeric);
              }}
            >
              {(field.options ?? []).map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </Select>
          </Field>
        );

      case 'etp_ref': {
        const cur = typeof raw === 'string' ? raw : '';
        return (
          <Field label={field.label} hint={field.hint}>
            <Select
              value={cur}
              onChange={(e) => setField(field.key, e.target.value || undefined)}
            >
              <option value="">— None / Local —</option>
              {etps.map((etp) => (
                <option key={etp.id} value={etp.id}>
                  {etp.id} — {etp.kind}
                </option>
              ))}
              {cur && !etps.some((e) => e.id === cur) && (
                <option value={cur}>{cur} — custom</option>
              )}
            </Select>
          </Field>
        );
      }

      case 'upstream_ref': {
        const cur = typeof raw === 'string' ? raw : '';
        return (
          <Field label={field.label} hint={field.hint}>
            <Select
              value={cur}
              onChange={(e) => setField(field.key, e.target.value)}
            >
              <option value="">Select upstream…</option>
              {upstreams.map((u) => (
                <option key={u.id} value={u.id}>
                  {u.id} — {u.application_protocol}
                </option>
              ))}
              {cur && !upstreams.some((u) => u.id === cur) && (
                <option value={cur}>{cur} — custom</option>
              )}
            </Select>
          </Field>
        );
      }

      case 'string_list': {
        const list = Array.isArray(raw) ? raw.map(String) : [];
        return (
          <Field label={field.label} hint={field.hint}>
            <StringListEditor
              value={list}
              placeholder={field.placeholder}
              onChange={(next) => setField(field.key, next)}
            />
          </Field>
        );
      }

      case 'kv_map': {
        const mapVal: Record<string, string> = {};
        if (raw && typeof raw === 'object' && !Array.isArray(raw)) {
          for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
            mapVal[k] = String(v ?? '');
          }
        }
        return (
          <Field label={field.label} hint={field.hint}>
            <KvMapEditor value={mapVal} onChange={(next) => setField(field.key, next)} />
          </Field>
        );
      }

      case 'json':
        return (
          <JsonFieldEditor
            label={field.label}
            hint={field.hint}
            value={raw}
            onChange={(next) => setField(field.key, next)}
          />
        );

      case 'password':
        return (
          <Field label={field.label} hint={field.hint}>
            <Input
              type="password"
              value={typeof raw === 'string' ? raw : ''}
              onChange={(e) => setField(field.key, e.target.value)}
              placeholder={field.placeholder}
              className="mono"
            />
          </Field>
        );

      default:
        return (
          <Field label={field.label} hint={field.hint}>
            <Input
              value={typeof raw === 'string' ? raw : ''}
              onChange={(e) => setField(field.key, e.target.value === '' ? null : e.target.value)}
              placeholder={field.placeholder}
              className="mono"
            />
          </Field>
        );
    }
  };

  if (loading) {
    return (
      <div className="space-y-4">
        <Button size="sm" variant="secondary" onClick={() => navigate('/plugins')}>
          <ArrowLeft className="w-3.5 h-3.5" /> Plugins
        </Button>
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-12 text-center text-xs text-slate-500">
          Loading plugin…
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-[#DCE1E7] dark:border-[#2C3235]">
        <div className="flex items-center gap-3 min-w-0">
          <Button size="sm" variant="secondary" onClick={() => navigate('/plugins')}>
            <ArrowLeft className="w-3.5 h-3.5" /> Plugins
          </Button>
          <div className="w-9 h-9 rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] flex items-center justify-center shrink-0 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]">
            <Icon className="w-4 h-4" />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-[18px] font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate">
                {isEdit ? pluginId : `New ${spec?.name ?? kind}`}
              </h1>
              {spec && <Badge tone={phaseTone(spec.phase)}>{spec.phase}</Badge>}
              {spec && <Badge tone="neutral">{spec.category}</Badge>}
            </div>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5] truncate">
              {spec?.description ?? kind}
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2">
          {isEdit && canWrite && (
            <Button size="sm" variant="danger" onClick={() => setDeleteOpen(true)}>
              <Trash2 className="w-3.5 h-3.5" /> Delete
            </Button>
          )}
          {canWrite && (
            <CommitButton
              canCommit={canCommit}
              loading={saving}
              defaultMessage={`plugins: ${isEdit ? 'update' : 'add'} ${pluginId.trim() || kind}`}
              onCommit={(msg) => void handleCommit(msg)}
            />
          )}
        </div>
      </div>

      <div className="grid grid-cols-1 lg:grid-cols-[minmax(0,1fr)_300px] gap-5 items-start">
        <div className="space-y-4 min-w-0">
          <Panel title="Plugin Identity">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <Field label="Plugin ID" hint="slug" required>
                <Input
                  value={pluginId}
                  onChange={(e) => setPluginId(e.target.value)}
                  disabled={isEdit}
                  placeholder={spec?.defaultId ?? 'my-plugin'}
                  className="mono"
                />
              </Field>
              <Field label="Plugin Kind">
                <Input value={kind} disabled className="mono" />
              </Field>
            </div>
          </Panel>

          <TabBar<SetupTab>
            active={tab}
            onChange={switchTab}
            tabs={[
              { key: 'form', label: 'Configuration Form', icon: Sliders },
              { key: 'json', label: 'Raw JSON', icon: Code2 },
            ]}
          />

          {tab === 'form' && spec ? (
            <Panel title={`${spec.name} Configuration`} subtitle={`Schema fields for ${spec.kind}`}>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                {spec.fields.map((field) => (
                  <div key={field.key} className={field.fullWidth ? 'sm:col-span-2' : ''}>
                    {renderField(field)}
                  </div>
                ))}
              </div>
            </Panel>
          ) : (
            <Panel title="Raw Plugin Config (JSON)">
              <JsonEditor label="Plugin Config" value={rawJson} onChange={setRawJson} rows={16} />
            </Panel>
          )}
        </div>

        <aside className="space-y-4">
          {spec && (
            <Panel title="Execution Phase">
              <div className="space-y-2">
                <Badge tone={phaseTone(spec.phase)}>{spec.phase}</Badge>
                <p className="text-xs leading-relaxed text-slate-600 dark:text-[#9DA5B4]">
                  {phaseDescription(spec.phase)}
                </p>
              </div>
            </Panel>
          )}

          <Panel title="Usage & Attachment">
            {spec?.phase === 'background' ? (
              <div className="space-y-2 text-xs text-slate-600 dark:text-[#9DA5B4]">
                <Badge tone="purple">
                  <Globe className="w-3 h-3" /> Global Background Daemon
                </Badge>
                <p className="leading-relaxed">
                  Background plugins run globally on every Data Plane node once published — no route
                  attachment required.
                </p>
              </div>
            ) : !isEdit ? (
              <p className="text-xs leading-relaxed text-slate-500 dark:text-[#8E95A5]">
                After committing this plugin, attach it to any Route under{' '}
                <strong className="text-[#24292E] dark:text-[#F0F2F5]">Routes</strong> to activate
                it on live traffic.
              </p>
            ) : attachedRoutes.length === 0 ? (
              <div className="space-y-2.5">
                <Badge tone="neutral">Unattached</Badge>
                <p className="text-xs leading-relaxed text-slate-500 dark:text-[#8E95A5]">
                  No route currently references <span className="mono">{pluginId}</span>. Attach it
                  in Routes for it to execute on traffic.
                </p>
                <Button size="sm" variant="secondary" onClick={() => navigate('/routes')}>
                  <RouteIcon className="w-3.5 h-3.5" /> Open Routes
                </Button>
              </div>
            ) : (
              <div className="space-y-2">
                <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  Attached to {attachedRoutes.length}{' '}
                  {attachedRoutes.length === 1 ? 'route' : 'routes'}:
                </div>
                <div className="space-y-1.5">
                  {attachedRoutes.map((r) => (
                    <button
                      key={r.id}
                      type="button"
                      onClick={() => navigate('/routes')}
                      className="w-full flex items-center justify-between gap-2 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] hover:border-[var(--velda-accent)] dark:hover:border-[var(--velda-accent-dark)] px-2.5 py-2 text-left transition-colors cursor-pointer"
                    >
                      <div className="min-w-0">
                        <div className="mono text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                          {r.id}
                        </div>
                        <div className="mono text-[10.5px] text-slate-500 dark:text-[#8E95A5] truncate">
                          {r.listener_id} → {r.upstream_id}
                        </div>
                      </div>
                      <RouteIcon className="w-3.5 h-3.5 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] shrink-0" />
                    </button>
                  ))}
                </div>
              </div>
            )}
          </Panel>
        </aside>
      </div>

      <ConfirmDialog
        open={deleteOpen}
        title="Delete Draft Plugin?"
        message={`Delete plugin "${editId}" (${kind}) from the Working Draft?`}
        confirmLabel="Delete Plugin"
        onCancel={() => setDeleteOpen(false)}
        onConfirm={() => void handleDelete()}
      />
    </div>
  );
}
