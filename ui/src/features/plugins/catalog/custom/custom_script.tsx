import { useState, type ChangeEvent } from 'react';
import { CheckCircle2, FileCode2, Upload, XCircle } from 'lucide-react';
import { apiRequest } from '../../../../api/client';
import { Badge, Field, Input, Select } from '../../../../components/ui';
import { SealedEnvEditor } from '../../../containers/SealedEnvEditor';
import { formatBytes, type UploadArtifactResult, type VeldaMeta } from '../../../containers/types';
import { NumberInput, SubSection } from '../../editors';
import {
  asNumber,
  asString,
  asStringMap,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

function CustomScriptForm({ config, onChange }: PluginFormProps) {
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
  const env = asStringMap(config.env);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const [uploading, setUploading] = useState(false);
  const [uploadErr, setUploadErr] = useState<string | null>(null);
  const [uploadedMeta, setUploadedMeta] = useState<{
    filename: string;
    meta?: VeldaMeta;
    rawBytes?: number;
    zstdBytes?: number;
  } | null>(null);

  const handleScriptUpload = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    setUploading(true);
    setUploadErr(null);

    const reader = new FileReader();
    reader.onload = async () => {
      try {
        const bytes = new Uint8Array(reader.result as ArrayBuffer);
        let bin = '';
        for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
        const res = await apiRequest<UploadArtifactResult>('/api/v1/plugins/scripts/upload', {
          method: 'POST',
          body: {
            wasm_base64: btoa(bin),
            filename: file.name,
            language: 'wasm',
            source: 'upload',
          },
        });
        if (!res.ok || !res.sha256) {
          setUploadErr(res.error || 'Script validation failed (missing velda_meta directive)');
        } else {
          patch({ artifact_sha256: res.sha256 });
          setUploadedMeta({
            filename: file.name,
            meta: res.meta,
            rawBytes: res.raw_size_bytes,
            zstdBytes: res.compressed_size_bytes,
          });
        }
      } catch (err) {
        setUploadErr(err instanceof Error ? err.message : 'Upload failed');
      } finally {
        setUploading(false);
      }
    };
    reader.readAsArrayBuffer(file);
  };

  return (
    <div className="space-y-4">
      <SubSection
        title="1. Script Binary (.wasm with velda_meta directive)"
        description="Upload a compiled .wasm middleware script directly here. The binary must embed a velda_meta directive declaring its exact header/body access contract so Gateway routes preserve zero-copy passthrough."
      >
        <div className="flex flex-wrap items-center gap-3">
          <label className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-3 py-1.5 text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] hover:border-[var(--velda-accent)] cursor-pointer">
            <Upload className="w-3.5 h-3.5 text-[var(--velda-accent)]" />
            <span>{uploading ? 'Validating .wasm…' : 'Upload .wasm Script'}</span>
            <input
              type="file"
              accept=".wasm,application/wasm"
              disabled={uploading}
              onChange={handleScriptUpload}
              className="hidden"
            />
          </label>
          {uploadedMeta && (
            <div className="flex flex-wrap items-center gap-1.5 text-xs">
              <CheckCircle2 className="w-3.5 h-3.5 text-emerald-500" />
              <span className="mono font-medium">{uploadedMeta.filename}</span>
              {uploadedMeta.meta?.header_mode && (
                <Badge tone="neutral" className="mono">
                  hdr:{uploadedMeta.meta.header_mode}
                  {uploadedMeta.meta.header_max_bytes ? `(${uploadedMeta.meta.header_max_bytes}B)` : ''}
                </Badge>
              )}
              {uploadedMeta.meta?.body_mode && (
                <Badge tone="purple" className="mono">
                  body:{uploadedMeta.meta.body_mode}
                  {uploadedMeta.meta.body_max_bytes ? `(${uploadedMeta.meta.body_max_bytes}B)` : ''}
                </Badge>
              )}
              {uploadedMeta.zstdBytes ? (
                <span className="mono text-[11px] text-slate-500">{formatBytes(uploadedMeta.zstdBytes)} zstd</span>
              ) : null}
            </div>
          )}
        </div>

        {uploadErr && (
          <div className="rounded-md border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-xs text-rose-700 dark:text-rose-300 flex items-center gap-2">
            <XCircle className="w-3.5 h-3.5 shrink-0" />
            <span>{uploadErr}</span>
          </div>
        )}

        <Field
          label="Script Artifact SHA-256"
          required
          hint="Auto-populated on upload, or paste a 64-character lowercase hex SHA-256"
        >
          <div className="flex items-center gap-2">
            <FileCode2 className="w-4 h-4 text-slate-400 shrink-0" />
            <Input
              value={artifactSha}
              onChange={(e) => patch({ artifact_sha256: e.target.value.trim().toLowerCase() })}
              placeholder="64-char hex SHA-256"
              className="mono text-xs"
            />
          </div>
        </Field>
      </SubSection>

      <SubSection
        title="2. Environment Variables"
        description='All values are write-only and end-to-end sealed. Readable inside script code via ctx.env("KEY").'
      >
        <SealedEnvEditor value={env} onChange={(next) => patch({ env: next })} />
      </SubSection>

      <SubSection
        title="3. Arena Limits & Execution Policy"
        description="Lightweight scripts (max_fuel <= slice_fuel) run inline synchronously; heavy scripts yield cooperatively per fuel-slice on a per-core slot pool."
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
      </SubSection>
    </div>
  );
}

export const customScriptPlugin: PluginDefinition = {
  kind: 'custom_script',
  name: 'Custom Script (.wasm Filter)',
  phase: 'custom',
  category: 'Custom',
  description:
    'Isolated .wasm middleware filter with mandatory embedded velda_meta directive (zero-copy passthrough capable, attachable to any request/response/background phase).',
  defaultId: 'custom-script-filter',
  defaultConfig: {
    artifact_sha256: '',
    task_weight: 0,
    run_in_background: false,
    fail_mode: 'fail_closed',
    env: {},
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
    const envCount = Object.keys(asStringMap(cfg.env)).length;
    const slicedTag = fuel > slice ? ` · slice ${slice.toLocaleString()}` : '';
    const envTag = envCount > 0 ? ` · ${envCount} env` : '';
    return `${sha ? `${sha.slice(0, 10)}…` : 'no script'} · ${stackKb}K/${heapKb}K · fuel ${fuel.toLocaleString()}${slicedTag}${envTag} · ${mode}`;
  },
  Form: CustomScriptForm,
};
