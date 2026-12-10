import { useEffect, useState, type ChangeEvent } from 'react';
import { toast } from 'sonner';
import {
  AlertTriangle,
  CheckCircle2,
  Clock,
  Code2,
  FolderArchive,
  GitBranch,
  Loader2,
  Puzzle,
  Rocket,
  ShieldCheck,
  Terminal,
} from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import {
  Badge,
  Button,
  EmptyState,
  Field,
  Input,
  Modal,
  Panel,
  Select,
  Table,
} from '../../components/ui';
import {
  BODY_CONTRACTS,
  DEPLOY_LANGUAGES,
  HEADER_CONTRACTS,
  type BuildRecord,
} from './types';

interface BuildsTabProps {
  builds: BuildRecord[];
  canWrite: boolean;
  canCreatePlugin: boolean;
  onRefresh: () => void;
  onOpenWorkspace: (sha: string) => void;
  onDeployPlugin: (sha: string) => void;
}

export function BuildsTab({
  builds,
  canWrite,
  canCreatePlugin,
  onRefresh,
  onOpenWorkspace,
  onDeployPlugin,
}: BuildsTabProps) {
  const [uploadLang, setUploadLang] = useState('rust');
  const [uploadFileName, setUploadFileName] = useState('');
  const [uploadFileBase64, setUploadFileBase64] = useState('');
  const [uploadRootDir, setUploadRootDir] = useState('');
  const [uploadBuildCmd, setUploadBuildCmd] = useState('');
  const [uploadArtifactPath, setUploadArtifactPath] = useState('');
  const [uploadHdr, setUploadHdr] = useState('ref_mut');
  const [uploadBody, setUploadBody] = useState('none');
  const [uploading, setUploading] = useState(false);

  const [gitRepo, setGitRepo] = useState('');
  const [gitRef, setGitRef] = useState('main');
  const [gitRootDir, setGitRootDir] = useState('');
  const [gitLang, setGitLang] = useState('rust');
  const [gitToken, setGitToken] = useState('');
  const [gitBuildCmd, setGitBuildCmd] = useState('');
  const [gitArtifactPath, setGitArtifactPath] = useState('');
  const [gitHdr, setGitHdr] = useState('');
  const [gitBody, setGitBody] = useState('');
  const [cloning, setCloning] = useState(false);

  const [inspectBuild, setInspectBuild] = useState<BuildRecord | null>(null);

  const hasActiveBuild = builds.some((b) => b.status === 'queued' || b.status === 'building');

  useEffect(() => {
    if (!hasActiveBuild) return;
    const timer = window.setInterval(() => {
      onRefresh();
    }, 1500);
    return () => window.clearInterval(timer);
  }, [hasActiveBuild, onRefresh]);

  const handleFilePick = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    setUploadFileName(file.name);
    const reader = new FileReader();
    reader.onload = () => {
      const buf = new Uint8Array(reader.result as ArrayBuffer);
      let bin = '';
      const chunk = 0x8000;
      for (let i = 0; i < buf.length; i += chunk) {
        bin += String.fromCharCode(...buf.subarray(i, i + chunk));
      }
      setUploadFileBase64(btoa(bin));
    };
    reader.readAsArrayBuffer(file);
  };

  const submitUpload = async () => {
    if (!canWrite) {
      toast.error('You need containers:write permission to trigger builds');
      return;
    }
    if (!uploadFileBase64) {
      toast.error('Choose a project archive (.tar.gz / .zip), source file, or pre-built binary');
      return;
    }
    setUploading(true);
    try {
      const contract =
        uploadHdr || uploadBody ? { header: uploadHdr, body: uploadBody } : undefined;
      const rec = await apiRequest<BuildRecord>('/api/v1/containers/builds/upload', {
        method: 'POST',
        body: {
          language: uploadLang,
          filename: uploadFileName,
          file_base64: uploadFileBase64,
          root_dir: uploadRootDir.trim(),
          build_cmd: uploadBuildCmd.trim(),
          artifact_path: uploadArtifactPath.trim(),
          contract,
        },
      });
      toast.success(`Upload build queued (${rec.id.slice(0, 8)}…)`);
      setUploadFileName('');
      setUploadFileBase64('');
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Upload build failed');
    } finally {
      setUploading(false);
    }
  };

  const submitGitHub = async () => {
    if (!canWrite) {
      toast.error('You need containers:write permission to trigger GitHub builds');
      return;
    }
    if (!gitRepo.trim()) {
      toast.error('GitHub repository URL is required');
      return;
    }
    setCloning(true);
    try {
      const contract = gitHdr || gitBody ? { header: gitHdr, body: gitBody } : undefined;
      const rec = await apiRequest<BuildRecord>('/api/v1/containers/builds/github', {
        method: 'POST',
        body: {
          repo_url: gitRepo.trim(),
          ref: gitRef.trim(),
          root_dir: gitRootDir.trim(),
          language: gitLang,
          github_token: gitToken.trim(),
          build_cmd: gitBuildCmd.trim(),
          artifact_path: gitArtifactPath.trim(),
          contract,
        },
      });
      toast.success(`GitHub build queued (${rec.id.slice(0, 8)}…)`);
      setGitToken('');
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'GitHub build failed');
    } finally {
      setCloning(false);
    }
  };

  const openBuildLog = async (id: string) => {
    try {
      const detail = await apiRequest<BuildRecord>(`/api/v1/containers/builds/${encodeURIComponent(id)}`);
      setInspectBuild(detail);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load build log');
    }
  };

  const statusBadge = (status: string) => {
    switch (status) {
      case 'succeeded':
        return (
          <Badge tone="emerald">
            <CheckCircle2 className="w-3 h-3" /> succeeded
          </Badge>
        );
      case 'failed':
        return (
          <Badge tone="rose">
            <AlertTriangle className="w-3 h-3" /> failed
          </Badge>
        );
      case 'building':
        return (
          <Badge tone="blue">
            <Loader2 className="w-3 h-3 animate-spin" /> building
          </Badge>
        );
      default:
        return (
          <Badge tone="amber">
            <Clock className="w-3 h-3" /> {status}
          </Badge>
        );
    }
  };

  return (
    <div className="space-y-4">
      <div className="rounded-md border border-emerald-500/25 bg-emerald-500/5 px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2 text-xs">
        <div className="flex items-center gap-2 text-[#24292E] dark:text-[#F0F2F5]">
          <ShieldCheck className="w-4 h-4 text-emerald-500 shrink-0" />
          <span>
            <strong>6-Layer Isolated Build Sandbox</strong> — builds run offline inside Linux namespaces (
            <code className="mono">bwrap --unshare-all --cap-drop ALL --clearenv</code>), read-only toolchains, and
            hard CPU/PID limits. Output is compiled to native machine code per edge CPU.
          </span>
        </div>
      </div>

      <div className="grid grid-cols-1 xl:grid-cols-2 gap-4">
        <Panel
          title="Upload Project Archive or Build Artifact"
          subtitle="Upload a .tar.gz / .zip project folder, single source file, or pre-built edge binary. Optional velda.toml manifest overrides settings."
        >
          <div className="space-y-3">
            <div className="grid grid-cols-2 gap-3">
              <Field label="Language">
                <Select value={uploadLang} onChange={(e) => setUploadLang(e.target.value)}>
                  {DEPLOY_LANGUAGES.map((l) => (
                    <option key={l.id} value={l.id}>
                      {l.label}
                    </option>
                  ))}
                </Select>
              </Field>
              <Field label="Root Directory (optional)">
                <Input
                  value={uploadRootDir}
                  onChange={(e) => setUploadRootDir(e.target.value)}
                  placeholder="e.g. functions/auth"
                  className="mono text-xs"
                />
              </Field>
            </div>

            <Field label="Project Archive / Source / Binary">
              <label className="flex flex-col items-center justify-center gap-1.5 rounded-md border border-dashed border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-4 py-6 text-xs text-slate-600 dark:text-[#8E95A5] cursor-pointer hover:border-[var(--velda-accent)]">
                <FolderArchive className="w-5 h-5" />
                <span className="font-medium">
                  {uploadFileName || 'Choose .tar.gz, .zip, source file (.rs/.go/.zig/.c), or pre-built binary'}
                </span>
                <span className="text-[11px] text-slate-400">Max 32 MiB unpacked · symlinks &amp; traversal blocked</span>
                <input
                  type="file"
                  accept=".tar.gz,.tgz,.zip,.tar,.rs,.wat,.c,.zig,.go,.ts,.wasm"
                  onChange={handleFilePick}
                  className="hidden"
                />
              </label>
            </Field>

            <div className="grid grid-cols-2 gap-3">
              <Field label="Custom Build Command (optional)" hint="Runs inside isolated sandbox">
                <Input
                  value={uploadBuildCmd}
                  onChange={(e) => setUploadBuildCmd(e.target.value)}
                  placeholder="Default per language or velda.toml"
                  className="mono text-xs"
                />
              </Field>
              <Field label="Output Binary Path (optional)">
                <Input
                  value={uploadArtifactPath}
                  onChange={(e) => setUploadArtifactPath(e.target.value)}
                  placeholder="Auto-detected if omitted"
                  className="mono text-xs"
                />
              </Field>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <Field label="Header Contract">
                <Select value={uploadHdr} onChange={(e) => setUploadHdr(e.target.value)}>
                  {HEADER_CONTRACTS.map((c) => (
                    <option key={c.value} value={c.value}>
                      {c.label}
                    </option>
                  ))}
                </Select>
              </Field>
              <Field label="Body Contract">
                <Select value={uploadBody} onChange={(e) => setUploadBody(e.target.value)}>
                  {BODY_CONTRACTS.map((c) => (
                    <option key={c.value} value={c.value}>
                      {c.label}
                    </option>
                  ))}
                </Select>
              </Field>
            </div>

            <div className="flex justify-end">
              <Button
                size="sm"
                variant="primary"
                disabled={!canWrite || uploading || !uploadFileBase64}
                onClick={() => void submitUpload()}
              >
                <Rocket className="w-3.5 h-3.5" />
                {uploading ? 'Queuing Build…' : 'Upload & Build in Sandbox'}
              </Button>
            </div>
          </div>
        </Panel>

        <Panel
          title="Import from GitHub Repository"
          subtitle="Shallow-clones branch/tag/commit, reads velda.toml if present, then builds offline inside the 6-layer sandbox."
        >
          <div className="space-y-3">
            <Field label="GitHub Repository URL" required>
              <Input
                value={gitRepo}
                onChange={(e) => setGitRepo(e.target.value)}
                placeholder="https://github.com/org/edge-worker"
                className="mono text-xs"
              />
            </Field>

            <div className="grid grid-cols-3 gap-2.5">
              <Field label="Branch / Tag">
                <Input
                  value={gitRef}
                  onChange={(e) => setGitRef(e.target.value)}
                  placeholder="main"
                  className="mono text-xs"
                />
              </Field>
              <Field label="Root Dir">
                <Input
                  value={gitRootDir}
                  onChange={(e) => setGitRootDir(e.target.value)}
                  placeholder="(repo root)"
                  className="mono text-xs"
                />
              </Field>
              <Field label="Language">
                <Select value={gitLang} onChange={(e) => setGitLang(e.target.value)}>
                  {DEPLOY_LANGUAGES.filter((l) => l.id !== 'wasm_binary').map((l) => (
                    <option key={l.id} value={l.id}>
                      {l.label}
                    </option>
                  ))}
                </Select>
              </Field>
            </div>

            <Field
              label="GitHub Token (optional, private repos only)"
              hint="Used transiently for git clone — never persisted to DB or build logs"
            >
              <Input
                type="password"
                value={gitToken}
                onChange={(e) => setGitToken(e.target.value)}
                placeholder="github_pat_… (leave blank for public repos)"
                className="mono text-xs"
              />
            </Field>

            <div className="grid grid-cols-2 gap-3">
              <Field label="Custom Build Command (optional)">
                <Input
                  value={gitBuildCmd}
                  onChange={(e) => setGitBuildCmd(e.target.value)}
                  placeholder="From velda.toml or language default"
                  className="mono text-xs"
                />
              </Field>
              <Field label="Output Binary Path (optional)">
                <Input
                  value={gitArtifactPath}
                  onChange={(e) => setGitArtifactPath(e.target.value)}
                  placeholder="Auto-detected if omitted"
                  className="mono text-xs"
                />
              </Field>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <Field label="Header Contract (if no velda.toml)">
                <Select value={gitHdr} onChange={(e) => setGitHdr(e.target.value)}>
                  {HEADER_CONTRACTS.map((c) => (
                    <option key={c.value} value={c.value}>
                      {c.label}
                    </option>
                  ))}
                </Select>
              </Field>
              <Field label="Body Contract (if no velda.toml)">
                <Select value={gitBody} onChange={(e) => setGitBody(e.target.value)}>
                  {BODY_CONTRACTS.map((c) => (
                    <option key={c.value} value={c.value}>
                      {c.label}
                    </option>
                  ))}
                </Select>
              </Field>
            </div>

            <div className="flex justify-end">
              <Button
                size="sm"
                variant="primary"
                disabled={!canWrite || cloning || !gitRepo.trim()}
                onClick={() => void submitGitHub()}
              >
                <GitBranch className="w-3.5 h-3.5" />
                {cloning ? 'Queuing Clone…' : 'Clone & Build in Sandbox'}
              </Button>
            </div>
          </div>
        </Panel>
      </div>

      <Panel
        title="Build History"
        actions={
          hasActiveBuild ? (
            <span className="inline-flex items-center gap-1.5 text-xs text-[var(--velda-accent)]">
              <Loader2 className="w-3.5 h-3.5 animate-spin" /> Live polling active builds…
            </span>
          ) : undefined
        }
      >
        {builds.length === 0 ? (
          <EmptyState
            title="No sandboxed builds yet"
            description="Upload a project archive / binary or import a GitHub repository above to build your first container artifact."
          />
        ) : (
          <Table
            headers={[
              { label: 'Status' },
              { label: 'Source' },
              { label: 'Language' },
              { label: 'Result Artifact' },
              { label: 'Triggered' },
              { label: 'Actions' },
            ]}
          >
            {builds.map((b) => (
              <tr key={b.id} className="hover:bg-slate-50/70 dark:hover:bg-[#1E2228]/60">
                <td className="px-4 py-2.5 whitespace-nowrap">{statusBadge(b.status)}</td>
                <td className="px-4 py-2.5 text-xs">
                  <div className="flex items-center gap-1.5 font-medium">
                    <Badge tone={b.source_type === 'github' ? 'purple' : 'blue'}>{b.source_type}</Badge>
                    {b.git_repo ? (
                      <span className="mono truncate max-w-[260px]" title={b.git_repo}>
                        {b.git_repo.replace(/^https?:\/\/github\.com\//, '')}
                        {b.git_ref ? `@${b.git_ref}` : ''}
                      </span>
                    ) : (
                      <span className="text-slate-500">archive / file upload</span>
                    )}
                  </div>
                  {b.git_commit_sha && (
                    <div className="text-[11px] mono text-slate-400 mt-0.5">
                      commit {b.git_commit_sha.slice(0, 10)}
                      {b.root_dir ? ` · /${b.root_dir}` : ''}
                    </div>
                  )}
                  {b.error && (
                    <div className="text-[11px] text-rose-500 truncate max-w-[320px] mt-0.5" title={b.error}>
                      {b.error}
                    </div>
                  )}
                </td>
                <td className="px-4 py-2.5">
                  <Badge tone="neutral" className="mono">
                    {b.language}
                  </Badge>
                </td>
                <td className="px-4 py-2.5">
                  {b.artifact_sha256 ? (
                    <code className="mono text-xs text-emerald-600 dark:text-emerald-400">
                      {b.artifact_sha256.slice(0, 16)}…
                    </code>
                  ) : (
                    <span className="text-xs text-slate-400">—</span>
                  )}
                </td>
                <td className="px-4 py-2.5 text-xs text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">
                  <div>{b.created_by || 'system'}</div>
                  <div className="text-[11px] text-slate-400">{formatRelativeTime(b.created_at)}</div>
                </td>
                <td className="px-4 py-2.5 text-right whitespace-nowrap">
                  <div className="inline-flex items-center gap-1">
                    <Button size="sm" variant="secondary" onClick={() => void openBuildLog(b.id)}>
                      <Terminal className="w-3.5 h-3.5" /> Log
                    </Button>
                    {b.artifact_sha256 && (
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => onOpenWorkspace(b.artifact_sha256!)}
                        title="Open in Workspace"
                      >
                        <Code2 className="w-3.5 h-3.5" />
                      </Button>
                    )}
                    {b.artifact_sha256 && canCreatePlugin && (
                      <Button
                        size="sm"
                        variant="primary"
                        onClick={() => onDeployPlugin(b.artifact_sha256!)}
                        title="Bind to Plugin"
                      >
                        <Puzzle className="w-3.5 h-3.5" />
                      </Button>
                    )}
                  </div>
                </td>
              </tr>
            ))}
          </Table>
        )}
      </Panel>

      <Modal
        open={Boolean(inspectBuild)}
        onClose={() => setInspectBuild(null)}
        title="Sandboxed Build Log"
        subtitle={inspectBuild ? `${inspectBuild.id} · ${inspectBuild.source_type} (${inspectBuild.language})` : ''}
        width="max-w-3xl"
      >
        {inspectBuild && (
          <div className="space-y-3 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              {statusBadge(inspectBuild.status)}
              {inspectBuild.git_commit_sha && (
                <Badge tone="neutral" className="mono">
                  commit: {inspectBuild.git_commit_sha.slice(0, 12)}
                </Badge>
              )}
              {inspectBuild.artifact_sha256 && (
                <Badge tone="emerald" className="mono">
                  artifact: {inspectBuild.artifact_sha256.slice(0, 16)}…
                </Badge>
              )}
            </div>
            {inspectBuild.error && (
              <pre className="rounded bg-rose-950/80 text-rose-200 p-2.5 mono text-[11px] whitespace-pre-wrap break-all">
                {inspectBuild.error}
              </pre>
            )}
            <pre className="rounded bg-[#0D1117] text-slate-200 p-3 mono text-[11px] whitespace-pre-wrap break-all max-h-96 overflow-y-auto">
              {inspectBuild.build_log || '(no build output)'}
            </pre>
          </div>
        )}
      </Modal>
    </div>
  );
}
