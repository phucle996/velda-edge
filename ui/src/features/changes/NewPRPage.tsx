import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  CheckCircle2,
  FileDiff,
  GitCommit,
  GitPullRequest,
  RefreshCw,
  ShieldCheck,
  XCircle,
} from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { ChangeCommit, ChangeRequest, ListResponse, PRCheck, PRPreview } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { Badge, Button, EmptyState, Field, Input, Panel, Textarea, cn } from '../../components/ui';
import { SpecDiffView } from './SpecDiffView';

function CheckRow({ check }: { check: PRCheck }) {
  return (
    <div className="flex items-start gap-2.5 py-2 border-b last:border-b-0 border-[#DCE1E7] dark:border-[#262A31]">
      {check.status === 'pass' ? (
        <CheckCircle2 className="w-4 h-4 text-[#73BF69] shrink-0 mt-0.5" />
      ) : check.status === 'warn' ? (
        <AlertTriangle className="w-4 h-4 text-[#FF9830] shrink-0 mt-0.5" />
      ) : (
        <XCircle className="w-4 h-4 text-[#F2495C] shrink-0 mt-0.5" />
      )}
      <div className="min-w-0 flex-1">
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">{check.name}</span>
          <Badge tone={check.status === 'pass' ? 'emerald' : check.status === 'warn' ? 'amber' : 'rose'}>
            {check.status === 'pass' ? 'Passed' : check.status === 'warn' ? 'Warning' : 'Failed'}
          </Badge>
        </div>
        <p className="text-[11.5px] text-slate-500 dark:text-[#8E95A5] mt-0.5 break-words mono">{check.detail}</p>
      </div>
    </div>
  );
}

