import { useState } from 'react';
import { Link } from 'react-router-dom';
import { toast } from 'sonner';
import {
  Box,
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
import { EtpBindingPicker } from './EtpBindingPicker';
import { SealedEnvEditor } from './SealedEnvEditor';
import {
  CONTAINER_MEMORY_PRESETS,
  DEFAULT_CONTAINER_CONFIG,
  formatBytes,
  hydrateContainerConfig,
  type ArtifactMetaItem,
  type ContainerConfig,
} from './types';

interface ContainersTabProps {
  canWrite: boolean;
  containers: Container[];
  artifacts: ArtifactMetaItem[];
  routes: Route[];
  etps: ETP[];
  onChanged: () => void;
  onSimulateArtifact: (sha: string) => void;
  onGoToDeploy: () => void;
  onGoToArtifacts: () => void;
}

export function ContainersTab({
  canWrite,
  containers,
  artifacts,
  routes,
  etps,
  onChanged,
  onSimulateArtifact,
  onGoToDeploy,
  onGoToArtifacts,
}: ContainersTabProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [formOpen, setFormOpen] = useState(false);
  const [id, setId] = useState('');
  const [artifactSha, setArtifactSha] = useState('');
  const [enabled, setEnabled] = useState(true);
  const [cfg, setCfg] = useState<ContainerConfig>({ ...DEFAULT_CONTAINER_CONFIG });
  const [saving, setSaving] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<Container | null>(null);

  const openEdit = (c: Container) => {
    setEditingId(c.id);
    setId(c.id);
    setArtifactSha(c.artifact_sha256);
    setEnabled(c.enabled);
    setCfg(hydrateContainerConfig(c.config));
    setFormOpen(true);
  };

  const handleSave = async () => {
    const cleanId = id.trim();
    const cleanSha = artifactSha.trim().toLowerCase();
    if (!cleanId || !/^[0-9a-f]{64}$/.test(cleanSha)) {
      toast.error('Container ID and a valid 64-char artifact SHA-256 are required');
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
        headers: {
          'X-Commit-Message': `container: ${editingId ? 'update' : 'add'} ${cleanId}`,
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
                      {a.meta?.provenance?.filename ? `${a.meta.provenance.filename} · ` : ''}
                      {a.sha256.slice(0, 12)}… ({formatBytes(a.compressed_size_bytes)})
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
              hint="Explicit allowlist of ETP transports this container can access via velda.Connect(etp_id)."
            >
              <EtpBindingPicker
                value={cfg.etps}
                etps={etps}
                onChange={(next) => setCfg((prev) => ({ ...prev, etps: next }))}
                disabled={!canWrite}
              />
            </Field>

            <div className="max-w-xs">
              <Field label="Memory Limit" hint="OOMKilled immediately when exceeded">
                <Select
                  value={String(cfg.max_memory_bytes)}
                  disabled={!canWrite}
                  onChange={(e) => setCfg((prev) => ({ ...prev, max_memory_bytes: Number(e.target.value) || 4194304 }))}
                >
                  {!CONTAINER_MEMORY_PRESETS.some((p) => p.bytes === cfg.max_memory_bytes) && (
                    <option value={String(cfg.max_memory_bytes)}>{formatBytes(cfg.max_memory_bytes)}</option>
                  )}
                  {CONTAINER_MEMORY_PRESETS.map((p) => (
                    <option key={p.bytes} value={String(p.bytes)}>
                      {p.label}
                    </option>
                  ))}
                </Select>
              </Field>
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
            <Button size="sm" variant="primary" onClick={onGoToDeploy}>
              <Plus className="w-3.5 h-3.5" /> Deploy Container
            </Button>
          )
        }
      >
        {containers.length === 0 ? (
          <div className="py-10 text-center space-y-2.5">
            <Box className="w-8 h-8 text-slate-400 mx-auto" />
            <p className="text-sm font-medium text-[#24292E] dark:text-[#F0F2F5]">No containers configured yet</p>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5]">
              Upload a <code className="mono">.wasm</code> artifact in Artifacts, then select it in Deploy to run.
            </p>
            <div className="flex justify-center gap-2 pt-1">
              {artifacts.length === 0 ? (
                <Button size="sm" variant="primary" onClick={onGoToArtifacts}>
                  Upload .wasm Artifact
                </Button>
              ) : (
                canWrite && (
                  <Button size="sm" variant="primary" onClick={onGoToDeploy}>
                    <Plus className="w-3.5 h-3.5" /> Deploy Container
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
                  const hc = hydrateContainerConfig(c.config);
                  const envCount = Object.keys(hc.env).length;
                  const boundRoutes = routesForContainer(c.id);
                  const art = artifacts.find((a) => a.sha256.toLowerCase() === c.artifact_sha256.toLowerCase());
                  const filename = art?.meta?.provenance?.filename;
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
                      <td className="py-2.5 pr-3">
                        {filename ? (
                          <div>
                            <div className="mono text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                              {filename}
                            </div>
                            <div
                              className="mono text-[10.5px] text-slate-400 dark:text-[#7D8596]"
                              title={c.artifact_sha256}
                            >
                              {c.artifact_sha256.slice(0, 12)}…
                            </div>
                          </div>
                        ) : (
                          <span
                            className="mono text-[11px] text-slate-600 dark:text-[#C7CDD6]"
                            title={c.artifact_sha256}
                          >
                            {c.artifact_sha256.slice(0, 14)}…
                          </span>
                        )}
                      </td>
                      <td className="py-2.5 pr-3">
                        <div className="flex flex-wrap gap-1">
                          <Badge tone="neutral" className="mono">
                            mem:{formatBytes(hc.max_memory_bytes)}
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
