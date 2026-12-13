import { useRef, useState, type ChangeEvent } from 'react';
import { toast } from 'sonner';
import {
  CheckCircle2,
  Copy,
  ExternalLink,
  GitBranch,
  Package,
  Play,
  Rocket,
  Trash2,
  Upload,
  XCircle,
} from 'lucide-react';
import { apiRequest, copyToClipboard } from '../../api/client';
import { Badge, Button, ConfirmDialog, Field, Panel } from '../../components/ui';
import { formatBytes, type ArtifactMetaItem, type UploadArtifactResult } from './types';

interface ArtifactsTabProps {
  canWrite: boolean;
  artifacts: ArtifactMetaItem[];
  containersByArtifact: Map<string, string[]>;
  onArtifactStored: (sha: string) => void;
  onArtifactDeleted: (sha: string) => void;
  onSimulateArtifact: (sha: string) => void;
  onDeployArtifact: (sha: string) => void;
}

function sourceBadge(src?: string) {
  switch (src) {
    case 'ci_push':
      return <Badge tone="blue">API Push</Badge>;
    default:
      return <Badge tone="neutral">Upload</Badge>;
  }
}

export function ArtifactsTab({
  canWrite,
  artifacts,
  containersByArtifact,
  onArtifactStored,
  onArtifactDeleted,
  onSimulateArtifact,
  onDeployArtifact,
}: ArtifactsTabProps) {
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const [wasmFile, setWasmFile] = useState<File | null>(null);
  const [wasmBase64, setWasmBase64] = useState('');
  const [uploading, setUploading] = useState(false);
  const [result, setResult] = useState<UploadArtifactResult | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [copiedSha, setCopiedSha] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ArtifactMetaItem | null>(null);

  const handleCopy = async (sha: string) => {
    const ok = await copyToClipboard(sha);
    if (ok) {
      setCopiedSha(sha);
      setTimeout(() => setCopiedSha(null), 1500);
    } else {
      toast.error('Copy failed — select and copy manually');
    }
  };

  const handleFileChange = (e: ChangeEvent<HTMLInputElement>) => {
    const f = e.target.files?.[0];
    if (!f) return;
    setWasmFile(f);
    setErrorMsg(null);
    setResult(null);
    const reader = new FileReader();
    reader.onload = () => {
      const bytes = new Uint8Array(reader.result as ArrayBuffer);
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
      const res = await apiRequest<UploadArtifactResult>('/api/v1/containers/artifacts', {
        method: 'POST',
        body: {
          wasm_base64: wasmBase64,
          filename: wasmFile.name,
          language: 'wasm',
          source: 'upload',
        },
      });
      setResult(res);
      if (res.ok && res.sha256) {
        setWasmFile(null);
        setWasmBase64('');
        if (fileInputRef.current) fileInputRef.current.value = '';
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

  const handleDelete = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/containers/artifacts/${encodeURIComponent(deleteTarget.sha256)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted artifact ${deleteTarget.sha256.slice(0, 12)}…`);
      onArtifactDeleted(deleteTarget.sha256);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete artifact');
    } finally {
      setDeleteTarget(null);
    }
  };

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
              <span>Uploaded & stored immutable artifact</span>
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
            <Button size="sm" variant="primary" onClick={() => onDeployArtifact(result.sha256!)}>
              <Rocket className="w-3.5 h-3.5" /> Deploy Artifact
            </Button>
          </div>
        </div>
      )}

      {canWrite && (
        <Panel
          title="Upload .wasm Artifact"
          subtitle="Upload a compiled .wasm binary to the immutable registry. Once stored, select it in the Deploy tab to run."
        >
          <div className="flex flex-col sm:flex-row sm:items-end gap-3">
            <div className="flex-1 min-w-0">
              <Field label=".wasm Binary" required hint="Max 16 MiB · Validated & zstd-compressed on upload">
                <input
                  ref={fileInputRef}
                  type="file"
                  accept=".wasm,application/wasm"
                  disabled={!canWrite || uploading}
                  onChange={handleFileChange}
                  className="block w-full text-xs text-slate-600 dark:text-[#C7CDD6] file:mr-3 file:py-1.5 file:px-3 file:rounded file:border file:border-[#DCE1E7] dark:file:border-[#2C3235] file:text-xs file:font-medium file:bg-slate-50 dark:file:bg-[#1C1F23] file:text-[#24292E] dark:file:text-[#F0F2F5] hover:file:border-[var(--velda-accent)]"
                />
                {wasmFile && (
                  <p className="mt-1 text-[11px] mono text-slate-500 dark:text-[#8E95A5]">
                    Selected: {wasmFile.name} ({formatBytes(wasmFile.size)})
                  </p>
                )}
              </Field>
            </div>
            <div className="shrink-0">
              <Button
                variant="primary"
                disabled={!canWrite || !wasmBase64 || uploading}
                onClick={() => void handleUpload()}
              >
                <Upload className="w-3.5 h-3.5" />
                {uploading ? 'Uploading…' : 'Upload .wasm'}
              </Button>
            </div>
          </div>
        </Panel>
      )}

      <Panel
        title="Immutable Artifact Registry"
        subtitle="Artifacts are content-addressed by SHA-256, stored zstd-compressed, and compiled to native CPU machine code on velda-edge."
      >
        {artifacts.length === 0 ? (
          <div className="py-10 text-center space-y-2">
            <Package className="w-8 h-8 text-slate-400 mx-auto" />
            <p className="text-sm font-medium text-[#24292E] dark:text-[#F0F2F5]">No container artifacts yet</p>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5]">
              Upload a compiled <code className="mono">.wasm</code> binary above or push via{' '}
              <code className="mono">POST /api/v1/containers/artifacts</code>.
            </p>
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-xs">
              <thead>
                <tr className="border-b border-[#DCE1E7] dark:border-[#2C3235] text-left text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                  <th className="py-2 pr-3">Artifact</th>
                  <th className="py-2 pr-3">Origin</th>
                  <th className="py-2 pr-3">Size</th>
                  <th className="py-2 pr-3">Bound Containers</th>
                  <th className="py-2 pr-3">Created</th>
                  <th className="py-2 text-right">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
                {artifacts.map((a) => {
                  const bound = containersByArtifact.get(a.sha256.toLowerCase()) ?? [];
                  const prov = a.meta?.provenance;
                  return (
                    <tr key={a.sha256} className="hover:bg-slate-50/70 dark:hover:bg-[#1C1F23]/60">
                      <td className="py-2.5 pr-3">
                        <div className="mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
                          {prov?.filename || `${a.sha256.slice(0, 14)}…`}
                        </div>
                        <div className="flex items-center gap-1.5 mt-0.5">
                          <code
                            className="mono text-[10.5px] text-slate-400 dark:text-[#7D8596]"
                            title={a.sha256}
                          >
                            {a.sha256.slice(0, 12)}…
                          </code>
                          <button
                            type="button"
                            onClick={() => handleCopy(a.sha256)}
                            className="text-slate-400 hover:text-[var(--velda-accent)]"
                            title="Copy full SHA-256"
                          >
                            <Copy className="w-3 h-3" />
                          </button>
                          {copiedSha === a.sha256 && <span className="text-[10px] text-emerald-500">copied</span>}
                        </div>
                      </td>
                      <td className="py-2.5 pr-3">
                        <div className="flex flex-wrap items-center gap-1.5">
                          {sourceBadge(prov?.source)}
                          {prov?.git_repo && (
                            <span className="inline-flex items-center gap-1 mono text-[11px] text-slate-600 dark:text-[#C7CDD6]">
                              <GitBranch className="w-3 h-3" />
                              {prov.git_repo}
                              {prov.git_ref ? `@${prov.git_ref}` : ''}
                            </span>
                          )}
                          {prov?.ci_run_url && (
                            <a
                              href={prov.ci_run_url}
                              target="_blank"
                              rel="noreferrer"
                              className="text-[var(--velda-accent)] hover:underline inline-flex items-center gap-0.5"
                            >
                              <ExternalLink className="w-3 h-3" />
                            </a>
                          )}
                        </div>
                        {prov?.git_commit && (
                          <div className="mono text-[10px] text-slate-500 dark:text-[#8E95A5] mt-0.5">
                            commit {prov.git_commit.slice(0, 10)}
                          </div>
                        )}
                      </td>
                      <td className="py-2.5 pr-3 mono text-[11px] text-slate-600 dark:text-[#C7CDD6]">
                        <div>{formatBytes(a.compressed_size_bytes)} zstd</div>
                        <div className="text-slate-400">{formatBytes(a.raw_size_bytes)} raw</div>
                      </td>
                      <td className="py-2.5 pr-3">
                        {bound.length === 0 ? (
                          <span className="text-slate-400">—</span>
                        ) : (
                          <div className="flex flex-wrap gap-1">
                            {bound.map((cid) => (
                              <Badge key={cid} tone="purple" className="mono">
                                {cid}
                              </Badge>
                            ))}
                          </div>
                        )}
                      </td>
                      <td className="py-2.5 pr-3 text-[11px] text-slate-500 dark:text-[#8E95A5]">
                        <div>{a.created_by || 'system'}</div>
                        <div>{new Date(a.created_at).toLocaleString()}</div>
                      </td>
                      <td className="py-2.5 text-right">
                        <div className="inline-flex items-center gap-1">
                          <Button size="sm" variant="ghost" onClick={() => onSimulateArtifact(a.sha256)} title="Simulate">
                            <Play className="w-3.5 h-3.5" />
                          </Button>
                          {canWrite && (
                            <Button
                              size="sm"
                              variant="secondary"
                              onClick={() => onDeployArtifact(a.sha256)}
                              title="Deploy this artifact to a Container"
                            >
                              <Rocket className="w-3.5 h-3.5" /> Deploy
                            </Button>
                          )}
                          {canWrite && (
                            <Button
                              size="sm"
                              variant="ghost"
                              disabled={bound.length > 0}
                              title={bound.length > 0 ? 'Remove bound containers first' : 'Delete artifact'}
                              onClick={() => setDeleteTarget(a)}
                            >
                              <Trash2 className="w-3.5 h-3.5 text-rose-500" />
                            </Button>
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
        title="Delete Artifact?"
        message={`Delete artifact ${deleteTarget?.sha256.slice(0, 16)}… from the registry?`}
        confirmLabel="Delete Artifact"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void handleDelete()}
      />
    </div>
  );
}
