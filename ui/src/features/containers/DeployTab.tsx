import { useState, type ChangeEvent } from 'react';
import { Link } from 'react-router-dom';
import {
  CheckCircle2,
  Copy,
  GitBranch,
  KeyRound,
  Play,
  Plus,
  ShieldCheck,
  Terminal,
  Upload,
  XCircle,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import { Badge, Button, Field, Input, Panel, Select } from '../../components/ui';
import {
  BODY_CONTRACTS,
  HEADER_CONTRACTS,
  formatBytes,
  type UploadArtifactResult,
} from './types';

interface DeployTabProps {
  canWrite: boolean;
  onArtifactStored: (sha: string) => void;
  onSimulateArtifact: (sha: string) => void;
  onBindPlugin: (sha: string) => void;
}

export function DeployTab({
  canWrite,
  onArtifactStored,
  onSimulateArtifact,
  onBindPlugin,
}: DeployTabProps) {
  // Upload .wasm state
  const [wasmFile, setWasmFile] = useState<File | null>(null);
  const [wasmBase64, setWasmBase64] = useState('');
  const [veldaToml, setVeldaToml] = useState('');
  const [headerContract, setHeaderContract] = useState('');
  const [bodyContract, setBodyContract] = useState('');
  const [language, setLanguage] = useState('wasm');
  const [uploading, setUploading] = useState(false);

  // Import from GitHub Release state
  const [ghRepo, setGhRepo] = useState('');
  const [ghTag, setGhTag] = useState('latest');
  const [ghAsset, setGhAsset] = useState('');
  const [ghSha, setGhSha] = useState('');
  const [ghToken, setGhToken] = useState('');
  const [ghHeaderContract, setGhHeaderContract] = useState('');
  const [ghBodyContract, setGhBodyContract] = useState('');
  const [importing, setImporting] = useState(false);

  // Result & feedback
  const [result, setResult] = useState<UploadArtifactResult | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const origin = typeof window !== 'undefined' ? window.location.origin : 'https://velda-cp.example.com';

  const copySnippet = (key: string, text: string) => {
    void navigator.clipboard.writeText(text);
    setCopiedKey(key);
    setTimeout(() => setCopiedKey(null), 1500);
  };

  const handleFileChange = (e: ChangeEvent<HTMLInputElement>) => {
    const f = e.target.files?.[0];
    if (!f) return;
    setWasmFile(f);
    setErrorMsg(null);
    setResult(null);
    const reader = new FileReader();
    reader.onload = () => {
      const buf = reader.result as ArrayBuffer;
      const bytes = new Uint8Array(buf);
      let bin = '';
      for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
      setWasmBase64(btoa(bin));
    };
    reader.readAsArrayBuffer(f);
  };

  const handleUpload = async () => {
    if (!wasmBase64 || !wasmFile) return;
    setUploading(true);
    setErrorMsg(null);
    setResult(null);
    try {
      const contract =
        headerContract || bodyContract
          ? { header: headerContract || 'none', body: bodyContract || 'none' }
          : undefined;
      const res = await apiRequest<UploadArtifactResult>('/api/v1/containers/artifacts', {
        method: 'POST',
        body: {
          wasm_base64: wasmBase64,
          filename: wasmFile.name,
          velda_toml: veldaToml.trim() || undefined,
          contract,
          language,
          source: 'upload',
        },
      });
      setResult(res);
      if (res.ok && res.sha256) {
        onArtifactStored(res.sha256);
      } else if (res.error) {
        setErrorMsg(res.error);
      }
    } catch (e) {
      setErrorMsg(e instanceof Error ? e.message : 'Upload failed');
    } finally {
      setUploading(false);
    }
  };

  const handleImportRelease = async () => {
    if (!ghRepo.trim()) return;
    setImporting(true);
    setErrorMsg(null);
    setResult(null);
    try {
      const contract =
        ghHeaderContract || ghBodyContract
          ? { header: ghHeaderContract || 'none', body: ghBodyContract || 'none' }
          : undefined;
      const res = await apiRequest<UploadArtifactResult>('/api/v1/containers/import-release', {
        method: 'POST',
        body: {
          repo: ghRepo.trim(),
          tag: ghTag.trim() || 'latest',
          asset_name: ghAsset.trim() || undefined,
          expected_sha256: ghSha.trim().toLowerCase() || undefined,
          github_token: ghToken.trim() || undefined,
          contract,
        },
      });
      setResult(res);
      if (res.ok && res.sha256) {
        setGhToken('');
        onArtifactStored(res.sha256);
      } else if (res.error) {
        setErrorMsg(res.error);
      }
    } catch (e) {
      setErrorMsg(e instanceof Error ? e.message : 'GitHub Release import failed');
    } finally {
      setImporting(false);
    }
  };

  const ghActionsYaml = `name: Deploy Velda Container
on:
  push:
    branches: [main]

jobs:
  build-and-push:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Build .wasm artifact
        run: cargo build --target wasm32-unknown-unknown --release
      - name: Push artifact to Velda Control Plane
        run: |
          curl -fsS -X POST "${origin}/api/v1/containers/artifacts" \\
            -H "X-Velda-Api-Key: \${{ secrets.VELDA_API_KEY }}" \\
            -H "X-Velda-Api-Secret: \${{ secrets.VELDA_API_SECRET }}" \\
            -F "file=@target/wasm32-unknown-unknown/release/worker.wasm" \\
            -F "velda_toml=<velda.toml" \\
            -F "language=rust" \\
            -F "git_repo=\${{ github.repository }}" \\
            -F "git_ref=\${{ github.ref_name }}" \\
            -F "git_commit=\${{ github.sha }}" \\
            -F "ci_run_url=\${{ github.server_url }}/\${{ github.repository }}/actions/runs/\${{ github.run_id }}"`;

  return (
    <div className="space-y-4">
      <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/80 dark:bg-[#141619] px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2 text-xs">
        <div className="flex items-center gap-2 text-slate-700 dark:text-[#C7CDD6]">
          <ShieldCheck className="w-4 h-4 text-emerald-500 shrink-0" />
          <span>
            Build your <code className="mono">.wasm</code> artifact in Git CI or locally, then upload or pull it here.
            Control Plane validates statically without running build scripts or requiring compiler toolchains.
          </span>
        </div>
        <div className="flex items-center gap-1.5">
          <Badge tone="emerald">Zero Build Surface</Badge>
          <Badge tone="blue">Immutable SHA-256</Badge>
        </div>
      </div>

      {errorMsg && (
        <div className="rounded-md border border-rose-500/40 bg-rose-500/10 px-3.5 py-2.5 text-xs text-rose-700 dark:text-rose-300 flex items-center gap-2">
          <XCircle className="w-4 h-4 shrink-0" />
          <span>{errorMsg}</span>
        </div>
      )}

      {result?.ok && result.sha256 && (
        <div className="rounded-md border border-emerald-500/40 bg-emerald-500/10 px-4 py-3 flex flex-wrap items-center justify-between gap-3 text-xs">
          <div className="space-y-1 min-w-0">
            <div className="flex items-center gap-2 font-medium text-emerald-700 dark:text-emerald-300">
              <CheckCircle2 className="w-4 h-4 shrink-0" />
              <span>Validated & stored immutable artifact</span>
              <Badge tone="neutral" className="mono">
                {formatBytes(result.raw_size_bytes)} → {formatBytes(result.compressed_size_bytes)} zstd
              </Badge>
              {result.meta?.header_mode && (
                <Badge tone="blue" className="mono">
                  hdr:{result.meta.header_mode} / body:{result.meta.body_mode}
                </Badge>
              )}
            </div>
            <div className="mono text-[11px] text-slate-700 dark:text-[#C7CDD6] break-all">
              SHA-256: {result.sha256}
            </div>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <Button size="sm" variant="secondary" onClick={() => onSimulateArtifact(result.sha256!)}>
              <Play className="w-3.5 h-3.5" /> Simulate
            </Button>
            <Button size="sm" variant="primary" onClick={() => onBindPlugin(result.sha256!)}>
              <Plus className="w-3.5 h-3.5" /> Bind to Plugin
            </Button>
          </div>
        </div>
      )}

      <div className="grid grid-cols-1 xl:grid-cols-2 gap-4">
        <Panel title="Upload .wasm Artifact" subtitle="Upload a pre-compiled .wasm binary directly from your machine.">
          <div className="space-y-3">
            <Field label=".wasm Binary" required hint="Max 16 MiB · Validated statically on upload">
              <input
                type="file"
                accept=".wasm,application/wasm"
                disabled={!canWrite}
                onChange={handleFileChange}
                className="block w-full text-xs text-slate-600 dark:text-[#C7CDD6] file:mr-3 file:py-1.5 file:px-3 file:rounded file:border file:border-[#DCE1E7] dark:file:border-[#2C3235] file:text-xs file:font-medium file:bg-slate-50 dark:file:bg-[#1C1F23] file:text-[#24292E] dark:file:text-[#F0F2F5] hover:file:border-[var(--velda-accent)]"
              />
              {wasmFile && (
                <p className="mt-1 text-[11px] mono text-slate-500 dark:text-[#8E95A5]">
                  Selected: {wasmFile.name} ({formatBytes(wasmFile.size)})
                </p>
              )}
            </Field>

            <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
              <Field label="Header Contract" hint="If not embedded">
                <Select value={headerContract} onChange={(e) => setHeaderContract(e.target.value)}>
                  {HEADER_CONTRACTS.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </Select>
              </Field>
              <Field label="Body Contract" hint="If not embedded">
                <Select value={bodyContract} onChange={(e) => setBodyContract(e.target.value)}>
                  {BODY_CONTRACTS.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </Select>
              </Field>
              <Field label="Source Language Label">
                <Select value={language} onChange={(e) => setLanguage(e.target.value)}>
                  <option value="wasm">wasm</option>
                  <option value="rust">rust</option>
                  <option value="go">go (tinygo)</option>
                  <option value="zig">zig</option>
                  <option value="c">c</option>
                  <option value="assemblyscript">assemblyscript</option>
                </Select>
              </Field>
            </div>

            <Field label="Optional velda.toml" hint="Overrides contract & default limits if pasted">
              <textarea
                rows={3}
                value={veldaToml}
                onChange={(e) => setVeldaToml(e.target.value)}
                placeholder={'[contract]\nheader = "ref_mut"\nbody = "none"'}
                className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-2.5 py-1.5 mono text-xs text-[#24292E] dark:text-[#F0F2F5] focus:outline-none focus:border-[var(--velda-accent)]"
              />
            </Field>

            <div className="flex justify-end">
              <Button
                variant="primary"
                disabled={!canWrite || !wasmBase64 || uploading}
                onClick={() => void handleUpload()}
              >
                <Upload className="w-3.5 h-3.5" />
                {uploading ? 'Validating & Storing…' : 'Upload & Validate .wasm'}
              </Button>
            </div>
          </div>
        </Panel>

        <Panel
          title="Import from GitHub Release"
          subtitle="Pull a pre-built .wasm asset directly from a GitHub Release tag over HTTPS."
        >
          <div className="space-y-3">
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
              <div className="sm:col-span-2">
                <Field label="Repository (owner/repo)" required>
                  <Input
                    value={ghRepo}
                    onChange={(e) => setGhRepo(e.target.value)}
                    placeholder="acme/velda-workers"
                    className="mono text-xs"
                  />
                </Field>
              </div>
              <Field label="Release Tag">
                <Input
                  value={ghTag}
                  onChange={(e) => setGhTag(e.target.value)}
                  placeholder="latest or v1.2.0"
                  className="mono text-xs"
                />
              </Field>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              <Field label="Asset Filename" hint="Blank = first .wasm asset">
                <Input
                  value={ghAsset}
                  onChange={(e) => setGhAsset(e.target.value)}
                  placeholder="worker.wasm"
                  className="mono text-xs"
                />
              </Field>
              <Field label="Expected SHA-256" hint="Optional checksum verification">
                <Input
                  value={ghSha}
                  onChange={(e) => setGhSha(e.target.value)}
                  placeholder="64-char hex checksum"
                  className="mono text-xs"
                />
              </Field>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              <Field label="Header Contract" hint="If not embedded">
                <Select value={ghHeaderContract} onChange={(e) => setGhHeaderContract(e.target.value)}>
                  {HEADER_CONTRACTS.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </Select>
              </Field>
              <Field label="Body Contract" hint="If not embedded">
                <Select value={ghBodyContract} onChange={(e) => setGhBodyContract(e.target.value)}>
                  {BODY_CONTRACTS.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </Select>
              </Field>
            </div>

            <Field label="GitHub Token (private repo only)" hint="Used once for download, never stored">
              <Input
                type="password"
                value={ghToken}
                onChange={(e) => setGhToken(e.target.value)}
                placeholder="ghp_… (leave empty for public releases)"
                className="mono text-xs"
              />
            </Field>

            <div className="flex justify-end">
              <Button
                variant="primary"
                disabled={!canWrite || !ghRepo.trim() || importing}
                onClick={() => void handleImportRelease()}
              >
                <GitBranch className="w-3.5 h-3.5" />
                {importing ? 'Fetching Release…' : 'Pull Release .wasm'}
              </Button>
            </div>
          </div>
        </Panel>
      </div>

      <Panel
        title="Git CI Push Integration (GitHub Actions / GitLab CI)"
        subtitle="Build in your CI pipeline and push the compiled .wasm artifact directly to Control Plane using a scoped API Token."
        actions={
          <div className="flex items-center gap-2">
            <Link
              to="/access"
              className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-2.5 py-1 text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] hover:border-[var(--velda-accent)]"
            >
              <KeyRound className="w-3.5 h-3.5 text-[var(--velda-accent)]" />
              Create API Token (containers:write)
            </Link>
            <Button size="sm" variant="secondary" onClick={() => copySnippet('gh-yaml', ghActionsYaml)}>
              <Copy className="w-3.5 h-3.5" />
              {copiedKey === 'gh-yaml' ? 'Copied' : 'Copy Workflow'}
            </Button>
          </div>
        }
      >
        <div className="space-y-2">
          <div className="flex items-center gap-2 text-[11px] text-slate-500 dark:text-[#8E95A5]">
            <Terminal className="w-3.5 h-3.5" />
            <code className="mono">.github/workflows/velda-deploy.yml</code>
            <span>· Endpoint:</span>
            <code className="mono text-[#24292E] dark:text-[#F0F2F5]">POST {origin}/api/v1/containers/artifacts</code>
          </div>
          <pre className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-950 text-slate-100 p-3 text-[11px] mono overflow-x-auto leading-relaxed">
            {ghActionsYaml}
          </pre>
        </div>
      </Panel>
    </div>
  );
}