export function NewPRPage() {
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();
  const { user, can } = useAuth();
  const canCreatePR = can('changes:pr:create');
  const isAdmin = user?.role === 'admin';

  const preselectedParam = searchParams.get('commits') ?? '';
  const [scope, setScope] = useState<'mine' | 'all'>(() => (isAdmin && preselectedParam ? 'all' : 'mine'));
  const [commits, setCommits] = useState<ChangeCommit[]>([]);
  const [loadingCommits, setLoadingCommits] = useState(true);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [initializedSelection, setInitializedSelection] = useState(false);

  const [preview, setPreview] = useState<PRPreview | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);

  const [title, setTitle] = useState('');
  const titleAutoFilledRef = useRef(false);
  const [description, setDescription] = useState('');
  const [creating, setCreating] = useState(false);
  const [lowerTab, setLowerTab] = useState<'diff' | 'commits'>('diff');

  const loadCommits = useCallback(async () => {
    setLoadingCommits(true);
    try {
      const qs = new URLSearchParams({ unmerged: '1' });
      if (!isAdmin || scope === 'mine') qs.set('mine', '1');
      const res = await apiRequest<ListResponse<ChangeCommit>>(`/api/v1/changes/commits?${qs.toString()}`);
      const items = res.items ?? [];
      setCommits(items);

      if (!initializedSelection) {
        const fromQuery = preselectedParam
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean);
        if (fromQuery.length > 0) {
          setSelectedIds(fromQuery);
        } else if (items.length > 0) {
          setSelectedIds(items.map((c) => c.id));
        }
        setInitializedSelection(true);
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load commits');
    } finally {
      setLoadingCommits(false);
    }
  }, [scope, isAdmin, initializedSelection, preselectedParam]);

  useEffect(() => {
    void loadCommits();
  }, [loadCommits]);

  useEffect(() => {
    if (titleAutoFilledRef.current || title.trim() !== '' || selectedIds.length === 0 || commits.length === 0) return;
    const matched = commits.filter((c) => selectedIds.includes(c.id));
    if (matched.length === 1) {
      titleAutoFilledRef.current = true;
      setTitle(matched[0].message);
    } else if (matched.length > 1) {
      titleAutoFilledRef.current = true;
      setTitle(`Release bundle: ${matched.length} commits by ${user?.username ?? 'team'}`);
    }
  }, [selectedIds, commits, title, user?.username]);

  const runPreview = useCallback(async (ids: string[]) => {
    if (ids.length === 0) {
      setPreview(null);
      setPreviewError(null);
      return;
    }
    setPreviewLoading(true);
    setPreviewError(null);
    try {
      const res = await apiRequest<PRPreview>('/api/v1/changes/prs/preview', {
        method: 'POST',
        body: { commit_ids: ids },
      });
      setPreview(res);
    } catch (err) {
      setPreviewError(err instanceof Error ? err.message : 'Failed to validate commits');
      setPreview(null);
    } finally {
      setPreviewLoading(false);
    }
  }, []);

  useEffect(() => {
    void runPreview(selectedIds);
  }, [selectedIds, runPreview]);

  const toggleCommit = (id: string) => {
    setSelectedIds((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
  };

  const selectAllVisible = () => setSelectedIds(commits.map((c) => c.id));
  const clearSelection = () => setSelectedIds([]);

  const handleCreate = async () => {
    if (!canCreatePR || selectedIds.length === 0 || !title.trim()) return;
    setCreating(true);
    try {
      const created = await apiRequest<ChangeRequest>('/api/v1/changes/prs', {
        method: 'POST',
        body: {
          title: title.trim(),
          description: description.trim(),
          kind: 'commit_bundle',
          commit_ids: selectedIds,
        },
      });
      toast.success(`Opened Pull Request ${created.id}`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate(`/changes/prs/${encodeURIComponent(created.id)}`);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to create Pull Request');
    } finally {
      setCreating(false);
    }
  };

  const failedChecks = useMemo(
    () => (preview?.checks ?? []).filter((c) => c.status === 'fail'),
    [preview],
  );
  const warnChecks = useMemo(
    () => (preview?.checks ?? []).filter((c) => c.status === 'warn'),
    [preview],
  );

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="space-y-1">
          <Link
            to="/changes"
            className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-500 hover:text-[#24292E] dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]"
          >
            <ArrowLeft className="w-3.5 h-3.5" /> Back to Change Requests
          </Link>
          <h1 className="text-xl font-bold tracking-tight text-[#24292E] dark:text-[#F0F2F5] flex items-center gap-2">
            <GitPullRequest className="w-5 h-5 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]" />
            Compare &amp; Create Pull Request
          </h1>
          <p className="text-xs text-slate-500 dark:text-[#8E95A5]">
            Bundle isolated commits, inspect aggregated config diff against the live release, and run compiler checks before opening a PR.
          </p>
        </div>

        <Button onClick={() => void Promise.all([loadCommits(), runPreview(selectedIds)])}>
          <RefreshCw className="w-3.5 h-3.5" /> Re-run Checks
        </Button>
      </div>

      {/* GitHub-style Compare bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-4 py-3">
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] px-2.5 py-1 mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
            base: Live Release #{preview?.base_revision ?? '…'}
          </span>
          <ArrowRight className="w-3.5 h-3.5 text-slate-400" />
          <span className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] px-2.5 py-1 mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
            <GitCommit className="w-3.5 h-3.5 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]" />
            compare: {selectedIds.length} commit{selectedIds.length === 1 ? '' : 's'}
          </span>
        </div>

        <div className="flex items-center gap-2">
          {previewLoading ? (
            <Badge tone="neutral">Validating config…</Badge>
          ) : selectedIds.length === 0 ? (
            <Badge tone="neutral">Select commits to compare</Badge>
          ) : preview?.can_create ? (
            <Badge tone="emerald">
              <CheckCircle2 className="w-3 h-3 mr-1 inline" />
              Able to merge · All compiler checks passed
            </Badge>
          ) : (
            <Badge tone="rose">
              <XCircle className="w-3 h-3 mr-1 inline" />
              Checks failed ({failedChecks.length})
            </Badge>
          )}
        </div>
      </div>

      <div className="grid grid-cols-1 xl:grid-cols-[minmax(0,1fr)_340px] gap-4 items-start">
        {/* Main Column */}
        <div className="space-y-4 min-w-0">
          <Panel
            title="Pull Request Details"
            subtitle="Describe the intent, rollout plan, and risk notes for reviewers."
          >
            <div className="space-y-3.5">
              <Field label="Title" required>
                <Input
                  value={title}
                  onChange={(e) => {
                    titleAutoFilledRef.current = true;
                    setTitle(e.target.value);
                  }}
                  placeholder="feat(payments): scale backend pool & rate-limit policy"
                  disabled={!canCreatePR}
                />
              </Field>
              <Field label="Description">
                <Textarea
                  rows={4}
                  value={description}
                  onChange={(e) => setDescription(e.target.value)}
                  placeholder="Summarize the changes, verification steps, and rollback considerations…"
                  disabled={!canCreatePR}
                />
              </Field>
              <div className="flex flex-wrap items-center justify-between gap-3 pt-1 border-t border-[#DCE1E7] dark:border-[#262A31]">
                <div className="text-[11.5px] text-slate-500 dark:text-[#8E95A5]">
                  {selectedIds.length === 0
                    ? 'Select at least one commit from the right panel.'
                    : preview?.can_create
                      ? `Ready to open PR with ${selectedIds.length} commit(s) targeting Release #${preview.base_revision}.`
                      : 'Fix compiler/validation errors below before opening this PR.'}
                </div>
                <div className="flex items-center gap-2">
                  <Button variant="ghost" onClick={() => navigate('/changes')}>
                    Cancel
                  </Button>
                  <Button
                    variant="primary"
                    disabled={
                      creating ||
                      previewLoading ||
                      !canCreatePR ||
                      selectedIds.length === 0 ||
                      title.trim().length < 2 ||
                      !preview?.can_create
                    }
                    onClick={() => void handleCreate()}
                  >
                    <GitPullRequest className="w-3.5 h-3.5" />
                    {creating ? 'Creating Pull Request…' : 'Create Pull Request'}
                  </Button>
                </div>
              </div>
            </div>
          </Panel>

          {/* Pre-flight Config Checks */}
          <Panel
            title="Pre-flight Config Checks"
            subtitle="Automated Velda Edge schema, cross-domain reference, and base revision checks"
            actions={
              preview && (
                <div className="flex items-center gap-1.5">
                  <Badge tone={failedChecks.length > 0 ? 'rose' : warnChecks.length > 0 ? 'amber' : 'emerald'}>
                    {failedChecks.length > 0
                      ? `${failedChecks.length} failed`
                      : warnChecks.length > 0
                        ? `${warnChecks.length} warning`
                        : 'All checks passed'}
                  </Badge>
                </div>
              )
            }
          >
            {previewError ? (
              <div className="rounded border border-[#F2495C]/40 bg-[#F2495C]/10 px-3 py-2 text-xs text-rose-800 dark:text-[#FF7383]">
                {previewError}
              </div>
            ) : previewLoading && !preview ? (
              <div className="py-6 text-center text-xs text-slate-500">Running Velda compiler &amp; diff checks…</div>
            ) : !preview || preview.checks.length === 0 ? (
              <div className="py-6 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
                Select one or more staged commits on the right to run pre-flight config checks.
              </div>
            ) : (
              <div>
                {preview.checks.map((chk) => (
                  <CheckRow key={chk.id} check={chk} />
                ))}
              </div>
            )}
          </Panel>

          {/* Aggregated Diff & Included Commits */}
          <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] overflow-hidden">
            <div className="flex items-center gap-1 border-b border-[#DCE1E7] dark:border-[#2C3235] px-4 pt-2 bg-slate-50/70 dark:bg-[#141619]">
              <button
                type="button"
                onClick={() => setLowerTab('diff')}
                className={cn(
                  'inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium border-b-2 -mb-px transition-colors cursor-pointer',
                  lowerTab === 'diff'
                    ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] text-[#24292E] dark:text-[#F0F2F5]'
                    : 'border-transparent text-slate-500 hover:text-[#24292E] dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]',
                )}
              >
                <FileDiff className="w-3.5 h-3.5" />
                Config Changes
                <span className="rounded-full bg-slate-200/80 dark:bg-[#22252B] px-1.5 py-0.5 text-[10px] mono">
                  {preview?.diff?.items?.length ?? 0}
                </span>
              </button>
              <button
                type="button"
                onClick={() => setLowerTab('commits')}
                className={cn(
                  'inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium border-b-2 -mb-px transition-colors cursor-pointer',
                  lowerTab === 'commits'
                    ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] text-[#24292E] dark:text-[#F0F2F5]'
                    : 'border-transparent text-slate-500 hover:text-[#24292E] dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]',
                )}
              >
                <GitCommit className="w-3.5 h-3.5" />
                Commits
                <span className="rounded-full bg-slate-200/80 dark:bg-[#22252B] px-1.5 py-0.5 text-[10px] mono">
                  {preview?.commits?.length ?? selectedIds.length}
                </span>
              </button>
            </div>

            <div className="p-4">
              {lowerTab === 'diff' ? (
                preview?.diff ? (
                  <SpecDiffView
                    diff={preview.diff}
                    emptyText={`No effective config changes against Live Release #${preview.base_revision}.`}
                  />
                ) : (
                  <EmptyState
                    icon={<FileDiff className="w-5 h-5" />}
                    title="No diff to preview"
                    description="Select one or more staged commits to view the aggregated diff across all Velda Edge domains."
                  />
                )
              ) : (preview?.commits ?? []).length === 0 ? (
                <EmptyState
                  icon={<GitCommit className="w-5 h-5" />}
                  title="No commits selected"
                  description="Pick commits from the right panel to bundle into this Pull Request."
                />
              ) : (
                <div className="divide-y divide-[#DCE1E7] dark:divide-[#262A31]">
                  {(preview?.commits ?? []).map((c) => (
                    <div key={c.id} className="py-2.5 flex flex-wrap items-center justify-between gap-2">
                      <div className="min-w-0">
                        <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">{c.message}</div>
                        <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] flex flex-wrap items-center gap-2 mt-0.5">
                          <span>{c.author_name}</span>
                          <span>·</span>
                          <span>{formatRelativeTime(c.created_at)}</span>
                          <span>·</span>
                          <span className="mono">{c.summary}</span>
                        </div>
                      </div>
                      <div className="flex items-center gap-1.5 shrink-0">
                        <Badge tone="neutral" className="mono">base #{c.base_revision}</Badge>
                        <Badge tone="blue" className="mono">{c.id}</Badge>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        </div>

        {/* Right Sidebar: Commit Picker + Summary */}
        <aside className="space-y-4">
          <Panel
            title="Select Commits"
            subtitle="Only unmerged commits are shown"
            actions={
              isAdmin ? (
                <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] overflow-hidden text-[11px]">
                  <button
                    type="button"
                    onClick={() => setScope('mine')}
                    className={cn(
                      'px-2 py-0.5 cursor-pointer',
                      scope === 'mine'
                        ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white font-medium'
                        : 'text-slate-600 dark:text-[#8E95A5]',
                    )}
                  >
                    Mine
                  </button>
                  <button
                    type="button"
                    onClick={() => setScope('all')}
                    className={cn(
                      'px-2 py-0.5 cursor-pointer',
                      scope === 'all'
                        ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white font-medium'
                        : 'text-slate-600 dark:text-[#8E95A5]',
                    )}
                  >
                    Team
                  </button>
                </div>
              ) : undefined
            }
          >
            {loadingCommits ? (
              <div className="py-6 text-center text-xs text-slate-500">Loading staged commits…</div>
            ) : commits.length === 0 ? (
              <div className="space-y-2 py-4 text-center">
                <p className="text-xs text-slate-500 dark:text-[#8E95A5]">
                  {scope === 'mine'
                    ? 'You have no unmerged staged commits yet.'
                    : 'No unmerged staged commits found across the team.'}
                </p>
                <p className="text-[11px] text-slate-400 dark:text-[#6E7687]">
                  Edit any Listener, Upstream, Route, Plugin, TLS, or ETP — each save stages an isolated personal commit automatically.
                </p>
              </div>
            ) : (
              <div className="space-y-2.5">
                <div className="flex items-center justify-between text-[11px]">
                  <span className="text-slate-500 dark:text-[#8E95A5]">
                    {selectedIds.length} / {commits.length} selected
                  </span>
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={selectAllVisible}
                      className="text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] hover:underline cursor-pointer"
                    >
                      Select all
                    </button>
                    <button
                      type="button"
                      onClick={clearSelection}
                      className="text-slate-500 hover:underline cursor-pointer"
                    >
                      Clear
                    </button>
                  </div>
                </div>

                <div className="space-y-1.5 max-h-[380px] overflow-y-auto pr-0.5">
                  {commits.map((c) => {
                    const checked = selectedIds.includes(c.id);
                    return (
                      <label
                        key={c.id}
                        className={cn(
                          'flex items-start gap-2 rounded border px-2.5 py-2 cursor-pointer transition-colors',
                          checked
                            ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent)]/5 dark:bg-[var(--velda-accent-dark)]/10'
                            : 'border-[#DCE1E7] dark:border-[#2C3235] hover:bg-slate-50 dark:hover:bg-[#1E2228]',
                        )}
                      >
                        <input
                          type="checkbox"
                          className="mt-0.5 shrink-0"
                          checked={checked}
                          onChange={() => toggleCommit(c.id)}
                        />
                        <div className="min-w-0 flex-1">
                          <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] break-words">
                            {c.message}
                          </div>
                          <div className="text-[10.5px] text-slate-500 dark:text-[#8E95A5] mono mt-0.5 flex flex-wrap gap-1.5">
                            <span>{c.author_name}</span>
                            <span>·</span>
                            <span>{c.id}</span>
                            <span>·</span>
                            <span>rev #{c.base_revision}</span>
                          </div>
                        </div>
                      </label>
                    );
                  })}
                </div>
              </div>
            )}
          </Panel>

          <Panel title="Release Target Summary">
            <dl className="space-y-2 text-xs">
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Base Release</dt>
                <dd className="mono font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                  rev #{preview?.base_revision ?? '—'}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Target Revision</dt>
                <dd className="mono font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                  {preview ? `rev #${preview.base_revision + 1}` : '—'}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Author</dt>
                <dd className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{user?.username ?? '—'}</dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Compiled Hash</dt>
                <dd className="mono text-[11px] text-[#24292E] dark:text-[#F0F2F5]">
                  {preview?.content_hash ? preview.content_hash.slice(0, 12) : '—'}
                </dd>
              </div>
              <div className="pt-2 border-t border-[#DCE1E7] dark:border-[#262A31] flex items-center gap-1.5 text-[11px] text-slate-500 dark:text-[#8E95A5]">
                <ShieldCheck className="w-3.5 h-3.5 text-[#73BF69] shrink-0" />
                <span>Requires peer review approval before operator merge.</span>
              </div>
            </dl>
          </Panel>
        </aside>
      </div>
    </div>
  );
}
