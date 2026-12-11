import { useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
import { toast } from 'sonner';
import {
  Box,
  ChevronDown,
  ChevronRight,
  Pencil,
  Play,
  Plus,
  Route as RouteIcon,
  Save,
  Trash2,
  X,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { Container, ETP, Route } from '../../api/types';
import { Badge, Button, ConfirmDialog, Field, Input, Panel, Select, Switch } from '../../components/ui';
import { NumberInput } from '../plugins/editors';
import { SealedEnvEditor } from './SealedEnvEditor';
import {
  DEFAULT_CONTAINER_CONFIG,
  formatBytes,
  type ArtifactMetaItem,
  type ContainerConfig,
} from './types';

interface ContainersTabProps {
  canWrite: boolean;
  containers: Container[];
  artifacts: ArtifactMetaItem[];
  routes: Route[];
  etps: ETP[];
  prefillArtifactSha?: string;
  onClearPrefill: () => void;
  onChanged: () => void;
  onSimulateArtifact: (sha: string) => void;
  onGoToDeploy: () => void;
}

function hydrateConfig(raw?: Record<string, unknown>): ContainerConfig {
  const num = (v: unknown, def: number) => (typeof v === 'number' && Number.isFinite(v) ? v : def);
  const envRaw = (raw?.env && typeof raw.env === 'object' ? raw.env : {}) as Record<string, unknown>;
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(envRaw)) {
    if (typeof v === 'string') env[k] = v;
  }
  const etps = Array.isArray(raw?.etps)
    ? raw.etps.filter((x): x is string => typeof x === 'string' && x.trim().length > 0)
    : [];
  return {
    fail_mode: raw?.fail_mode === 'fail_open' ? 'fail_open' : 'fail_closed',
    env,
    etps,
    max_request_body_bytes: num(raw?.max_request_body_bytes, DEFAULT_CONTAINER_CONFIG.max_request_body_bytes),
    max_rodata_bytes: num(raw?.max_rodata_bytes, DEFAULT_CONTAINER_CONFIG.max_rodata_bytes),
    max_stack_bytes: num(raw?.max_stack_bytes, DEFAULT_CONTAINER_CONFIG.max_stack_bytes),
    max_heap_bytes: num(raw?.max_heap_bytes, DEFAULT_CONTAINER_CONFIG.max_heap_bytes),
    max_log_bytes: num(raw?.max_log_bytes, DEFAULT_CONTAINER_CONFIG.max_log_bytes),
    max_call_depth: num(raw?.max_call_depth, DEFAULT_CONTAINER_CONFIG.max_call_depth),
    max_fuel: num(raw?.max_fuel, DEFAULT_CONTAINER_CONFIG.max_fuel),
    slice_fuel: num(raw?.slice_fuel, DEFAULT_CONTAINER_CONFIG.slice_fuel),
    max_concurrency_per_core: num(raw?.max_concurrency_per_core, DEFAULT_CONTAINER_CONFIG.max_concurrency_per_core),
    idle_ttl_ms: num(raw?.idle_ttl_ms, DEFAULT_CONTAINER_CONFIG.idle_ttl_ms),
    max_code_bytes: num(raw?.max_code_bytes, DEFAULT_CONTAINER_CONFIG.max_code_bytes),
    max_etp_calls: num(raw?.max_etp_calls, DEFAULT_CONTAINER_CONFIG.max_etp_calls),
  };
}

export function ContainersTab({
  canWrite,
  containers,
  artifacts,
  routes,
  etps,
  prefillArtifactSha,
  onClearPrefill,
  onChanged,
  onSimulateArtifact,
  onGoToDeploy,
}: ContainersTabProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [formOpen, setFormOpen] = useState(false);
  const [id, setId] = useState('');
  const [artifactSha, setArtifactSha] = useState('');
  const [enabled, setEnabled] = useState(true);
  const [cfg, setCfg] = useState<ContainerConfig>({ ...DEFAULT_CONTAINER_CONFIG });
  const [limitsOpen, setLimitsOpen] = useState(false);
  const [saving, setSaving] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<Container | null>(null);

  useEffect(() => {
    if (prefillArtifactSha) {
      setEditingId(null);
      setId('');
      setArtifactSha(prefillArtifactSha);
      setEnabled(true);
      setCfg({ ...DEFAULT_CONTAINER_CONFIG });
      setFormOpen(true);
      onClearPrefill();
    }
  }, [prefillArtifactSha, onClearPrefill]);

  const openCreate = () => {
    setEditingId(null);
    setId('');
    setArtifactSha(artifacts[0]?.sha256 ?? '');
    setEnabled(true);
    setCfg({ ...DEFAULT_CONTAINER_CONFIG });
    setLimitsOpen(false);
    setFormOpen(true);
  };

  const openEdit = (c: Container) => {
    setEditingId(c.id);
    setId(c.id);
    setArtifactSha(c.artifact_sha256);
    setEnabled(c.enabled);
    setCfg(hydrateConfig(c.config));
    setLimitsOpen(false);
    setFormOpen(true);
  };

  const handleSave = async () => {
    const cleanId = id.trim();
    const cleanSha = artifactSha.trim().toLowerCase();
    if (!cleanId || !/^[0-9a-f]{64}$/.test(cleanSha)) {
      toast.error('Container ID and a valid 64-char artifact SHA-256 are required');
      return;
    }
    if (cfg.etps.length > 0 && (!Number.isInteger(cfg.max_etp_calls) || cfg.max_etp_calls < 1 || cfg.max_etp_calls > 256)) {
      toast.error('Containers with ETP connections must set an explicit Max ETP Calls ceiling (1–256)');
      return;
    }
    setSaving(true);
    try {
      const url = editingId
        ? `/api/v1/containers/items/${encodeURIComponent(editingId)}`
        : '/api/v1/containers';
      await apiRequest(url, {
        method: editingId ? 'PUT' : 'POST',
        body: {
          id: cleanId,
          artifact_sha256: cleanSha,
          config: cfg,
          enabled,
        },
      });
      toast.success(editingId ? `Updated container "${cleanId}"` : `Created container "${cleanId}"`);
      setFormOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      onChanged();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Failed to save container');
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/containers/items/${encodeURIComponent(deleteTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted container "${deleteTarget.id}"`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      onChanged();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Failed to delete container');
    }
  };

  const routesForContainer = (cid: string) => routes.filter((r) => r.container_id === cid);

  return (
    <div className="space-y-4">
      {formOpen && (
        <Panel
          title={editingId ? `Edit Container: ${editingId}` : 'New Serverless Container'}
          subtitle="Deploy a .wasm artifact as a direct HTTP Route target (Route → Container) with sealed ctx.env and per-core Arena isolation."
          actions={
            <div className="flex items-center gap-2">
              <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer">
                <Switch checked={enabled} onChange={setEnabled} label="Enabled" disabled={!canWrite} />
                <span>Enabled</span>
              </label>
              <Button size="sm" variant="ghost" onClick={() => setFormOpen(false)}>
                <X className="w-3.5 h-3.5" />
              </Button>
            </div>
          }
        >
          <div className="space-y-4">
            <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
              <Field label="Container ID" hint="slug (e.g. hello-worker)" required>
                <Input
                  value={id}
                  onChange={(e) => setId(e.target.value)}
                  disabled={Boolean(editingId) || !canWrite}
                  placeholder="hello-worker"
                  className="mono text-xs"
                />
              </Field>
              <Field label="Select .wasm Artifact" hint="From registry">
                <Select
                  value={artifacts.some((a) => a.sha256 === artifactSha) ? artifactSha : ''}
                  disabled={!canWrite}
                  onChange={(e) => {
                    if (e.target.value) setArtifactSha(e.target.value);
                  }}
                >
                  <option value="">Choose an uploaded artifact…</option>
                  {artifacts.map((a) => (
                    <option key={a.sha256} value={a.sha256}>
                      {a.sha256.slice(0, 12)}… · {a.meta?.provenance?.filename || a.language} (
                      {formatBytes(a.compressed_size_bytes)})
                    </option>
                  ))}
                </Select>
              </Field>
              <Field label="Artifact SHA-256" required>
                <Input
                  value={artifactSha}
                  onChange={(e) => setArtifactSha(e.target.value.trim().toLowerCase())}
                  disabled={!canWrite}
                  placeholder="64-char hex SHA-256"
                  className="mono text-xs"
                />
              </Field>
            </div>

            <Field
              label="Environment Variables"
              hint='All values are write-only and end-to-end sealed. Readable inside container code via ctx.env("KEY").'
            >
              <SealedEnvEditor
                value={cfg.env}
                onChange={(env) => setCfg((prev) => ({ ...prev, env }))}
                disabled={!canWrite}
              />
            </Field>

            <Field
              label="Allowed ETP Connections"
              hint='Explicit allowlist of ETP IDs this container can connect to via velda::connect(etp_id).'
            >
              <div className="space-y-2">
                {cfg.etps.length > 0 && (
                  <div className="flex flex-wrap gap-1.5">
                    {cfg.etps.map((etpId) => {
                      const info = etps.find((e) => e.id === etpId);
                      return (
                        <span
                          key={etpId}
                          className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#1C1F23] text-xs"
                        >
                          <span className="mono font-medium text-[#24292E] dark:text-[#F0F2F5]">{etpId}</span>
                          {info && (
                            <span className="text-[10px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                              {info.kind}
                            </span>
                          )}
                          {canWrite && (
                            <button
                              type="button"
                              onClick={() =>
                                setCfg((prev) => ({ ...prev, etps: prev.etps.filter((x) => x !== etpId) }))
                              }
                              className="text-slate-400 hover:text-rose-500"
                              title="Remove ETP binding"
                            >
                              <X className="w-3 h-3" />
                            </button>
                          )}
                        </span>
                      );
                    })}
                  </div>
                )}
                <Select
                  value=""
                  disabled={!canWrite || etps.filter((e) => e.enabled && !cfg.etps.includes(e.id)).length === 0}
                  onChange={(e) => {
                    const picked = e.target.value;
                    if (picked && !cfg.etps.includes(picked)) {
                      setCfg((prev) => ({ ...prev, etps: [...prev.etps, picked] }));
                    }
                  }}
                >
                  <option value="">
                    {etps.filter((e) => e.enabled).length === 0
                      ? 'No enabled ETPs available — create one under ETP Pools'
                      : 'Attach an ETP…'}
                  </option>
                  {etps
                    .filter((e) => e.enabled && !cfg.etps.includes(e.id))
                    .map((e) => (
                      <option key={e.id} value={e.id}>
                        {e.id} ({e.kind})
                      </option>
                    ))}
                </Select>
                {cfg.etps.length > 0 && (
                  <Field
                    label="Max ETP Calls / Req (Ceiling)"
                    hint="Hard cap (1–256); no automatic host retries — retries are controlled in container code."
                    required
                  >
                    <NumberInput
                      value={cfg.max_etp_calls > 0 ? cfg.max_etp_calls : undefined}
                      onChange={(v) => setCfg((p) => ({ ...p, max_etp_calls: v ?? 0 }))}
                      min={1}
                      max={256}
                    />
                  </Field>
                )}
              </div>
            </Field>

            <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
              <Field label="Max Request Body (bytes)" hint="0 = no body buffering · up to 1 MiB">
                <NumberInput
                  value={cfg.max_request_body_bytes}
                  onChange={(v) => setCfg((prev) => ({ ...prev, max_request_body_bytes: v ?? 0 }))}
                  min={0}
                  max={1048576}
                  step={4096}
                />
              </Field>
              <Field label="Max Fuel" hint="CPU budget per request">
                <NumberInput
                  value={cfg.max_fuel}
                  onChange={(v) => setCfg((prev) => ({ ...prev, max_fuel: v ?? 100000 }))}
                  min={1000}
                  max={50000000}
                />
              </Field>
              <Field label="Trap Fail Mode">
                <Select
                  value={cfg.fail_mode}
                  disabled={!canWrite}
                  onChange={(e) =>
                    setCfg((prev) => ({
                      ...prev,
                      fail_mode: e.target.value === 'fail_open' ? 'fail_open' : 'fail_closed',
                    }))
                  }
                >
                  <option value="fail_closed">fail_closed (HTTP 500 on trap)</option>
                  <option value="fail_open">fail_open (HTTP 200 empty on trap)</option>
                </Select>
              </Field>
            </div>

            <div className="pt-1 border-t border-[#DCE1E7] dark:border-[#2C3235]">
              <button
                type="button"
                onClick={() => setLimitsOpen((o) => !o)}
                className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-600 dark:text-[#C7CDD6] hover:text-[#24292E] dark:hover:text-[#F0F2F5]"
              >
                {limitsOpen ? <ChevronDown className="w-3.5 h-3.5" /> : <ChevronRight className="w-3.5 h-3.5" />}
                Advanced Arena Limits & Concurrency
              </button>
              {limitsOpen && (
                <div className="grid grid-cols-2 md:grid-cols-4 gap-3 mt-3">
                  <Field label="Max RODATA (B)" hint="4 KiB step">
                    <NumberInput
                      value={cfg.max_rodata_bytes}
                      onChange={(v) => setCfg((p) => ({ ...p, max_rodata_bytes: v ?? 262144 }))}
                      min={4096}
                      max={4194304}
                      step={4096}
                    />
                  </Field>
                  <Field label="Max Stack (B)" hint="4 KiB step">
                    <NumberInput
                      value={cfg.max_stack_bytes}
                      onChange={(v) => setCfg((p) => ({ ...p, max_stack_bytes: v ?? 65536 }))}
                      min={4096}
                      max={1048576}
                      step={4096}
                    />
                  </Field>
                  <Field label="Max Heap (B)" hint="4 KiB step">
                    <NumberInput
                      value={cfg.max_heap_bytes}
                      onChange={(v) => setCfg((p) => ({ ...p, max_heap_bytes: v ?? 1048576 }))}
                      min={4096}
                      max={16777216}
                      step={4096}
                    />
                  </Field>
                  <Field label="Max Log Buffer (B)" hint="0 = off">
                    <NumberInput
                      value={cfg.max_log_bytes}
                      onChange={(v) => setCfg((p) => ({ ...p, max_log_bytes: v ?? 4096 }))}
                      min={0}
                      max={65536}
                      step={4096}
                    />
                  </Field>
                  <Field label="Max Call Depth" hint="4..256">
                    <NumberInput
                      value={cfg.max_call_depth}
                      onChange={(v) => setCfg((p) => ({ ...p, max_call_depth: v ?? 64 }))}
                      min={4}
                      max={256}
                    />
                  </Field>
                  <Field label="Slice Fuel" hint="Yield quantum">
                    <NumberInput
                      value={cfg.slice_fuel}
                      onChange={(v) => setCfg((p) => ({ ...p, slice_fuel: v ?? 50000 }))}
                      min={1000}
                      max={50000000}
                    />
                  </Field>
                  <Field label="Concurrency / Core" hint="1..64">
                    <NumberInput
                      value={cfg.max_concurrency_per_core}
                      onChange={(v) => setCfg((p) => ({ ...p, max_concurrency_per_core: v ?? 8 }))}
                      min={1}
                      max={64}
                    />
                  </Field>
                  <Field label="Idle LRU TTL (ms)">
                    <NumberInput
                      value={cfg.idle_ttl_ms}
                      onChange={(v) => setCfg((p) => ({ ...p, idle_ttl_ms: v ?? 60000 }))}
                      min={0}
                      max={86400000}
                    />
                  </Field>
                  <Field label="Max Code (B)" hint="4 KiB step">
                    <NumberInput
                      value={cfg.max_code_bytes}
                      onChange={(v) => setCfg((p) => ({ ...p, max_code_bytes: v ?? 1048576 }))}
                      min={4096}
                      max={4194304}
                      step={4096}
                    />
                  </Field>
                </div>
              )}
            </div>

            <div className="flex justify-end gap-2">
              <Button variant="ghost" onClick={() => setFormOpen(false)}>
                Cancel
              </Button>
              <Button variant="primary" disabled={!canWrite || saving} onClick={() => void handleSave()}>
                <Save className="w-3.5 h-3.5" />
                {saving ? 'Saving…' : editingId ? 'Save Changes' : 'Create Container'}
              </Button>
            </div>
          </div>
        </Panel>
      )}

      <Panel
        title="Serverless Containers"
        subtitle="First-class compute targets dispatched directly by HTTP Routes without network upstreams."
        actions={
          canWrite && (
            <Button size="sm" variant="primary" onClick={openCreate}>
              <Plus className="w-3.5 h-3.5" /> New Container
            </Button>
          )
        }
      >
        {containers.length === 0 ? (
          <div className="py-10 text-center space-y-2.5">
            <Box className="w-8 h-8 text-slate-400 mx-auto" />
            <p className="text-sm font-medium text-[#24292E] dark:text-[#F0F2F5]">No containers configured yet</p>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5]">
              Upload a <code className="mono">.wasm</code> artifact, then create a container and bind it to any HTTP
              Route.
            </p>
            <div className="flex justify-center gap-2 pt-1">
              {artifacts.length === 0 ? (
                <Button size="sm" variant="primary" onClick={onGoToDeploy}>
                  Upload .wasm Artifact
                </Button>
              ) : (
                canWrite && (
                  <Button size="sm" variant="primary" onClick={openCreate}>
                    <Plus className="w-3.5 h-3.5" /> Create Container
                  </Button>
                )
              )}
            </div>
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-xs">
              <thead>
                <tr className="border-b border-[#DCE1E7] dark:border-[#2C3235] text-left text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                  <th className="py-2 pr-3">Container</th>
                  <th className="py-2 pr-3">Artifact</th>
                  <th className="py-2 pr-3">Limits & Env</th>
                  <th className="py-2 pr-3">Bound Routes</th>
                  <th className="py-2 text-right">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
                {containers.map((c) => {
                  const hc = hydrateConfig(c.config);
                  const envCount = Object.keys(hc.env).length;
                  const boundRoutes = routesForContainer(c.id);
                  return (
                    <tr key={c.id} className="hover:bg-slate-50/70 dark:hover:bg-[#1C1F23]/60">
                      <td className="py-2.5 pr-3">
                        <div className="flex items-center gap-2">
                          <span
                            className={`w-2 h-2 rounded-full shrink-0 ${c.enabled ? 'bg-emerald-500' : 'bg-rose-500'}`}
                          />
                          <span className="mono font-medium text-[#24292E] dark:text-[#F0F2F5]">{c.id}</span>
                        </div>
                      </td>
                      <td className="py-2.5 pr-3 mono text-[11px] text-slate-600 dark:text-[#C7CDD6]">
                        {c.artifact_sha256.slice(0, 14)}…
                      </td>
                      <td className="py-2.5 pr-3">
                        <div className="flex flex-wrap gap-1">
                          <Badge tone="neutral" className="mono">
                            fuel:{hc.max_fuel.toLocaleString()}
                          </Badge>
                          <Badge tone="blue" className="mono">
                            body:{hc.max_request_body_bytes > 0 ? formatBytes(hc.max_request_body_bytes) : '0'}
                          </Badge>
                          {envCount > 0 && (
                            <Badge tone="emerald" className="mono">
                              {envCount} env
                            </Badge>
                          )}
                          {hc.etps.length > 0 && (
                            <Badge tone="purple" className="mono">
                              {hc.etps.length} etp{hc.etps.length > 1 ? 's' : ''}
                            </Badge>
                          )}
                        </div>
                      </td>
                      <td className="py-2.5 pr-3">
                        {boundRoutes.length === 0 ? (
                          <Link
                            to="/routes/new"
                            className="inline-flex items-center gap-1 text-[11px] text-[var(--velda-accent)] hover:underline"
                          >
                            <RouteIcon className="w-3 h-3" /> Attach route
                          </Link>
                        ) : (
                          <div className="flex flex-wrap gap-1">
                            {boundRoutes.map((r) => (
                              <Link
                                key={r.id}
                                to={`/routes/${encodeURIComponent(r.id)}`}
                                className="mono text-[11px] text-[var(--velda-accent)] hover:underline"
                              >
                                {r.id}
                              </Link>
                            ))}
                          </div>
                        )}
                      </td>
                      <td className="py-2.5 text-right">
                        <div className="inline-flex items-center gap-1">
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => onSimulateArtifact(c.artifact_sha256)}
                            title="Simulate"
                          >
                            <Play className="w-3.5 h-3.5" />
                          </Button>
                          {canWrite && (
                            <>
                              <Button size="sm" variant="ghost" onClick={() => openEdit(c)} title="Edit">
                                <Pencil className="w-3.5 h-3.5" />
                              </Button>
                              <Button
                                size="sm"
                                variant="ghost"
                                disabled={boundRoutes.length > 0}
                                title={boundRoutes.length > 0 ? 'Detach routes before deleting' : 'Delete container'}
                                onClick={() => setDeleteTarget(c)}
                              >
                                <Trash2 className="w-3.5 h-3.5 text-rose-500" />
                              </Button>
                            </>
                          )}
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Container?"
        message={`Delete container "${deleteTarget?.id}" from the Working Draft?`}
        confirmLabel="Delete Container"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void handleDelete()}
      />
    </div>
  );
}
