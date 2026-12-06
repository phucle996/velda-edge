import { useCallback, useEffect, useState } from 'react';
import { toast } from 'sonner';
import {
  GitPullRequest,
  GitCommitHorizontal,
  GitMerge,
  XCircle,
  Plus,
  Trash2,
  MessageSquare,
  AlertTriangle,
  FileCode2,
  FileDiff,
  Send,
  CheckCircle2,
  RefreshCw,
} from 'lucide-react';
import { apiRequest, formatRelativeTime, shortHash } from '../../api/client';
import type {
  ChangeCommit,
  ChangeRequest,
  ChangeRequestDetail,
  DiffSummary,
  ListResponse,
} from '../../api/types';
import { useAuth } from '../auth/AuthContext';
import { JsonEditor } from '../../components/JsonEditor';
import { SpecDiffView } from './SpecDiffView';
import {
  Badge,
  Button,
  ConfirmDialog,
  Drawer,
  EmptyState,
  Field,
  Input,
  PageHeader,
  Panel,
  Select,
  TabBar,
  Table,
  Textarea,
  sortRows,
  type SortState,
} from '../../components/ui';

type MainTab = 'prs' | 'commits';
type DrawerTab = 'diff' | 'payload' | 'discussion';
type CommitEditorTab = 'edit' | 'diff';

