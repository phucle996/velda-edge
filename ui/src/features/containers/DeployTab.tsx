import { useState, type ChangeEvent } from 'react';
import { Link } from 'react-router-dom';
import {
  CheckCircle2,
  Copy,
  KeyRound,
  Play,
  Plus,
  Rocket,
  Terminal,
  XCircle,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import { Badge, Button, Field, Panel } from '../../components/ui';
import { formatBytes, type UploadArtifactResult } from './types';

interface DeployTabProps {
  canWrite: boolean;
  onArtifactStored: (sha: string) => void;
  onSimulateArtifact: (sha: string) => void;
  onCreateContainer: (sha: string) => void;
}

export function DeployTab({
  canWrite,
  onArtifactStored,
  onSimulateArtifact,
  onCreateContainer,
}: DeployTabProps) {
  const [wasmFile, setWasmFile] = useState<File | null>(null);
  const [wasmBase64, setWasmBase64] = useState('');
  const [deploying, setDeploying] = useState(false);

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

  const handleDeploy = async () => {
    if (!wasmBase64 || !wasmFile) return;
    setDeploying(true);
    setErrorMsg(null);
    setResult(null);
    try {
      const res = await apiRequest<UploadArtifactResult>('/api/v1/containers/artifacts', {
        method: 'POST',
        body: {
          wasm_base64: wasmBase64,
          filename: wasmFile.name,
          language: 'wasm',
          source: 'deploy',
        },
      });
      setResult(res);
      if (res.ok && res.sha256) {
        onArtifactStored(res.sha256);
      } else if (res.error) {
        setErrorMsg(res.error);
      }
    } catch (e) {
      setErrorMsg(e instanceof Error ? e.message : 'Deploy failed');
    } finally {
      setDeploying(false);
    }
  };

  const ghActionsYaml = `name: Deploy Velda Container
on:
  push:
    branches: [main]

jobs:
  build-and-deploy:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Build .wasm artifact
        run: cargo build --target wasm32-unknown-unknown --release
      - name: Deploy artifact to Velda Control Plane
        run: |
          curl -fsS -X POST "${origin}/api/v1/containers/artifacts" \\
            -H "X-Velda-Api-Key: \${{ secrets.VELDA_API_KEY }}" \\
            -H "X-Velda-Api-Secret: \${{ secrets.VELDA_API_SECRET }}" \\
            -F "file=@target/wasm32-unknown-unknown/release/worker.wasm" \\
            -F "git_repo=\${{ github.repository }}" \\
            -F "git_ref=\${{ github.ref_name }}" \\
            -F "git_commit=\${{ github.sha }}" \\
            -F "ci_run_url=\${{ github.server_url }}/\${{ github.repository }}/actions/runs/\${{ github.run_id }}"`;

  return (
    <div className="space-y-4">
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
              <span>Deployed & validated immutable artifact</span>
              <Badge tone="neutral" className="mono">
                {formatBytes(result.raw_size_bytes)} → {formatBytes(result.compressed_size_bytes)} zstd
              </Badge>
            </div>
            <div className="mono text-[11px] text-slate-700 dark:text-[#C7CDD6] break-all">
              SHA-256: {result.sha256}
            </div>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <Button size="sm" variant="secondary" onClick={() => onSimulateArtifact(result.sha256!)}>
              <Play className="w-3.5 h-3.5" /> Simulate
            </Button>
            <Button size="sm" variant="primary" onClick={() => onCreateContainer(result.sha256!)}>
              <Plus className="w-3.5 h-3.5" /> Create Container
            </Button>
          </div>
        </div>
      )}

      <Panel
        title="Deploy .wasm Artifact"
        subtitle="Deploy a compiled .wasm binary directly from your machine to the Control Plane registry."
      >
        <div className="space-y-3">
          <Field label=".wasm Binary" required hint="Max 16 MiB · Validated & compressed statically on deploy">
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

          <div className="flex justify-end">
            <Button
              variant="primary"
              disabled={!canWrite || !wasmBase64 || deploying}
              onClick={() => void handleDeploy()}
            >
              <Rocket className="w-3.5 h-3.5" />
              {deploying ? 'Deploying…' : 'Deploy .wasm'}
            </Button>
          </div>
        </div>
      </Panel>

      <Panel
        title="CI/CD Deploy Integration (GitHub Actions / GitLab CI)"
        subtitle="Build in your CI pipeline and deploy the compiled .wasm artifact via API using a scoped API Key."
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
