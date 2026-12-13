import { useEffect, useMemo, useState } from 'react';
import { Link, useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  ArrowLeft,
  Cable,
  Code2,
  Globe,
  Route as RouteIcon,
  Sliders,
  Trash2,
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
  Switch,
  TabBar,
} from '../../components/ui';
import {
  categoryIcon,
  findPluginSpec,
  phaseDescription,
  phaseTone,
} from './catalog';

type SetupTab = 'form' | 'json';

export function PluginSetupPage() {
  const { kind: kindParam, id: editId } = useParams<{ kind?: string; id?: string }>();
  const [searchParams] = useSearchParams();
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
  const [enabled, setEnabled] = useState(true);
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
            ? apiRequest<ListResponse<ETP>>('/api/v1/etps?limit=200').catch(() => ({
                items: [] as ETP[],
              }))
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
          setEnabled(found.enabled);
          const foundSpec = findPluginSpec(found.kind);
          const cfg = { ...(found.config ?? {}) };
          if (foundSpec?.phase === 'custom') {
            if (typeof cfg.task_weight !== 'number' || !Number.isInteger(cfg.task_weight)) {
              cfg.task_weight = 0;
            }
            if (typeof cfg.run_in_background !== 'boolean') {
              cfg.run_in_background = false;
            }
          }
          setConfig(cfg);
          setRawJson(JSON.stringify(cfg, null, 2));
        } else if (kindParam) {
          const spec = findPluginSpec(kindParam);
          setKind(kindParam);
          setEnabled(true);
          setPluginId(spec?.defaultId ?? kindParam.replace(/_/g, '-'));
          const def = structuredClone(spec?.defaultConfig ?? {});
          if (spec?.phase === 'custom') {
            if (typeof def.task_weight !== 'number') def.task_weight = 0;
            if (typeof def.run_in_background !== 'boolean') def.run_in_background = false;
          }
          const prefillArtifact = searchParams.get('artifact')?.trim().toLowerCase() ?? '';
          if (kindParam === 'custom_script' && /^[0-9a-f]{64}$/.test(prefillArtifact)) {
            def.artifact_sha256 = prefillArtifact;
          }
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
  }, [editId, kindParam, can, navigate, searchParams]);

  const spec = useMemo(() => findPluginSpec(kind), [kind]);
  const Icon = categoryIcon(spec?.category ?? '');
  const PluginForm = spec?.Form;

  const attachedRoutes = useMemo(() => {
    if (!isEdit || !pluginId) return [];
    return routes.filter(
      (r) =>
        (r.plugins?.pre_route ?? []).includes(pluginId) ||
        (r.plugins?.pre_upstream ?? []).includes(pluginId) ||
        (r.plugins?.post_response ?? []).includes(pluginId),
    );
  }, [isEdit, pluginId, routes]);

  const compatibleEtps = useMemo(() => {
    if (!spec?.allowedEtpKinds) return [];
    return etps.filter((e) => spec.allowedEtpKinds!.includes(e.kind));
  }, [spec, etps]);

  const updateConfig = (next: Record<string, unknown>) => {
    setConfig(next);
    setRawJson(JSON.stringify(next, null, 2));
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
      const msg = commitMessage.trim() || `plugins: ${isEdit ? 'update' : 'add'} ${cleanId}`;
      await apiRequest(isEdit ? `/api/v1/plugins/${encodeURIComponent(cleanId)}` : '/api/v1/plugins', {
        method: isEdit ? 'PUT' : 'POST',
        body: {
          id: cleanId,
          kind,
          config: finalConfig,
          enabled,
        },
        headers: { 'X-Commit-Message': msg },
      });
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
              {spec?.allowedEtpKinds && (
                <Badge tone="purple">
                  <Cable className="w-3 h-3" /> {spec.etpRequired ? 'ETP Required' : 'ETP Capable'}
                </Badge>
              )}
            </div>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5] truncate">
              {spec?.description ?? kind}
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2">
          <label className="inline-flex items-center gap-1.5 text-xs text-slate-600 dark:text-[#C7CDD6] mr-1 cursor-pointer">
            <Switch checked={enabled} onChange={setEnabled} disabled={!canWrite} label="Plugin enabled" />
            <span>Enabled</span>
          </label>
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

          {spec?.phase === 'custom' && tab === 'form' && (() => {
            const wInput = typeof config.task_weight === 'number' && Number.isFinite(config.task_weight) ? Math.trunc(config.task_weight) : 0;
            const runBg = Boolean(config.run_in_background);
            const wCode =
              kind === 'serverless_invoke' &&
              typeof config.invocation_mode === 'string' &&
              config.invocation_mode.toLowerCase() === 'async'
                ? 10
                : 0;
            const effectiveBgWeight = wCode + wInput;
            const bgWeightInvalid = runBg && (effectiveBgWeight <= 0 || effectiveBgWeight > 100);
            return (
              <Panel
                title="Custom Phase Task Scheduling"
                subtitle="Generic scheduling contract for all custom plugins (max 64 plugins/phase, 256/gateway)"
              >
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 items-start">
                  <Field
                    label="Task Weight (0–100)"
                    hint="mandatory · applied when attached to Background phase (0 + w_code + w_input)"
                    required
                  >
                    <Input
                      type="number"
                      min={0}
                      max={100}
                      step={1}
                      value={String(wInput)}
                      onChange={(e) => {
                        const raw = e.target.value.trim();
                        const parsed = raw === '' ? 0 : Math.max(0, Math.min(100, Math.trunc(Number(raw) || 0)));
                        updateConfig({ ...config, task_weight: parsed });
                      }}
                      className="mono"
                    />
                  </Field>
                  <Field label="Background Phase Placement" hint="runs as Dynamic task on Shadow worker">
                    <label className="flex items-center gap-2.5 h-9 px-3 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] cursor-pointer select-none">
                      <input
                        type="checkbox"
                        checked={runBg}
                        onChange={(e) => updateConfig({ ...config, run_in_background: e.target.checked })}
                        className="rounded border-slate-300 text-[var(--velda-accent)]"
                      />
                      <span className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                        Attach to Background Phase
                      </span>
                    </label>
                  </Field>
                </div>
                <div className="mt-3 flex flex-wrap items-center gap-2 text-[11.5px]">
                  {runBg ? (
                    <Badge tone={bgWeightInvalid ? 'red' : 'purple'}>
                      Dynamic · Shadow · weight = 0 + {wCode} + {wInput} = {effectiveBgWeight}
                    </Badge>
                  ) : (
                    <Badge tone="blue">
                      Hot-Path Dynamic · Frontline{wCode > 0 ? ` + Shadow drainer (weight ${wCode})` : ' · weight 0'}
                    </Badge>
                  )}
                  {bgWeightInvalid && (
                    <span className="text-red-600 dark:text-red-400">
                      Background phase requires effective task_weight in 1..=100
                    </span>
                  )}
                </div>
              </Panel>
            );
          })()}

          {tab === 'form' && spec && PluginForm ? (
            <Panel title={`${spec.name} Configuration`} subtitle={`Dedicated configuration schema for ${spec.kind}`}>
              <PluginForm
                config={config}
                onChange={updateConfig}
                etps={etps}
                upstreams={upstreams}
              />
            </Panel>
          ) : (
            <Panel title="Raw Plugin Config (JSON)">
              <JsonEditor label="Plugin Config" value={rawJson} onChange={setRawJson} rows={18} />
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

          {spec?.allowedEtpKinds && (
            <Panel title="ETP Transport Integration">
              <div className="space-y-2.5">
                <div className="flex items-center justify-between gap-2 text-xs">
                  <span className="text-slate-500 dark:text-[#8E95A5]">Compatible ETPs in draft</span>
                  <Badge tone={compatibleEtps.length > 0 ? 'emerald' : 'amber'}>
                    {compatibleEtps.length} available
                  </Badge>
                </div>
                <div className="flex flex-wrap gap-1">
                  {spec.allowedEtpKinds.map((k) => (
                    <span
                      key={k}
                      className="mono text-[10.5px] px-1.5 py-0.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] text-slate-600 dark:text-[#A5AEBE]"
                    >
                      {k}
                    </span>
                  ))}
                </div>
                <Link
                  to="/etps"
                  className="inline-flex items-center gap-1.5 text-xs font-medium text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] hover:underline"
                >
                  <Cable className="w-3.5 h-3.5" /> Manage ETP Transports →
                </Link>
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
                      onClick={() => navigate(`/routes/${encodeURIComponent(r.id)}`)}
                      className="w-full flex items-center justify-between gap-2 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] hover:border-[var(--velda-accent)] dark:hover:border-[var(--velda-accent-dark)] px-2.5 py-2 text-left transition-colors cursor-pointer"
                    >
                      <div className="min-w-0">
                        <div className="mono text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                          {r.id}
                        </div>
                        <div className="mono text-[10.5px] text-slate-500 dark:text-[#8E95A5] truncate">
                          {r.listener_id} → {r.etp_id || r.container_id || r.upstream_id}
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
