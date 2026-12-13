import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import {
  ArrowRight,
  Box,
  ChevronDown,
  ChevronRight,
  Package,
  Play,
  Plus,
  RefreshCw,
  Rocket,
  Upload,
  X,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { Container, ETP } from '../../api/types';
import { Badge, Button, Field, Input, Panel, Select, Switch } from '../../components/ui';
import { NumberInput } from '../plugins/editors';
import { SealedEnvEditor } from './SealedEnvEditor';
import {
  CONTAINER_MEMORY_PRESETS,
  DEFAULT_CONTAINER_CONFIG,
  formatBytes,
  hydrateContainerConfig,
  type ArtifactMetaItem,
  type ContainerConfig,
} from './types';

type DeployMode = 'new' | 'existing';

interface DeployTabProps {
  canWrite: boolean;
  containers: Container[];
  artifacts: ArtifactMetaItem[];
  etps: ETP[];
  prefillArtifactSha?: string;
  onClearPrefill: () => void;
  onDeployed: () => void;
  onSimulateArtifact: (sha: string) => void;
  onGoToArtifacts: () => void;
}

export function DeployTab({
  canWrite,
  containers,
  artifacts,
  etps,
  prefillArtifactSha,
  onClearPrefill,
  onDeployed,
  onSimulateArtifact,
  onGoToArtifacts,
}: DeployTabProps) {
  const [mode, setMode] = useState<DeployMode>('new');
  const [selectedExistingId, setSelectedExistingId] = useState('');
  const [newContainerId, setNewContainerId] = useState('');
  const [artifactSha, setArtifactSha] = useState(() => prefillArtifactSha || artifacts[0]?.sha256 || '');
  const [enabled, setEnabled] = useState(true);
  const [cfg, setCfg] = useState<ContainerConfig>({ ...DEFAULT_CONTAINER_CONFIG });
  const [limitsOpen, setLimitsOpen] = useState(false);
  const [deploying, setDeploying] = useState(false);

  useEffect(() => {
    if (prefillArtifactSha) {
      setArtifactSha(prefillArtifactSha);
      onClearPrefill();
    } else if (!artifactSha && artifacts.length > 0) {
      setArtifactSha(artifacts[0].sha256);
    }
  }, [prefillArtifactSha, artifacts, artifactSha, onClearPrefill]);

  const handleModeChange = (nextMode: DeployMode) => {
    setMode(nextMode);
    if (nextMode === 'existing') {
      const target = containers.find((c) => c.id === selectedExistingId) ?? containers[0];
      if (target) {
        setSelectedExistingId(target.id);
        setEnabled(target.enabled);
        setCfg(hydrateContainerConfig(target.config));
        if (!artifactSha) setArtifactSha(target.artifact_sha256);
      }
    } else {
      setEnabled(true);
      setCfg({ ...DEFAULT_CONTAINER_CONFIG });
    }
  };

  const handleExistingSelect = (cid: string) => {
    setSelectedExistingId(cid);
    const target = containers.find((c) => c.id === cid);
    if (target) {
      setEnabled(target.enabled);
      setCfg(hydrateContainerConfig(target.config));
    }
  };

  const selectedArtifact = artifacts.find((a) => a.sha256 === artifactSha);
  const targetExisting = mode === 'existing' ? containers.find((c) => c.id === selectedExistingId) : undefined;

  const handleDeploy = async () => {
    const cleanId = (mode === 'existing' ? selectedExistingId : newContainerId).trim();
    const cleanSha = artifactSha.trim().toLowerCase();
    if (!cleanId) {
      toast.error(mode === 'existing' ? 'Select a target container to deploy to' : 'Container ID is required');
      return;
    }
    if (!/^[0-9a-f]{64}$/.test(cleanSha)) {
      toast.error('Select a valid .wasm artifact from the registry');
      return;
    }
    setDeploying(true);
    try {
      const isUpdate = mode === 'existing';
      const url = isUpdate
        ? `/api/v1/containers/items/${encodeURIComponent(cleanId)}`
        : '/api/v1/containers';
      await apiRequest(url, {
        method: isUpdate ? 'PUT' : 'POST',
        body: {
          id: cleanId,
          artifact_sha256: cleanSha,
          config: cfg,
          enabled,
        },
        headers: {
          'X-Commit-Message': `container: deploy ${cleanId} (${cleanSha.slice(0, 12)})`,
        },
      });
      toast.success(
        isUpdate
          ? `Deployed artifact ${cleanSha.slice(0, 12)}… to container "${cleanId}"`
          : `Deployed new container "${cleanId}"`,
      );
      window.dispatchEvent(new Event('velda:draft-changed'));
      onDeployed();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Deploy failed');
    } finally {
      setDeploying(false);
    }
  };

  if (artifacts.length === 0) {
    return (
      <Panel
        title="Deploy Container"
        subtitle="Select a stored .wasm artifact from the registry and roll it out as a running Serverless Container."
      >
        <div className="py-12 text-center space-y-3">
          <Package className="w-8 h-8 text-slate-400 mx-auto" />
          <p className="text-sm font-medium text-[#24292E] dark:text-[#F0F2F5]">
            No artifacts available to deploy
          </p>
          <p className="text-xs text-slate-500 dark:text-[#8E95A5]">
            Upload a compiled <code className="mono">.wasm</code> artifact in the <strong>Artifacts</strong> tab first,
            then come back here to deploy it.
          </p>
          <div className="pt-1">
            <Button size="sm" variant="primary" onClick={onGoToArtifacts}>
              <Upload className="w-3.5 h-3.5" /> Go to Artifacts & Upload
            </Button>
          </div>
        </div>
      </Panel>
    );
  }

  return (
    <div className="space-y-4">
      <Panel
        title="Deploy Artifact to Container"
        subtitle="Select a stored .wasm artifact and deploy it to a new or existing Serverless Container (CD)."
        actions={
          <div className="flex items-center gap-3">
            {selectedArtifact && (
              <Button size="sm" variant="secondary" onClick={() => onSimulateArtifact(selectedArtifact.sha256)}>
                <Play className="w-3.5 h-3.5" /> Simulate Artifact
              </Button>
            )}
            <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer">
              <Switch checked={enabled} onChange={setEnabled} label="Enabled" disabled={!canWrite} />
              <span>Enabled</span>
            </label>
          </div>
        }
      >
        <div className="space-y-4">
          <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
            <Field label="Artifact to Run" hint="Select from immutable registry" required>
              <Select
                value={artifactSha}
                disabled={!canWrite}
                onChange={(e) => setArtifactSha(e.target.value)}
              >
                <option value="">Select a .wasm artifact…</option>
                {artifacts.map((a) => (
                  <option key={a.sha256} value={a.sha256}>
                    {a.meta?.provenance?.filename ? `${a.meta.provenance.filename} · ` : ''}
                    {a.sha256.slice(0, 12)}… ({formatBytes(a.compressed_size_bytes)} zstd)
                  </option>
                ))}
              </Select>
            </Field>

            <Field label="Deploy Target" hint="Create new or roll out to existing container" required>
              <div className="inline-flex w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-0.5 text-[11.5px]">
                <button
                  type="button"
                  disabled={!canWrite}
                  onClick={() => handleModeChange('new')}
                  className={`flex-1 inline-flex items-center justify-center gap-1.5 py-1.5 rounded font-medium transition-colors cursor-pointer ${
                    mode === 'new'
                      ? 'bg-white dark:bg-[#22252B] text-[#24292E] dark:text-[#F0F2F5] shadow-xs'
                      : 'text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
                  }`}
                >
                  <Plus className="w-3.5 h-3.5" /> New Container
                </button>
                <button
                  type="button"
                  disabled={!canWrite || containers.length === 0}
                  onClick={() => handleModeChange('existing')}
                  className={`flex-1 inline-flex items-center justify-center gap-1.5 py-1.5 rounded font-medium transition-colors cursor-pointer disabled:opacity-50 ${
                    mode === 'existing'
                      ? 'bg-white dark:bg-[#22252B] text-[#24292E] dark:text-[#F0F2F5] shadow-xs'
                      : 'text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
                  }`}
                >
                  <RefreshCw className="w-3.5 h-3.5" /> Roll Out to Existing ({containers.length})
                </button>
              </div>
            </Field>

            {mode === 'new' ? (
              <Field label="Container ID" hint="slug (e.g. feed-service)" required>
                <Input
                  value={newContainerId}
                  onChange={(e) => setNewContainerId(e.target.value)}
                  disabled={!canWrite}
                  placeholder="feed-service"
                  className="mono text-xs"
                />
              </Field>
            ) : (
              <Field label="Target Container" hint="Updates running artifact & config" required>
                <Select
                  value={selectedExistingId}
                  disabled={!canWrite}
                  onChange={(e) => handleExistingSelect(e.target.value)}
                >
                  <option value="">Select existing container…</option>
                  {containers.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.id} (current: {c.artifact_sha256.slice(0, 12)}…)
                    </option>
                  ))}
                </Select>
              </Field>
            )}

            <Field label="Selected Artifact Digest" hint="immutable SHA-256">
              <div className="h-9 px-2.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] flex items-center justify-between gap-2 text-xs mono text-slate-600 dark:text-[#C7CDD6]">
                <span className="truncate">{selectedArtifact ? selectedArtifact.sha256 : '—'}</span>
                {selectedArtifact && (
                  <Badge tone="neutral" className="shrink-0">
                    {formatBytes(selectedArtifact.compressed_size_bytes)}
                  </Badge>
                )}
              </div>
            </Field>
          </div>

          {targetExisting && selectedArtifact && (
            <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#141619] px-3.5 py-2.5 flex flex-wrap items-center gap-2 text-xs">
              <Box className="w-3.5 h-3.5 text-[var(--velda-accent)] shrink-0" />
              <span className="font-medium text-[#24292E] dark:text-[#F0F2F5] mono">{targetExisting.id}</span>
              <Badge tone="neutral" className="mono">
                {targetExisting.artifact_sha256.slice(0, 12)}…
              </Badge>
              <ArrowRight className="w-3.5 h-3.5 text-slate-400" />
              <Badge
                tone={targetExisting.artifact_sha256 === selectedArtifact.sha256 ? 'neutral' : 'emerald'}
                className="mono"
              >
                {selectedArtifact.sha256.slice(0, 12)}…
              </Badge>
              <span className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                {targetExisting.artifact_sha256 === selectedArtifact.sha256
                  ? 'Same artifact (config update only)'
                  : 'New artifact rollout'}
              </span>
            </div>
          )}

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
            hint="Explicit allowlist of ETP IDs this container can connect to via velda::connect(etp_id)."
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
                    ? 'No enabled ETPs available — create one under ETP Transports'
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
            </div>
          </Field>

          <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
            <Field label="Memory Limit" hint="OOMKilled immediately when exceeded">
              <Select
                value={String(cfg.max_memory_bytes)}
                disabled={!canWrite}
                onChange={(e) =>
                  setCfg((prev) => ({ ...prev, max_memory_bytes: Number(e.target.value) || 4194304 }))
                }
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
            <Field label="Memory Isolation" hint="Wipe dirty pages between requests">
              <div className="flex items-center gap-2 h-9">
                <Switch
                  checked={cfg.reset_memory_on_reuse}
                  disabled={!canWrite}
                  onChange={(v) => setCfg((prev) => ({ ...prev, reset_memory_on_reuse: v }))}
                />
                <span className="text-xs text-slate-600 dark:text-[#C7CDD6]">
                  {cfg.reset_memory_on_reuse ? 'Reset on reuse' : 'Keep warm heap'}
                </span>
              </div>
            </Field>
          </div>

          <div className="pt-1 border-t border-[#DCE1E7] dark:border-[#2C3235]">
            <button
              type="button"
              onClick={() => setLimitsOpen((o) => !o)}
              className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-600 dark:text-[#C7CDD6] hover:text-[#24292E] dark:hover:text-[#F0F2F5]"
            >
              {limitsOpen ? <ChevronDown className="w-3.5 h-3.5" /> : <ChevronRight className="w-3.5 h-3.5" />}
              Advanced Concurrency & Logs
            </button>
            {limitsOpen && (
              <div className="grid grid-cols-1 md:grid-cols-3 gap-3 mt-3">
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
                <Field label="Max Log Buffer (B)" hint="0 = off · 4 KiB step">
                  <NumberInput
                    value={cfg.max_log_bytes}
                    onChange={(v) => setCfg((p) => ({ ...p, max_log_bytes: v ?? 4096 }))}
                    min={0}
                    max={65536}
                    step={4096}
                  />
                </Field>
              </div>
            )}
          </div>

          <div className="flex justify-end">
            <Button
              variant="primary"
              disabled={!canWrite || !artifactSha || deploying}
              onClick={() => void handleDeploy()}
            >
              <Rocket className="w-3.5 h-3.5" />
              {deploying
                ? 'Deploying…'
                : mode === 'existing'
                  ? 'Deploy Update'
                  : 'Deploy Container'}
            </Button>
          </div>
        </div>
      </Panel>
    </div>
  );
}
