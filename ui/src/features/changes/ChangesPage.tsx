import { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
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
  RotateCcw,
} from 'lucide-react';
import { apiRequest, formatRelativeTime, shortHash } from '../../api/client';
import type {
  ChangeCommit,
  ChangeRequest,
  ChangeRequestDetail,
  DiffSummary,
  Discussion,
  DiscussionDetail,
  ListResponse,
} from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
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

type MainTab = 'prs' | 'commits' | 'discussions';
type DrawerTab = 'diff' | 'payload';
type CommitEditorTab = 'edit' | 'diff';

export function ChangesPage() {
  const { t } = useTranslation();
  const { can } = useAuth();
  const canCommit = can('changes:commit');
  const canCreatePR = can('changes:pr:create');
  const canComment = can('changes:pr:comment');
  const canReview = can('changes:pr:review');
  const canMerge = can('changes:pr:merge');

  const [tab, setTab] = useState<MainTab>('prs');
  const [statusFilter, setStatusFilter] = useState<string>('');
  const [discStatusFilter, setDiscStatusFilter] = useState<'' | 'open' | 'closed'>('');
  const [prs, setPRs] = useState<ChangeRequest[]>([]);
  const [commits, setCommits] = useState<ChangeCommit[]>([]);
  const [discussions, setDiscussions] = useState<Discussion[]>([]);
  const [prSort, setPrSort] = useState<SortState | null>(null);
  const [commitSort, setCommitSort] = useState<SortState | null>(null);
  const [discSort, setDiscSort] = useState<SortState | null>(null);
  const [selectedCommitIds, setSelectedCommitIds] = useState<string[]>([]);
  const [draftDiff, setDraftDiff] = useState<DiffSummary | null>(null);
  const [draftDiffSummary, setDraftDiffSummary] = useState('');
  const [draftDiffError, setDraftDiffError] = useState<string | null>(null);

  const [prDrawerOpen, setPrDrawerOpen] = useState(false);
  const [prTitle, setPrTitle] = useState('');
  const [prDesc, setPrDesc] = useState('');
  const [prCommitIds, setPrCommitIds] = useState<string[]>([]);
  const [prCreating, setPrCreating] = useState(false);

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

  const [inspectCommit, setInspectCommit] = useState<ChangeCommit | null>(null);
  const [inspectCommitDiff, setInspectCommitDiff] = useState<DiffSummary | null>(null);

  const [activePR, setActivePR] = useState<ChangeRequestDetail | null>(null);
  const [prLoading, setPrLoading] = useState(false);
  const [drawerTab, setDrawerTab] = useState<DrawerTab>('diff');
  const [reviewNote, setReviewNote] = useState('');
  const [confirmMergeOpen, setConfirmMergeOpen] = useState(false);
  const [actionBusy, setActionBusy] = useState(false);

  const [newDiscDrawerOpen, setNewDiscDrawerOpen] = useState(false);
  const [discTitle, setDiscTitle] = useState('');
  const [discLinkedPR, setDiscLinkedPR] = useState('');
  const [discLabelsRaw, setDiscLabelsRaw] = useState('');
  const [discBody, setDiscBody] = useState('');
  const [discCreating, setDiscCreating] = useState(false);

  const [activeDisc, setActiveDisc] = useState<DiscussionDetail | null>(null);
  const [discLoading, setDiscLoading] = useState(false);
  const [discReply, setDiscReply] = useState('');
  const [discReplyBusy, setDiscReplyBusy] = useState(false);
  const [discStatusBusy, setDiscStatusBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const q = statusFilter ? `?status=${encodeURIComponent(statusFilter)}` : '';
      const [prRes, cmtRes, discRes] = await Promise.all([
        apiRequest<ListResponse<ChangeRequest>>(`/api/v1/changes/prs${q}`),
        apiRequest<ListResponse<ChangeCommit>>('/api/v1/changes/commits'),
        apiRequest<ListResponse<Discussion>>('/api/v1/changes/discussions'),
      ]);
      setPRs(prRes.items ?? []);
      setCommits(cmtRes.items ?? []);
      setDiscussions(discRes.items ?? []);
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

  const openDiscussionDetail = async (id: string) => {
    setDiscLoading(true);
    try {
      const detail = await apiRequest<DiscussionDetail>(`/api/v1/changes/discussions/${encodeURIComponent(id)}`);
      setActiveDisc(detail);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load discussion');
    } finally {
      setDiscLoading(false);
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
      toast.success(`Created Pull Request ${created.id}`);
      setPrDrawerOpen(false);
      setPrTitle('');
      setPrDesc('');
      setPrCommitIds([]);
      setSelectedCommitIds([]);
      setTab('prs');
      await load();
      await openPRDetail(created.id);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to open PR');
    } finally {
      setPrCreating(false);
    }
  };

  const handleCreateDiscussion = async () => {
    setDiscCreating(true);
    try {
      const labels = discLabelsRaw
        .split(',')
        .map((s) => s.trim())
        .filter(Boolean);
      const created = await apiRequest<Discussion>('/api/v1/changes/discussions', {
        method: 'POST',
        body: {
          title: discTitle.trim(),
          body: discBody.trim(),
          labels,
          linked_pr_id: discLinkedPR,
        },
      });
      toast.success(`Created Discussion ${created.id}`);
      setNewDiscDrawerOpen(false);
      setDiscTitle('');
      setDiscLinkedPR('');
      setDiscLabelsRaw('');
      setDiscBody('');
      setTab('discussions');
      await load();
      await openDiscussionDetail(created.id);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to create discussion');
    } finally {
      setDiscCreating(false);
    }
  };

  const handlePostDiscussionReply = async () => {
    if (!activeDisc || !discReply.trim()) return;
    setDiscReplyBusy(true);
    try {
      await apiRequest(`/api/v1/changes/discussions/${encodeURIComponent(activeDisc.id)}/comments`, {
        method: 'POST',
        body: { body: discReply.trim() },
      });
      setDiscReply('');
      await openDiscussionDetail(activeDisc.id);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to post reply');
    } finally {
      setDiscReplyBusy(false);
    }
  };

  const handleToggleDiscussionStatus = async () => {
    if (!activeDisc) return;
    const nextStatus = activeDisc.status === 'open' ? 'closed' : 'open';
    setDiscStatusBusy(true);
    try {
      await apiRequest(`/api/v1/changes/discussions/${encodeURIComponent(activeDisc.id)}/status`, {
        method: 'POST',
        body: { status: nextStatus },
      });
      toast.success(nextStatus === 'closed' ? 'Discussion closed' : 'Discussion reopened');
      await openDiscussionDetail(activeDisc.id);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update discussion status');
    } finally {
      setDiscStatusBusy(false);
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
      setSelectedCommitIds((prev) => prev.filter((id) => id !== deleteCommitTarget.id));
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

  const handleRebase = async () => {
    if (!activePR) return;
    setActionBusy(true);
    try {
      const updated = await apiRequest<ChangeRequestDetail>(
        `/api/v1/changes/prs/${encodeURIComponent(activePR.id)}/rebase`,
        { method: 'POST' },
      );
      setActivePR(updated);
      toast.success(`Rebased ${activePR.id} onto rev #${updated.base_revision}`);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Rebase failed');
    } finally {
      setActionBusy(false);
    }
  };

  const toggleCommitSelection = (cid: string) => {
    setSelectedCommitIds((prev) =>
      prev.includes(cid) ? prev.filter((x) => x !== cid) : [...prev, cid],
    );
  };

  const allCommitsSelected =
    commits.length > 0 && commits.every((c) => selectedCommitIds.includes(c.id));

  const toggleSelectAllCommits = () => {
    if (allCommitsSelected) {
      setSelectedCommitIds([]);
    } else {
      setSelectedCommitIds(commits.map((c) => c.id));
    }
  };

  const openCreatePRDrawer = (explicitCommitIds?: string[]) => {
    const cids = explicitCommitIds ?? selectedCommitIds;
    setPrCommitIds(cids);
    if (cids.length === 1) {
      const match = commits.find((c) => c.id === cids[0]);
      setPrTitle(match?.message ?? '');
    } else if (cids.length > 1) {
      setPrTitle(`Bundle ${cids.length} commits`);
    } else {
      setPrTitle('');
    }
    setPrDesc('');
    setPrDrawerOpen(true);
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

  const openDiscussionsCount = discussions.filter((d) => d.status === 'open').length;
  const visibleDiscussions = discStatusFilter
    ? discussions.filter((d) => d.status === discStatusFilter)
    : discussions;

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.changes.title')}
        subtitle={t('pages.changes.subtitle')}
        actions={
          <>
            <Button onClick={() => void load()}>
              <RefreshCw className="w-3.5 h-3.5" /> {t('common.refresh')}
            </Button>
            {tab === 'discussions' && canComment && (
              <Button variant="primary" onClick={() => setNewDiscDrawerOpen(true)}>
                <MessageSquare className="w-3.5 h-3.5" /> New Discussion
              </Button>
            )}
            {canCommit && (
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
            {canCreatePR && (
              <Button
                variant="primary"
                onClick={() => openCreatePRDrawer()}
                disabled={selectedCommitIds.length === 0 && Boolean(draftDiffError)}
              >
                <GitPullRequest className="w-3.5 h-3.5" />
                {selectedCommitIds.length > 0
                  ? `${t('pages.changes.newPrBtn')} (${selectedCommitIds.length})`
                  : t('pages.changes.newPrBtn')}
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
          { key: 'discussions', label: 'Discussions', icon: MessageSquare, count: openDiscussionsCount },
        ]}
      />

      {tab === 'prs' && (
        <div className="space-y-3">
          {draftDiffError && (
            <div className="flex items-center justify-between gap-3 rounded-md border border-rose-500/30 bg-rose-500/10 px-3.5 py-2 text-xs text-rose-700 dark:text-[#FF7383]">
              <span>Working Draft validation error (fix before creating a draft PR): {draftDiffError}</span>
            </div>
          )}
          {!draftDiffError && draftDiff?.has_changes && (
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[#FF9830]/35 bg-[#FF9830]/10 px-3.5 py-2 text-xs">
              <div className="flex items-center gap-2 text-amber-900 dark:text-[#FF9830]">
                <FileDiff className="h-3.5 w-3.5 shrink-0" />
                <span>
                  Unpublished Working Draft changes vs rev #{draftDiff.base_revision}:{' '}
                  <strong className="mono">
                    +{draftDiff.added} ~{draftDiff.modified} -{draftDiff.removed}
                  </strong>
                  {draftDiffSummary && (
                    <span className="ml-2 text-slate-500 dark:text-[#8E95A5] mono">
                      ({draftDiffSummary})
                    </span>
                  )}
                </span>
              </div>
              {canCreatePR && (
                <Button size="sm" variant="primary" onClick={() => openCreatePRDrawer([])}>
                  <GitPullRequest className="h-3.5 w-3.5" /> {t('pages.changes.newPrBtn')}
                </Button>
              )}
            </div>
          )}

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
                  { label: 'Mode', sortKey: 'mode' },
                  { label: 'Status', sortKey: 'status' },
                  { label: 'Author / Reviewer', sortKey: 'author' },
                  { label: 'Release', sortKey: 'release' },
                  { label: 'Created', sortKey: 'created' },
                ]}
              >
                {sortRows(prs, prSort, {
                  title: (pr) => pr.title,
                  mode: (pr) => pr.mode,
                  status: (pr) => pr.status,
                  author: (pr) => pr.author_name,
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
                    <td className="py-2.5 px-3">
                      <Badge tone={pr.mode === 'replace' ? 'purple' : 'blue'}>{pr.mode}</Badge>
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
      )}

      {tab === 'commits' && (
        <Panel
          title="Private Declarative Commits"
          subtitle="Select one or more commits and click Create Pull Request in the top-right corner to bundle them into a PR."
          actions={
            commits.length > 0 && (
              <div className="flex items-center gap-2">
                <label className="inline-flex items-center gap-1.5 text-xs text-slate-600 dark:text-[#CCCCDC] cursor-pointer select-none">
                  <input
                    type="checkbox"
                    checked={allCommitsSelected}
                    onChange={toggleSelectAllCommits}
                  />
                  <span>Select all</span>
                </label>
                {selectedCommitIds.length > 0 && (
                  <Button size="sm" variant="ghost" onClick={() => setSelectedCommitIds([])}>
                    Clear ({selectedCommitIds.length})
                  </Button>
                )}
              </div>
            )
          }
        >
          {commits.length === 0 ? (
            <EmptyState
              icon={<GitCommitHorizontal className="h-5 w-5" />}
              title="No commits saved yet"
              description="Create a declarative commit by forking the current draft or pasting JSON."
              action={
                canCommit && (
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
                '',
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
              }).map((c) => {
                const checked = selectedCommitIds.includes(c.id);
                return (
                  <tr
                    key={c.id}
                    onClick={() => toggleCommitSelection(c.id)}
                    className={
                      checked
                        ? 'bg-[#FF780A]/8 hover:bg-[#FF780A]/12 cursor-pointer'
                        : 'hover:bg-slate-50 dark:hover:bg-[#22252B]/60 cursor-pointer'
                    }
                  >
                    <td
                      className="py-2.5 pl-3 pr-1 w-8"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <input
                        type="checkbox"
                        aria-label={`Select commit ${c.id}`}
                        checked={checked}
                        onChange={() => toggleCommitSelection(c.id)}
                      />
                    </td>
                    <td className="py-2.5 px-3">
                      <div className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{c.message}</div>
                      <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5]">
                        {c.id} · {shortHash(c.payload_hash, 10)} · base rev #{c.base_revision}
                      </div>
                    </td>
                    <td className="py-2.5 px-3">
                      <Badge tone={c.mode === 'replace' ? 'purple' : 'blue'}>{c.mode}</Badge>
                    </td>
                    <td className="py-2.5 px-3 mono text-[12px]">{c.summary}</td>
                    <td className="py-2.5 px-3 mono text-[12px]">{c.author_name}</td>
                    <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                      {formatRelativeTime(c.created_at)}
                    </td>
                    <td
                      className="py-2.5 px-3 flex items-center gap-1.5"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <Button size="sm" onClick={() => void openInspectCommit(c)}>
                        <FileDiff className="w-3.5 h-3.5" /> Diff
                      </Button>
                      {canCommit && (
                        <Button size="sm" variant="danger" onClick={() => setDeleteCommitTarget(c)}>
                          <Trash2 className="w-3.5 h-3.5" />
                        </Button>
                      )}
                    </td>
                  </tr>
                );
              })}
            </Table>
          )}
        </Panel>
      )}

      {tab === 'discussions' && (
        <Panel
          title="Discussions"
          subtitle="Design threads, routing questions, security reviews, and PR-linked conversations"
          actions={
            <div className="flex items-center gap-1">
              {(['', 'open', 'closed'] as const).map((st) => (
                <Button
                  key={st || 'all'}
                  size="sm"
                  variant={discStatusFilter === st ? 'primary' : 'ghost'}
                  onClick={() => setDiscStatusFilter(st)}
                >
                  {st || 'all'}
                </Button>
              ))}
            </div>
          }
        >
          {visibleDiscussions.length === 0 ? (
            <EmptyState
              icon={<MessageSquare className="h-5 w-5" />}
              title="No discussions found"
              description="Start a thread to discuss gateway routing, security posture, or an open Pull Request."
              action={
                canComment && (
                  <Button variant="primary" size="sm" onClick={() => setNewDiscDrawerOpen(true)}>
                    <Plus className="h-3.5 w-3.5" /> New Discussion
                  </Button>
                )
              }
            />
          ) : (
            <Table
              sort={discSort}
              onSort={setDiscSort}
              headers={[
                { label: 'Title & Labels', sortKey: 'title' },
                { label: 'Linked PR', sortKey: 'linked_pr' },
                { label: 'Status', sortKey: 'status' },
                { label: 'Author', sortKey: 'author' },
                { label: 'Comments', sortKey: 'comments' },
                { label: 'Updated', sortKey: 'updated' },
              ]}
            >
              {sortRows(visibleDiscussions, discSort, {
                title: (d) => d.title,
                linked_pr: (d) => d.linked_pr_id ?? '',
                status: (d) => d.status,
                author: (d) => d.author_name,
                comments: (d) => d.comment_count ?? 0,
                updated: (d) => Date.parse(d.updated_at),
              }).map((d) => (
                <tr
                  key={d.id}
                  onClick={() => void openDiscussionDetail(d.id)}
                  className="hover:bg-slate-50 dark:hover:bg-[#22252B]/70 cursor-pointer"
                >
                  <td className="py-2.5 px-3">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{d.title}</span>
                      {(d.labels ?? []).map((lbl) => (
                        <Badge key={lbl} tone="neutral">
                          {lbl}
                        </Badge>
                      ))}
                    </div>
                    <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5] mt-0.5">
                      {d.id}
                    </div>
                  </td>
                  <td
                    className="py-2.5 px-3"
                    onClick={(e) => {
                      if (d.linked_pr_id) {
                        e.stopPropagation();
                        void openPRDetail(d.linked_pr_id);
                      }
                    }}
                  >
                    {d.linked_pr_id ? (
                      <Badge tone="blue" className="mono cursor-pointer">
                        <GitPullRequest className="h-3 w-3" /> {d.linked_pr_id}
                      </Badge>
                    ) : (
                      <span className="text-slate-400">—</span>
                    )}
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone={d.status === 'open' ? 'emerald' : 'neutral'}>{d.status}</Badge>
                  </td>
                  <td className="py-2.5 px-3 mono text-[12px]">{d.author_name}</td>
                  <td className="py-2.5 px-3">
                    <span className="inline-flex items-center gap-1 text-xs text-slate-500 dark:text-[#8E95A5]">
                      <MessageSquare className="h-3.5 w-3.5" /> {d.comment_count ?? 0}
                    </span>
                  </td>
                  <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                    {formatRelativeTime(d.updated_at)}
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Panel>
      )}

      <Drawer
        open={prDrawerOpen}
        onClose={() => setPrDrawerOpen(false)}
        title={prCommitIds.length > 0 ? `Create Pull Request (${prCommitIds.length} commit${prCommitIds.length > 1 ? 's' : ''})` : 'Create Pull Request (Working Draft)'}
        subtitle={
          prCommitIds.length > 0
            ? `Bundling commits: ${prCommitIds.join(', ')}`
            : draftDiffSummary || 'Snapshot of current Working Draft'
        }
        width={prCommitIds.length > 0 ? 'max-w-xl' : 'max-w-3xl'}
        footer={
          <>
            <Button onClick={() => setPrDrawerOpen(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void handleCreatePR()} disabled={prCreating}>
              <GitPullRequest className="h-3.5 w-3.5" />
              {prCreating ? 'Creating…' : t('pages.changes.newPrBtn')}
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
            rows={3}
            value={prDesc}
            onChange={(e) => setPrDesc(e.target.value)}
            placeholder="Describe traffic impact, validation notes, and rollback plan…"
          />
        </Field>
        {prCommitIds.length > 0 ? (
          <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#111217]/60 p-3 space-y-2">
            <div className="text-[11.5px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">
              Included Commits ({prCommitIds.length})
            </div>
            <div className="space-y-1.5">
              {prCommitIds.map((cid) => {
                const c = commits.find((x) => x.id === cid);
                return (
                  <div key={cid} className="flex items-center justify-between text-xs gap-2">
                    <span className="font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                      {c?.message ?? cid}
                    </span>
                    <span className="mono text-[11px] text-slate-500 dark:text-[#8E95A5] shrink-0">
                      {cid} · {c?.mode ?? 'merge'}
                    </span>
                  </div>
                );
              })}
            </div>
          </div>
        ) : (
          draftDiff && (
            <div className="space-y-1.5">
              <div className="text-xs font-medium text-[#24292E] dark:text-[#CCCCDC]">
                Working Draft Diff vs Active Release (rev #{draftDiff.base_revision})
              </div>
              <SpecDiffView
                diff={{
                  added: draftDiff.added,
                  modified: draftDiff.modified,
                  removed: draftDiff.removed,
                  items: draftDiff.items ?? [],
                }}
                emptyText={`Working Draft matches Active Release (rev #${draftDiff.base_revision}).`}
              />
            </div>
          )
        )}
      </Drawer>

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

      <Drawer
        open={Boolean(activePR)}
        onClose={() => setActivePR(null)}
        title={activePR ? activePR.title : ''}
        subtitle={
          activePR
            ? `${activePR.id} · mode=${activePR.mode}${activePR.commit_ids?.length ? ` · ${activePR.commit_ids.length} commit${activePR.commit_ids.length > 1 ? 's' : ''}` : ''} · author=${activePR.author_name} · base rev #${activePR.base_revision}`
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
                  <Button variant="primary" onClick={() => setConfirmMergeOpen(true)} disabled={actionBusy}>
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
              <div className="flex flex-wrap items-center justify-between gap-2 rounded border border-[#FF9830]/40 bg-[#FF9830]/10 px-3 py-2 text-xs text-amber-900 dark:text-[#FF9830]">
                <div className="flex items-center gap-2">
                  <AlertTriangle className="h-4 w-4 shrink-0" />
                  <span>
                    Base revision #{activePR.base_revision} is behind active live revision #{activePR.live_revision}.
                  </span>
                </div>
                {canCreatePR && (
                  <Button size="sm" variant="amber" onClick={() => void handleRebase()} disabled={actionBusy}>
                    <RefreshCw className="h-3 w-3" /> Rebase on rev #{activePR.live_revision}
                  </Button>
                )}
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
          </div>
        )}
      </Drawer>

      <Drawer
        open={newDiscDrawerOpen}
        onClose={() => setNewDiscDrawerOpen(false)}
        title="New Discussion"
        subtitle="Open a design, routing, or security discussion thread"
        width="max-w-xl"
        footer={
          <>
            <Button onClick={() => setNewDiscDrawerOpen(false)}>Cancel</Button>
            <Button
              variant="primary"
              onClick={() => void handleCreateDiscussion()}
              disabled={discCreating || discTitle.trim().length < 2}
            >
              <MessageSquare className="h-3.5 w-3.5" />
              {discCreating ? 'Creating…' : 'Start Discussion'}
            </Button>
          </>
        }
      >
        <Field label="Title" required>
          <Input
            value={discTitle}
            onChange={(e) => setDiscTitle(e.target.value)}
            placeholder="Should /v2/ checkout routes enforce mTLS?"
          />
        </Field>
        <Field label="Linked PR (optional)">
          <Select value={discLinkedPR} onChange={(e) => setDiscLinkedPR(e.target.value)}>
            <option value="">None</option>
            {prs.map((pr) => (
              <option key={pr.id} value={pr.id}>
                {pr.id} — {pr.title} ({pr.status})
              </option>
            ))}
          </Select>
        </Field>
        <Field label="Labels" hint="Comma-separated (e.g. routing, security, question)">
          <Input
            value={discLabelsRaw}
            onChange={(e) => setDiscLabelsRaw(e.target.value)}
            placeholder="routing, security, question"
          />
        </Field>
        <Field label="Body">
          <Textarea
            rows={6}
            value={discBody}
            onChange={(e) => setDiscBody(e.target.value)}
            placeholder="Provide context, tradeoffs, or questions for the team…"
          />
        </Field>
      </Drawer>

      <Drawer
        open={Boolean(activeDisc)}
        onClose={() => {
          setActiveDisc(null);
          setDiscReply('');
        }}
        title={activeDisc ? activeDisc.title : ''}
        subtitle={
          activeDisc
            ? `${activeDisc.id} · started by ${activeDisc.author_name} · updated ${formatRelativeTime(activeDisc.updated_at)}`
            : ''
        }
        width="max-w-3xl"
        footer={
          activeDisc && (
            <div className="flex flex-wrap items-center justify-between gap-3 w-full">
              <div className="flex flex-wrap items-center gap-2">
                <Badge tone={activeDisc.status === 'open' ? 'emerald' : 'neutral'}>
                  {activeDisc.status}
                </Badge>
                {activeDisc.linked_pr_id && (
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => {
                      const prId = activeDisc.linked_pr_id;
                      if (!prId) return;
                      setActiveDisc(null);
                      void openPRDetail(prId);
                    }}
                  >
                    <GitPullRequest className="h-3.5 w-3.5" /> Open {activeDisc.linked_pr_id}
                  </Button>
                )}
              </div>
              {canComment && (
                <Button
                  size="sm"
                  variant={activeDisc.status === 'open' ? 'secondary' : 'primary'}
                  onClick={() => void handleToggleDiscussionStatus()}
                  disabled={discStatusBusy}
                >
                  {activeDisc.status === 'open' ? (
                    <>
                      <XCircle className="h-3.5 w-3.5" /> Close Discussion
                    </>
                  ) : (
                    <>
                      <RotateCcw className="h-3.5 w-3.5" /> Reopen Discussion
                    </>
                  )}
                </Button>
              )}
            </div>
          )
        }
      >
        {discLoading || !activeDisc ? (
          <div className="py-10 text-center text-xs text-slate-500">Loading discussion…</div>
        ) : (
          <div className="space-y-4">
            {(activeDisc.labels ?? []).length > 0 && (
              <div className="flex flex-wrap items-center gap-1.5">
                {activeDisc.labels.map((lbl) => (
                  <Badge key={lbl} tone="blue">
                    {lbl}
                  </Badge>
                ))}
              </div>
            )}

            {activeDisc.body && (
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F4F5F5] dark:bg-[#141619] p-3 text-xs whitespace-pre-wrap text-[#24292E] dark:text-[#CCCCDC]">
                {activeDisc.body}
              </div>
            )}

            <div className="space-y-2.5">
              <div className="text-[11.5px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                Replies ({activeDisc.comments?.length ?? 0})
              </div>
              {(activeDisc.comments ?? []).length === 0 ? (
                <EmptyState
                  icon={<MessageSquare className="h-4 w-4" />}
                  title="No replies yet"
                  description="Add the first reply to continue this thread."
                />
              ) : (
                <div className="space-y-2.5">
                  {activeDisc.comments.map((cm) => (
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
            </div>

            {canComment && (
              <div className="space-y-2 pt-3 border-t border-[#DCE1E7] dark:border-[#2C3235]">
                <Textarea
                  rows={3}
                  value={discReply}
                  onChange={(e) => setDiscReply(e.target.value)}
                  placeholder="Write a reply…"
                />
                <div className="flex justify-end">
                  <Button
                    size="sm"
                    variant="primary"
                    onClick={() => void handlePostDiscussionReply()}
                    disabled={discReplyBusy || !discReply.trim()}
                  >
                    <Send className="h-3.5 w-3.5" /> Post Reply
                  </Button>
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