export function ChangesPage() {
  const { can } = useAuth();
  const canCreate = can('change:create');
  const canReview = can('change:review');
  const canMerge = can('change:merge');

  const [tab, setTab] = useState<MainTab>('prs');
  const [statusFilter, setStatusFilter] = useState<string>('');
  const [prs, setPRs] = useState<ChangeRequest[]>([]);
  const [commits, setCommits] = useState<ChangeCommit[]>([]);
  const [prSort, setPrSort] = useState<SortState | null>(null);
  const [commitSort, setCommitSort] = useState<SortState | null>(null);
  const [draftDiff, setDraftDiff] = useState<DiffSummary | null>(null);
  const [draftDiffSummary, setDraftDiffSummary] = useState('');
  const [draftDiffError, setDraftDiffError] = useState<string | null>(null);

  /* Open Release PR Drawer */
  const [prDrawerOpen, setPrDrawerOpen] = useState(false);
  const [prTitle, setPrTitle] = useState('');
  const [prDesc, setPrDesc] = useState('');
  const [prCommitIds, setPrCommitIds] = useState<string[]>([]);
  const [prCreating, setPrCreating] = useState(false);

  /* New Commit Drawer (with Edit | Preview Diff tabs + Fork Live) */
  const [commitDrawerOpen, setCommitDrawerOpen] = useState(false);
  const [commitEditorTab, setCommitEditorTab] = useState<CommitEditorTab>('edit');
  const [commitMsg, setCommitMsg] = useState('');
  const [commitMode, setCommitMode] = useState<'merge' | 'replace'>('merge');
  const [commitPayload, setCommitPayload] = useState(
    JSON.stringify({ listeners: [], upstreams: [], routes: [], plugins: [] }, null, 2),
  );
  const [commitPreviewDiff, setCommitPreviewDiff] = useState<DiffSummary | null>(null);
  const [commitSaving, setCommitSaving] = useState(false);
  const [deleteCommitTarget, setDeleteCommitTarget] = useState<ChangeCommit | null>(null);

  /* Inspect Saved Commit Diff Drawer */
  const [inspectCommit, setInspectCommit] = useState<ChangeCommit | null>(null);
  const [inspectCommitDiff, setInspectCommitDiff] = useState<DiffSummary | null>(null);

  /* PR Review Detail Drawer (Diff | Payload | Discussion) */
  const [activePR, setActivePR] = useState<ChangeRequestDetail | null>(null);
  const [prLoading, setPrLoading] = useState(false);
  const [drawerTab, setDrawerTab] = useState<DrawerTab>('diff');
  const [reviewNote, setReviewNote] = useState('');
  const [commentText, setCommentText] = useState('');
  const [commentBusy, setCommentBusy] = useState(false);
  const [confirmMergeOpen, setConfirmMergeOpen] = useState(false);
  const [actionBusy, setActionBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const q = statusFilter ? `?status=${encodeURIComponent(statusFilter)}` : '';
      const [prRes, cmtRes] = await Promise.all([
        apiRequest<ListResponse<ChangeRequest>>(`/api/v1/changes/prs${q}`),
        apiRequest<ListResponse<ChangeCommit>>('/api/v1/changes/commits'),
      ]);
      setPRs(prRes.items ?? []);
      setCommits(cmtRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load changes');
    }

    try {
      const dRes = await apiRequest<{ diff: DiffSummary; summary: string }>('/api/v1/changes/draft-diff');
      setDraftDiff(dRes.diff);
      setDraftDiffSummary(dRes.summary);
      setDraftDiffError(null);
    } catch (err) {
      setDraftDiff(null);
      setDraftDiffError(err instanceof Error ? err.message : 'Draft failed cross-domain validation');
    }
  }, [statusFilter]);

  useEffect(() => {
    void load();
  }, [load]);

  const openPRDetail = async (id: string, preserveTab = false) => {
    setPrLoading(true);
    if (!preserveTab) {
      setDrawerTab('diff');
      setReviewNote('');
    }
    try {
      const detail = await apiRequest<ChangeRequestDetail>(`/api/v1/changes/prs/${encodeURIComponent(id)}`);
      setActivePR(detail);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load PR detail');
    } finally {
      setPrLoading(false);
    }
  };

  const handleCreatePR = async () => {
    setPrCreating(true);
    try {
      const isBundle = prCommitIds.length > 0;
      const created = await apiRequest<ChangeRequest>('/api/v1/changes/prs', {
        method: 'POST',
        body: {
          title: prTitle.trim(),
          description: prDesc.trim(),
          kind: isBundle ? 'commit_bundle' : 'draft_release',
          commit_ids: isBundle ? prCommitIds : [],
        },
      });
      toast.success(`Opened Change Request ${created.id}`);
      setPrDrawerOpen(false);
      setPrTitle('');
      setPrDesc('');
      setPrCommitIds([]);
      setTab('prs');
      await load();
      await openPRDetail(created.id);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to open PR');
    } finally {
      setPrCreating(false);
    }
  };

  const handleForkCurrentDraft = async () => {
    try {
      const exp = await apiRequest<Record<string, unknown>>('/api/v1/config/export');
      setCommitPayload(
        JSON.stringify(
          {
            listeners: exp.listeners ?? [],
            upstreams: exp.upstreams ?? [],
            tls: exp.tls ?? [],
            etp: exp.etp ?? [],
            plugins: exp.plugins ?? [],
            routes: exp.routes ?? [],
          },
          null,
          2,
        ),
      );
      setCommitPreviewDiff(null);
      toast.success('Forked current Working Draft into commit editor');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to fork draft');
    }
  };

  const handlePreviewCommitDiff = async () => {
    try {
      const parsed = JSON.parse(commitPayload || '{}');
      setCommitEditorTab('diff');
      const d = await apiRequest<DiffSummary>('/api/v1/changes/diff', {
        method: 'POST',
        body: { mode: commitMode, payload: parsed },
      });
      setCommitPreviewDiff(d);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Preview diff failed');
    }
  };

  const handleCreateCommit = async () => {
    setCommitSaving(true);
    try {
      const parsed = JSON.parse(commitPayload || '{}');
      await apiRequest('/api/v1/changes/commits', {
        method: 'POST',
        body: { message: commitMsg.trim(), mode: commitMode, payload: parsed },
      });
      toast.success('Saved declarative commit');
      setCommitDrawerOpen(false);
      setCommitMsg('');
      setCommitPreviewDiff(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save commit');
    } finally {
      setCommitSaving(false);
    }
  };

  const handleDeleteCommit = async () => {
    if (!deleteCommitTarget) return;
    try {
      await apiRequest(`/api/v1/changes/commits/${encodeURIComponent(deleteCommitTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted commit ${deleteCommitTarget.id}`);
      setDeleteCommitTarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete commit');
    }
  };

  const openInspectCommit = async (c: ChangeCommit) => {
    setInspectCommit(c);
    setInspectCommitDiff(null);
    try {
      const d = await apiRequest<DiffSummary>(`/api/v1/changes/commits/${encodeURIComponent(c.id)}/diff`);
      setInspectCommitDiff(d);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to compute commit diff');
    }
  };

  const handlePostComment = async () => {
    if (!activePR || !commentText.trim()) return;
    setCommentBusy(true);
    try {
      await apiRequest(`/api/v1/changes/prs/${encodeURIComponent(activePR.id)}/comments`, {
        method: 'POST',
        body: { body: commentText.trim() },
      });
      setCommentText('');
      await openPRDetail(activePR.id, true);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to post comment');
    } finally {
      setCommentBusy(false);
    }
  };

  const handleReview = async (approve: boolean) => {
    if (!activePR) return;
    setActionBusy(true);
    try {
      await apiRequest(
        `/api/v1/changes/prs/${encodeURIComponent(activePR.id)}/${approve ? 'approve' : 'reject'}`,
        {
          method: 'POST',
          body: { comment: reviewNote.trim() },
        },
      );
      toast.success(approve ? `Approved ${activePR.id}` : `Rejected ${activePR.id}`);
      await openPRDetail(activePR.id);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Review action failed');
    } finally {
      setActionBusy(false);
    }
  };

  const handleMerge = async () => {
    if (!activePR) return;
    setActionBusy(true);
    try {
      const res = await apiRequest<{ release: { revision: number } }>(
        `/api/v1/changes/prs/${encodeURIComponent(activePR.id)}/merge`,
        { method: 'POST' },
      );
      toast.success(`Merged & published Release rev #${res.release.revision}`);
      setConfirmMergeOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await openPRDetail(activePR.id);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Merge failed');
    } finally {
      setActionBusy(false);
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader
        title="Change Requests & Commits"
        subtitle="Git-style declarative commits, side-by-side Spec Diff review, PR discussions, and gated Release publishing"
        actions={
          <>
            <Button onClick={() => void load()}>
              <RefreshCw className="w-3.5 h-3.5" /> Refresh
            </Button>
            {canCreate && (
              <Button
                variant="secondary"
                onClick={() => {
                  setCommitEditorTab('edit');
                  setCommitPreviewDiff(null);
                  setCommitDrawerOpen(true);
                }}
              >
                <GitCommitHorizontal className="w-3.5 h-3.5" /> New Commit
              </Button>
            )}
            {canCreate && (
              <Button
                variant="amber"
                onClick={() => {
                  setPrCommitIds([]);
                  setPrTitle('');
                  setPrDesc('');
                  setPrDrawerOpen(true);
                }}
                disabled={Boolean(draftDiffError)}
              >
                <GitPullRequest className="w-3.5 h-3.5" /> Open Release PR
              </Button>
            )}
          </>
        }
      />

      <TabBar<MainTab>
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'prs', label: 'Pull Requests', icon: GitPullRequest, count: prs.length },
          { key: 'commits', label: 'Private Commits', icon: GitCommitHorizontal, count: commits.length },
        ]}
      />

      {tab === 'prs' ? (
        <div className="space-y-4">
          <Panel
            title="Working Draft vs Active Release Diff"
            subtitle={draftDiffSummary || (draftDiff ? `Base rev #${draftDiff.base_revision}` : '')}
          >
            {draftDiffError ? (
              <div className="rounded border border-rose-500/30 bg-rose-500/10 p-3 text-xs text-rose-700 dark:text-[#FF7383]">
                Working Draft validation error (fix before opening PR): {draftDiffError}
              </div>
            ) : draftDiff ? (
              <SpecDiffView
                diff={{
                  added: draftDiff.added,
                  modified: draftDiff.modified,
                  removed: draftDiff.removed,
                  items: draftDiff.items ?? [],
                }}
                emptyText={`Working Draft matches Active Release (rev #${draftDiff.base_revision}).`}
              />
            ) : null}
          </Panel>

          <Panel
            title="Pull Requests"
            actions={
              <div className="flex items-center gap-1">
                {(['', 'open', 'approved', 'merged', 'rejected'] as const).map((st) => (
                  <Button
                    key={st || 'all'}
                    size="sm"
                    variant={statusFilter === st ? 'primary' : 'ghost'}
                    onClick={() => setStatusFilter(st)}
                  >
                    {st || 'all'}
                  </Button>
                ))}
              </div>
            }
          >
            {prs.length === 0 ? (
              <EmptyState
                icon={<GitPullRequest className="h-5 w-5" />}
                title="No change requests found"
                description="Open a Release PR from Working Draft or from a saved declarative Commit."
              />
            ) : (
              <Table
                sort={prSort}
                onSort={setPrSort}
                headers={[
                  { label: 'Pull Request', sortKey: 'title' },
                  { label: 'Kind / Mode', sortKey: 'kind' },
                  { label: 'Status', sortKey: 'status' },
                  { label: 'Author / Reviewer', sortKey: 'author' },
                  { label: 'Comments', sortKey: 'comments' },
                  { label: 'Release', sortKey: 'release' },
                  { label: 'Created', sortKey: 'created' },
                ]}
              >
                {sortRows(prs, prSort, {
                  title: (pr) => pr.title,
                  kind: (pr) => `${pr.kind}/${pr.mode}`,
                  status: (pr) => pr.status,
                  author: (pr) => pr.author_name,
                  comments: (pr) => pr.comment_count ?? 0,
                  release: (pr) => pr.applied_revision ?? 0,
                  created: (pr) => Date.parse(pr.created_at),
                }).map((pr) => (
                  <tr
                    key={pr.id}
                    onClick={() => void openPRDetail(pr.id)}
                    className="hover:bg-slate-50 dark:hover:bg-[#22252B]/70 cursor-pointer"
                  >
                    <td className="py-2.5 px-3">
                      <div className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{pr.title}</div>
                      <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] mono">
                        {pr.id} · {shortHash(pr.payload_hash, 10)} · {pr.summary}
                      </div>
                    </td>
                    <td className="py-2.5 px-3 space-x-1">
                      <Badge tone="neutral">{pr.kind}</Badge>
                      <Badge tone="blue">{pr.mode}</Badge>
                    </td>
                    <td className="py-2.5 px-3">
                      <Badge
                        tone={
                          pr.status === 'merged'
                            ? 'emerald'
                            : pr.status === 'approved'
                              ? 'blue'
                              : pr.status === 'rejected'
                                ? 'rose'
                                : 'amber'
                        }
                      >
                        {pr.status}
                      </Badge>
                    </td>
                    <td className="py-2.5 px-3 mono text-[12px]">
                      <div>by {pr.author_name}</div>
                      {pr.reviewer_name && (
                        <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                          rev: {pr.reviewer_name}
                        </div>
                      )}
                    </td>
                    <td className="py-2.5 px-3">
                      <span className="inline-flex items-center gap-1 text-xs text-slate-500 dark:text-[#8E95A5]">
                        <MessageSquare className="h-3.5 w-3.5" /> {pr.comment_count ?? 0}
                      </span>
                    </td>
                    <td className="py-2.5 px-3 mono">
                      {pr.applied_revision ? <Badge tone="emerald">rev #{pr.applied_revision}</Badge> : '—'}
                    </td>
                    <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                      {formatRelativeTime(pr.created_at)}
                    </td>
                  </tr>
                ))}
              </Table>
            )}
          </Panel>
        </div>
      ) : (
        <Panel
          title="Private Declarative Commits"
          subtitle="Stage declarative 6-domain JSON bundles, preview Unified/Split diff against live state, and open a commit_bundle PR"
        >
          {commits.length === 0 ? (
            <EmptyState
              icon={<GitCommitHorizontal className="h-5 w-5" />}
              title="No commits saved yet"
              description="Create a declarative commit by forking the current draft or pasting JSON."
              action={
                canCreate && (
                  <Button variant="primary" size="sm" onClick={() => setCommitDrawerOpen(true)}>
                    <Plus className="h-3.5 w-3.5" /> New Commit
                  </Button>
                )
              }
            />
          ) : (
            <Table
              sort={commitSort}
              onSort={setCommitSort}
              headers={[
                { label: 'Commit', sortKey: 'message' },
                { label: 'Mode', sortKey: 'mode' },
                { label: 'Summary', sortKey: 'summary' },
                { label: 'Author', sortKey: 'author' },
                { label: 'Created', sortKey: 'created' },
                'Actions',
              ]}
            >
              {sortRows(commits, commitSort, {
                message: (c) => c.message,
                mode: (c) => c.mode,
                summary: (c) => c.summary,
                author: (c) => c.author_name,
                created: (c) => Date.parse(c.created_at),
              }).map((c) => (
                <tr key={c.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                  <td className="py-2.5 px-3">
                    <div className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{c.message}</div>
                    <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5]">
                      {c.id} · {shortHash(c.payload_hash, 10)} · base rev #{c.base_revision}
                    </div>
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone="blue">{c.mode}</Badge>
                  </td>
                  <td className="py-2.5 px-3 mono text-[12px]">{c.summary}</td>
                  <td className="py-2.5 px-3 mono text-[12px]">{c.author_name}</td>
                  <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                    {formatRelativeTime(c.created_at)}
                  </td>
                  <td className="py-2.5 px-3 flex items-center gap-1.5">
                    <Button size="sm" onClick={() => void openInspectCommit(c)}>
                      <FileDiff className="w-3.5 h-3.5" /> Diff
                    </Button>
                    {canCreate && (
                      <>
                        <Button
                          size="sm"
                          variant="amber"
                          onClick={() => {
                            setPrCommitIds([c.id]);
                            setPrTitle(c.message);
                            setPrDesc('');
                            setPrDrawerOpen(true);
                          }}
                        >
                          <GitPullRequest className="w-3.5 h-3.5" /> Open PR
                        </Button>
                        <Button size="sm" variant="danger" onClick={() => setDeleteCommitTarget(c)}>
                          <Trash2 className="w-3.5 h-3.5" />
                        </Button>
                      </>
                    )}
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Panel>
      )}

      {/* Drawer 1: Open PR */}
      <Drawer
        open={prDrawerOpen}
        onClose={() => setPrDrawerOpen(false)}
        title={prCommitIds.length > 0 ? 'Open Commit Bundle PR' : 'Open Release Change Request (PR)'}
        subtitle={prCommitIds.length > 0 ? `Commits: ${prCommitIds.join(', ')}` : 'Snapshot of current Working Draft'}
        width="max-w-lg"
        footer={
          <>
            <Button onClick={() => setPrDrawerOpen(false)}>Cancel</Button>
            <Button variant="amber" onClick={() => void handleCreatePR()} disabled={prCreating}>
              <GitPullRequest className="h-3.5 w-3.5" />
              {prCreating ? 'Opening…' : 'Open Pull Request'}
            </Button>
          </>
        }
      >
        <Field label="Title" required>
          <Input
            value={prTitle}
            onChange={(e) => setPrTitle(e.target.value)}
            placeholder="Enable rate-limit on /v1/ API routes"
          />
        </Field>
        <Field label="Description">
          <Textarea
            rows={4}
            value={prDesc}
            onChange={(e) => setPrDesc(e.target.value)}
            placeholder="Describe traffic impact, validation notes, and rollback plan…"
          />
        </Field>
      </Drawer>

      {/* Drawer 2: New Commit (Edit JSON | Preview Diff) */}
      <Drawer
        open={commitDrawerOpen}
        onClose={() => setCommitDrawerOpen(false)}
        title="New Declarative Commit"
        subtitle="Stage changes as a private commit before opening a Pull Request"
        width="max-w-4xl"
        footer={
          <>
            <Button onClick={() => setCommitDrawerOpen(false)}>Cancel</Button>
            <Button variant="secondary" onClick={() => void handlePreviewCommitDiff()}>
              <FileDiff className="h-3.5 w-3.5" /> Preview Diff
            </Button>
            <Button variant="primary" onClick={() => void handleCreateCommit()} disabled={commitSaving}>
              {commitSaving ? 'Saving…' : 'Save Commit'}
            </Button>
          </>
        }
      >
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
          <div className="sm:col-span-2">
            <Field label="Commit Message" required>
              <Input
                value={commitMsg}
                onChange={(e) => setCommitMsg(e.target.value)}
                placeholder="Add canary upstream and route rule"
              />
            </Field>
          </div>
          <Field label="Apply Mode">
            <Select value={commitMode} onChange={(e) => setCommitMode(e.target.value as 'merge' | 'replace')}>
              <option value="merge">merge (upsert by ID)</option>
              <option value="replace">replace (full snapshot)</option>
            </Select>
          </Field>
        </div>

        <div className="flex items-center justify-between gap-2">
          <TabBar<CommitEditorTab>
            active={commitEditorTab}
            onChange={(t) => {
              if (t === 'diff') void handlePreviewCommitDiff();
              else setCommitEditorTab('edit');
            }}
            tabs={[
              { key: 'edit', label: 'Edit JSON', icon: FileCode2 },
              { key: 'diff', label: 'Preview Diff', icon: FileDiff },
            ]}
          />
          <Button size="sm" variant="secondary" onClick={() => void handleForkCurrentDraft()}>
            Fork Current Draft
          </Button>
        </div>

        {commitEditorTab === 'edit' ? (
          <JsonEditor
            label="Declarative 6-Domain Bundle"
            value={commitPayload}
            onChange={setCommitPayload}
            rows={18}
          />
        ) : commitPreviewDiff ? (
          <SpecDiffView diff={commitPreviewDiff} />
        ) : (
          <div className="py-10 text-center text-xs text-slate-500">Computing diff…</div>
        )}
      </Drawer>

      {/* Drawer 3: Inspect Saved Commit Diff */}
      <Drawer
        open={Boolean(inspectCommit)}
        onClose={() => setInspectCommit(null)}
        title={inspectCommit ? `Commit: ${inspectCommit.message}` : ''}
        subtitle={inspectCommit ? `${inspectCommit.id} · mode=${inspectCommit.mode} · ${inspectCommit.summary}` : ''}
        width="max-w-4xl"
      >
        {inspectCommitDiff ? (
          <SpecDiffView diff={inspectCommitDiff} />
        ) : (
          <div className="py-10 text-center text-xs text-slate-500">Computing diff…</div>
        )}
      </Drawer>

      {/* Drawer 4: PR Review Detail (Diff | Payload | Discussion) */}
      <Drawer
        open={Boolean(activePR)}
        onClose={() => setActivePR(null)}
        title={activePR ? activePR.title : ''}
        subtitle={
          activePR
            ? `${activePR.id} · ${activePR.kind} · author=${activePR.author_name} · base rev #${activePR.base_revision}`
            : ''
        }
        width="max-w-4xl"
        footer={
          activePR && (
            <div className="flex flex-wrap items-center justify-between gap-3 w-full">
              <div className="flex items-center gap-2">
                <Badge
                  tone={
                    activePR.status === 'merged'
                      ? 'emerald'
                      : activePR.status === 'approved'
                        ? 'blue'
                        : activePR.status === 'rejected'
                          ? 'rose'
                          : 'amber'
                  }
                >
                  {activePR.status}
                </Badge>
                {activePR.applied_revision && (
                  <Badge tone="emerald">Published rev #{activePR.applied_revision}</Badge>
                )}
              </div>
              <div className="flex items-center gap-2">
                {activePR.status === 'open' && canReview && (
                  <>
                    <Button variant="danger" onClick={() => void handleReview(false)} disabled={actionBusy}>
                      <XCircle className="h-3.5 w-3.5" /> Reject
                    </Button>
                    <Button variant="primary" onClick={() => void handleReview(true)} disabled={actionBusy}>
                      <CheckCircle2 className="h-3.5 w-3.5" /> Approve
                    </Button>
                  </>
                )}
                {activePR.status === 'approved' && canMerge && (
                  <Button variant="amber" onClick={() => setConfirmMergeOpen(true)} disabled={actionBusy}>
                    <GitMerge className="h-3.5 w-3.5" /> Merge &amp; Publish Release
                  </Button>
                )}
              </div>
            </div>
          )
        }
      >
        {prLoading || !activePR ? (
          <div className="py-10 text-center text-xs text-slate-500">Loading pull request…</div>
        ) : (
          <div className="space-y-4">
            {activePR.stale_base && (
              <div className="flex items-center gap-2 rounded border border-[#FF9830]/40 bg-[#FF9830]/10 px-3 py-2 text-xs text-amber-900 dark:text-[#FF9830]">
                <AlertTriangle className="h-4 w-4 shrink-0" />
                <span>
                  Base revision #{activePR.base_revision} is behind active live revision #{activePR.live_revision}.
                </span>
              </div>
            )}

            {activePR.description && (
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F4F5F5] dark:bg-[#141619] p-3 text-xs">
                {activePR.description}
              </div>
            )}

            {activePR.status === 'open' && canReview && (
              <Field label="Review Note (attached to Approve / Reject)">
                <Input
                  value={reviewNote}
                  onChange={(e) => setReviewNote(e.target.value)}
                  placeholder="Optional review note (e.g. LGTM, verified streaming policy)…"
                />
              </Field>
            )}

            {activePR.review_comment && (
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] px-3 py-2 text-xs">
                <span className="font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                  Review by {activePR.reviewer_name}:
                </span>{' '}
                {activePR.review_comment}
              </div>
            )}

            <TabBar<DrawerTab>
              active={drawerTab}
              onChange={setDrawerTab}
              tabs={[
                { key: 'diff', label: 'Spec Diff', icon: FileDiff },
                { key: 'payload', label: 'Payload JSON', icon: FileCode2 },
                {
                  key: 'discussion',
                  label: 'Discussion',
                  icon: MessageSquare,
                  count: activePR.comments?.length ?? 0,
                },
              ]}
            />

            {drawerTab === 'diff' && (
              <SpecDiffView
                diff={{
                  added: activePR.diff_summary?.added ?? 0,
                  modified: activePR.diff_summary?.modified ?? 0,
                  removed: activePR.diff_summary?.removed ?? 0,
                  items: activePR.diff_summary?.items ?? [],
                }}
              />
            )}

            {drawerTab === 'payload' && (
              <pre className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#0D0E12] p-3 text-[11.5px] mono overflow-x-auto max-h-[55vh]">
                {JSON.stringify(activePR.payload ?? {}, null, 2)}
              </pre>
            )}

            {drawerTab === 'discussion' && (
              <div className="space-y-3">
                {(activePR.comments ?? []).length === 0 ? (
                  <EmptyState
                    icon={<MessageSquare className="h-4 w-4" />}
                    title="No comments yet"
                    description="Start a review thread on this change request."
                  />
                ) : (
                  <div className="space-y-2.5">
                    {activePR.comments.map((cm) => (
                      <div
                        key={cm.id}
                        className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F4F5F5] dark:bg-[#141619] p-3 space-y-1"
                      >
                        <div className="flex items-center justify-between text-[11px] text-slate-500 dark:text-[#8E95A5]">
                          <span className="mono font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                            {cm.author_name}
                          </span>
                          <span>{formatRelativeTime(cm.created_at)}</span>
                        </div>
                        <div className="text-xs whitespace-pre-wrap text-[#24292E] dark:text-[#CCCCDC]">
                          {cm.body}
                        </div>
                      </div>
                    ))}
                  </div>
                )}

                <div className="space-y-2 pt-2 border-t border-[#DCE1E7] dark:border-[#2C3235]">
                  <Textarea
                    rows={3}
                    value={commentText}
                    onChange={(e) => setCommentText(e.target.value)}
                    placeholder="Add a review comment…"
                  />
                  <div className="flex justify-end">
                    <Button
                      size="sm"
                      variant="primary"
                      onClick={() => void handlePostComment()}
                      disabled={commentBusy || !commentText.trim()}
                    >
                      <Send className="h-3.5 w-3.5" /> Post Comment
                    </Button>
                  </div>
                </div>
              </div>
            )}
          </div>
        )}
      </Drawer>

      <ConfirmDialog
        open={confirmMergeOpen}
        title="Merge PR & Publish Live Release?"
        message={`This will compile "${activePR?.title}" into a new immutable release revision and immediately distribute it via the stateless Sync port to all velda-sync instances.`}
        confirmLabel="Merge & Publish"
        danger={false}
        busy={actionBusy}
        onCancel={() => setConfirmMergeOpen(false)}
        onConfirm={() => void handleMerge()}
      />

      <ConfirmDialog
        open={Boolean(deleteCommitTarget)}
        title="Delete Private Commit?"
        message={`Delete commit "${deleteCommitTarget?.message}" (${deleteCommitTarget?.id})? This cannot be undone.`}
        confirmLabel="Delete Commit"
        danger
        onCancel={() => setDeleteCommitTarget(null)}
        onConfirm={() => void handleDeleteCommit()}
      />
    </div>
  );
}
