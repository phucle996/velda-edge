import { useEffect, useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import { ArrowUpRight, Box, Code2, Lock, Package, Plus, Trash2 } from 'lucide-react';
import { apiRequest } from '../../../../api/client';
import { Badge, Button, Field, Input, Select } from '../../../../components/ui';
import { formatBytes, type ArtifactMetaItem } from '../../../containers/types';
import { KvMapEditor, NumberInput, SubSection } from '../../editors';
import {
  asNumber,
  asString,
  asStringMap,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const SECRET_MASK = '••••••••';

function WriteOnlySecretsEditor({
  value,
  onChange,
}: {
  value: Record<string, string>;
  onChange: (next: Record<string, string>) => void;
}) {
  const [newKey, setNewKey] = useState('');
  const [newVal, setNewVal] = useState('');
  const entries = Object.entries(value);

  const addSecret = () => {
    const k = newKey.trim();
    if (!k || !newVal) return;
    onChange({ ...value, [k]: newVal });
    setNewKey('');
    setNewVal('');
  };

  const removeSecret = (k: string) => {
    const next = { ...value };
    delete next[k];
    onChange(next);
  };

  return (
    <div className="space-y-2">
      {entries.length > 0 && (
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
          {entries.map(([k, v]) => (
            <div key={k} className="flex items-center justify-between gap-2 px-3 py-1.5 text-xs">
              <div className="flex items-center gap-2 min-w-0">
                <Lock className="w-3 h-3 text-amber-500 shrink-0" />
                <code className="mono font-medium truncate">{k}</code>
                <Badge tone={v === SECRET_MASK ? 'neutral' : 'emerald'} className="mono">
                  {v === SECRET_MASK ? 'stored (sealed)' : 'new / updated'}
                </Badge>
              </div>
              <Button size="sm" variant="ghost" type="button" onClick={() => removeSecret(k)}>
                <Trash2 className="w-3.5 h-3.5 text-rose-500" />
              </Button>
            </div>
          ))}
        </div>
      )}
      <div className="grid grid-cols-1 md:grid-cols-12 gap-2">
        <div className="md:col-span-4">
          <Input
            value={newKey}
            onChange={(e) => setNewKey(e.target.value)}
            placeholder="SECRET_NAME (e.g. STRIPE_KEY)"
            className="mono text-xs"
          />
        </div>
        <div className="md:col-span-6">
          <Input
            type="password"
            value={newVal}
            onChange={(e) => setNewVal(e.target.value)}
            placeholder="Write-only secret value (encrypted end-to-end)"
            className="mono text-xs"
          />
        </div>
        <div className="md:col-span-2">
          <Button
            type="button"
            size="sm"
            variant="secondary"
            className="w-full"
            disabled={!newKey.trim() || !newVal}
            onClick={addSecret}
          >
            <Plus className="w-3.5 h-3.5" /> Add
          </Button>
        </div>
      </div>
    </div>
  );
}

function CustomContainerForm({ config, onChange }: PluginFormProps) {
  const artifactSha = asString(config.artifact_sha256);
  const maxFuel = asNumber(config.max_fuel, 100000);
  const sliceFuel = asNumber(config.slice_fuel, 50000);
  const maxConcurrencyPerCore = asNumber(config.max_concurrency_per_core, 8);
  const idleTtlMs = asNumber(config.idle_ttl_ms, 60000);
  const maxRodataBytes = asNumber(config.max_rodata_bytes, 262144);
  const maxStackBytes = asNumber(config.max_stack_bytes, 65536);
  const maxHeapBytes = asNumber(config.max_heap_bytes, 1048576);
  const maxLogBytes = asNumber(config.max_log_bytes, 4096);
  const maxCallDepth = asNumber(config.max_call_depth, 64);
  const maxCodeBytes = asNumber(config.max_code_bytes, 1048576);
  const failMode = asString(config.fail_mode, 'fail_closed');
  const params = asStringMap(config.params);
  const env = asStringMap(config.env);
  const secrets = asStringMap(config.secrets);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const [artifacts, setArtifacts] = useState<ArtifactMetaItem[]>([]);

  useEffect(() => {
    apiRequest<{ items: ArtifactMetaItem[] }>('/api/v1/containers/artifacts')
      .then((res) => setArtifacts(res.items ?? []))
      .catch(() => {});
  }, []);

  const selectedArtifact = useMemo(
    () => artifacts.find((a) => a.sha256 === artifactSha.toLowerCase()),
    [artifactSha, artifacts],
  );

  const workspaceHref =
    artifactSha.length === 64
      ? `/containers?tab=workspace&artifact=${encodeURIComponent(artifactSha)}`
      : '/containers?tab=workspace';

  return (
    <div className="space-y-4">
      <SubSection
        title="1. Container Artifact Binding"
        description="Plugins execute compiled Velda Container artifacts. Author, upload, or import from GitHub in the dedicated Containers workspace, then bind an immutable SHA-256 artifact here."
      >
        <div className="flex flex-wrap items-center gap-2">
          <Link
            to={workspaceHref}
            className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-2.5 py-1.5 text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] hover:border-[var(--velda-accent)]"
          >
            <Code2 className="w-3.5 h-3.5 text-[var(--velda-accent)]" />
            Open Container Workspace
            <ArrowUpRight className="w-3 h-3" />
          </Link>
          <Link
            to="/containers?tab=artifacts"
            className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-2.5 py-1.5 text-xs font-medium text-slate-600 dark:text-[#8E95A5] hover:border-[var(--velda-accent)]"
          >
            <Package className="w-3.5 h-3.5" />
            Browse Artifacts ({artifacts.length})
          </Link>
        </div>

        <Field label="Select Compiled Artifact">
          <Select
            value={selectedArtifact ? selectedArtifact.sha256 : ''}
            onChange={(e) => {
              if (e.target.value) patch({ artifact_sha256: e.target.value });
            }}
          >
            <option value="">Choose an artifact from Containers registry…</option>
            {artifacts.map((a) => (
              <option key={a.sha256} value={a.sha256}>
                {a.sha256.slice(0, 12)}… · {a.language} · hdr:{a.meta?.header_mode}/body:{a.meta?.body_mode} (
                {formatBytes(a.compressed_size_bytes)} zstd)
              </option>
            ))}
          </Select>
        </Field>

        <Field
          label="Artifact SHA-256"
          required
          hint="64-character lowercase hex SHA-256 fetched by velda-sync and compiled to native CPU machine code"
        >
          <Input
            value={artifactSha}
            onChange={(e) => patch({ artifact_sha256: e.target.value.trim().toLowerCase() })}
            placeholder="64-char hex SHA-256 of compiled container artifact"
            className="mono text-xs"
          />
        </Field>

        {selectedArtifact && (
          <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-3 flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <Box className="w-4 h-4 text-[var(--velda-accent)] shrink-0" />
              <Badge tone="blue" className="mono">
                {selectedArtifact.language}
              </Badge>
              <Badge tone="neutral" className="mono">
                hdr: {selectedArtifact.meta?.header_mode ?? 'none'}
                {selectedArtifact.meta?.header_max_bytes ? `(${selectedArtifact.meta.header_max_bytes}B)` : ''}
              </Badge>
              <Badge tone="purple" className="mono">
                body: {selectedArtifact.meta?.body_mode ?? 'none'}
                {selectedArtifact.meta?.body_max_bytes ? `(${selectedArtifact.meta.body_max_bytes}B)` : ''}
              </Badge>
            </div>
            <span className="mono text-[11px] text-slate-500 dark:text-[#8E95A5]">
              {formatBytes(selectedArtifact.compressed_size_bytes)} zstd / {formatBytes(selectedArtifact.raw_size_bytes)}{' '}
              raw
            </span>
          </div>
        )}
      </SubSection>

      <SubSection
        title="2. Environment Variables & End-to-End Sealed Secrets"
        description="Baked directly into each container's read-only RAM rodata on velda-edge (~1 ns, 0 hostcall). Secrets are write-only, stored encrypted via secretbox, and travel as edge:v1 ciphertext over Sync (zero plaintext on disk)."
      >
        <Field label="Environment Variables (ctx.env)">
          <KvMapEditor
            value={env}
            onChange={(next) => patch({ env: next })}
            keyPlaceholder="APP_ENV"
            valPlaceholder="production"
          />
        </Field>
        <Field
          label="Encrypted Secrets (ctx.secret — write-only)"
          hint="Requires VELDA_EDGE_SEAL_KEY configured on Control Plane & velda-edge nodes"
        >
          <WriteOnlySecretsEditor value={secrets} onChange={(next) => patch({ secrets: next })} />
        </Field>
      </SubSection>

      <SubSection
        title="3. Arena Limits, Fuel-Slice Preemption & Static Params"
        description="Lightweight containers (max_fuel <= slice_fuel) run inline synchronously; heavy containers yield cooperatively per fuel-slice on a per-core u64 slot pool (returns 429 on exhaustion, LRU reclaims idle pages)."
      >
        <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
          <Field label="Max RODATA (bytes)" hint="4 KiB step">
            <NumberInput
              value={maxRodataBytes}
              onChange={(v) => patch({ max_rodata_bytes: v ?? 262144 })}
              min={4096}
              max={4194304}
              step={4096}
            />
          </Field>
          <Field label="Max Stack (bytes)" hint="4 KiB step">
            <NumberInput
              value={maxStackBytes}
              onChange={(v) => patch({ max_stack_bytes: v ?? 65536 })}
              min={4096}
              max={1048576}
              step={4096}
            />
          </Field>
          <Field label="Max Heap (bytes)" hint="4 KiB step">
            <NumberInput
              value={maxHeapBytes}
              onChange={(v) => patch({ max_heap_bytes: v ?? 1048576 })}
              min={4096}
              max={16777216}
              step={4096}
            />
          </Field>
          <Field label="Max Log Buffer (bytes)" hint="0 = off, 4 KiB step">
            <NumberInput
              value={maxLogBytes}
              onChange={(v) => patch({ max_log_bytes: v ?? 4096 })}
              min={0}
              max={65536}
              step={4096}
            />
          </Field>
          <Field label="Max Call Depth" hint="4..256">
            <NumberInput
              value={maxCallDepth}
              onChange={(v) => patch({ max_call_depth: v ?? 64 })}
              min={4}
              max={256}
            />
          </Field>
          <Field label="Max Fuel" hint="Total CPU budget">
            <NumberInput
              value={maxFuel}
              onChange={(v) => patch({ max_fuel: v ?? 100000 })}
              min={1000}
              max={50000000}
            />
          </Field>
          <Field label="Slice Fuel" hint="Yield quantum">
            <NumberInput
              value={sliceFuel}
              onChange={(v) => patch({ slice_fuel: v ?? 50000 })}
              min={1000}
              max={50000000}
            />
          </Field>
          <Field label="Concurrency / Core" hint="1..64 u64 slots">
            <NumberInput
              value={maxConcurrencyPerCore}
              onChange={(v) => patch({ max_concurrency_per_core: v ?? 8 })}
              min={1}
              max={64}
            />
          </Field>
          <Field label="Idle LRU TTL (ms)" hint="Page reclaim">
            <NumberInput
              value={idleTtlMs}
              onChange={(v) => patch({ idle_ttl_ms: v ?? 60000 })}
              min={0}
              max={86400000}
            />
          </Field>
          <Field label="Max Code (bytes)" hint="4 KiB step">
            <NumberInput
              value={maxCodeBytes}
              onChange={(v) => patch({ max_code_bytes: v ?? 1048576 })}
              min={4096}
              max={4194304}
              step={4096}
            />
          </Field>
          <Field label="Trap Fail Mode">
            <Select value={failMode} onChange={(e) => patch({ fail_mode: e.target.value })}>
              <option value="fail_closed">fail_closed (500 on trap)</option>
              <option value="fail_open">fail_open (continue)</option>
            </Select>
          </Field>
        </div>

        <Field label="Static Runtime Params (readable via ctx.param)">
          <KvMapEditor
            value={params}
            onChange={(next) => patch({ params: next })}
            keyPlaceholder="param key (e.g. env)"
            valPlaceholder="value (e.g. prod)"
          />
        </Field>
      </SubSection>
    </div>
  );
}

export const customContainerPlugin: PluginDefinition = {
  kind: 'custom_container',
  name: 'Velda Container Plugin',
  phase: 'custom',
  category: 'Custom',
  description:
    'Executes an isolated Velda Container artifact compiled to native machine code per edge CPU on ArenaRegion (0 WASI, 0 FD/socket, fuel-slice cooperative preemption). Attachable to any phase in FIFO order.',
  defaultId: 'custom-container-filter',
  defaultConfig: {
    artifact_sha256: '',
    task_weight: 0,
    run_in_background: false,
    fail_mode: 'fail_closed',
    params: {},
    env: {},
    secrets: {},
    max_rodata_bytes: 262144,
    max_stack_bytes: 65536,
    max_heap_bytes: 1048576,
    max_log_bytes: 4096,
    max_call_depth: 64,
    max_fuel: 100000,
    slice_fuel: 50000,
    max_concurrency_per_core: 8,
    idle_ttl_ms: 60000,
    max_code_bytes: 1048576,
  },
  summarize: (cfg) => {
    const sha = asString(cfg.artifact_sha256);
    const fuel = asNumber(cfg.max_fuel, 100000);
    const slice = asNumber(cfg.slice_fuel, 50000);
    const stackKb = Math.round(asNumber(cfg.max_stack_bytes, 65536) / 1024);
    const heapKb = Math.round(asNumber(cfg.max_heap_bytes, 1048576) / 1024);
    const mode = asString(cfg.fail_mode, 'fail_closed');
    const secCount = Object.keys(asStringMap(cfg.secrets)).length;
    const slicedTag = fuel > slice ? ` · slice ${slice.toLocaleString()}` : '';
    const secTag = secCount > 0 ? ` · ${secCount} secrets` : '';
    return `${sha ? `${sha.slice(0, 10)}…` : 'no artifact'} · ${stackKb}K/${heapKb}K · fuel ${fuel.toLocaleString()}${slicedTag}${secTag} · ${mode}`;
  },
  Form: CustomContainerForm,
};
