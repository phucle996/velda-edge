import { useCallback, useEffect, useMemo, useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  FileDiff,
  GitCommitHorizontal,
  GitPullRequest,
  MessageSquare,
  Plus,
  RefreshCw,
  Trash2,
} from 'lucide-react';
import { apiRequest, formatRelativeTime, shortHash } from '../../api/client';
import type {
  ChangeCommit,
  ChangeRequest,
  DiffSummary,
  Discussion,
  ListResponse,
} from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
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
import { SpecDiffView } from './SpecDiffView';

const DEFAULT_COMMIT_TEMPLATE = JSON.stringify(
  {
    plugins: [
      {
        id: 'rl-edge-default',
        kind: 'rate_limit',
        config: { rate_per_second: 500 },
      },
    ],
  },
  null,
  2,
);

export function ChangesPage() {
  const { user, can } = useAuth();
  const { t } = useTranslation();
  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams();

  const canCommit = can('changes:commit');
  const canCreatePR = can('changes:pr:create');
  const canComment = can('changes:pr:comment');
  const isAdmin = user?.role === 'admin';
  const canManageCommit = (c: ChangeCommit) => isAdmin || c.author_id === user?.id;

  const [tab, setTab] = useState<'prs' | 'commits' | 'discussions'>('prs');
  const [statusFilter, setStatusFilter] = useState<string>('');
  const [commitScope, setCommitScope] = useState<'unmerged' | 'all'>('unmerged');
  const [commitOwner, setCommitOwner] = useState<'all' | 'mine'>(isAdmin ? 'all' : 'mine');

  const [prs, setPRs] = useState<ChangeRequest[]>([]);
  const [commits, setCommits] = useState<ChangeCommit[]>([]);
  const [myUnmergedCount, setMyUnmergedCount] = useState(0);
  const [discussions, setDiscussions] = useState<Discussion[]>([]);
  const [discStatusFilter, setDiscStatusFilter] = useState<string>('');

  const [prSort, setPrSort] = useState<SortState | null>({ key: 'created', dir: 'desc' });
  const [commitSort, setCommitSort] = useState<SortState | null>({ key: 'created', dir: 'desc' });
  const [discSort, setDiscSort] = useState<SortState | null>({ key: 'updated', dir: 'desc' });

  const [selectedCommitIds, setSelectedCommitIds] = useState<string[]>([]);

  const [newDiscDrawerOpen, setNewDiscDrawerOpen] = useState(false);
  const [discTitle, setDiscTitle] = useState('');
  const [discLinkedPR, setDiscLinkedPR] = useState('');
  const [discLabelsRaw, setDiscLabelsRaw] = useState('');
  const [discBody, setDiscBody] = useState('');
  const [discCreating, setDiscCreating] = useState(false);

  const [commitDrawerOpen, setCommitDrawerOpen] = useState(false);
  const [commitMsg, setCommitMsg] = useState('');
  const [commitMode, setCommitMode] = useState<'merge' | 'replace'>('merge');
  const [commitPayload, setCommitPayload] = useState(DEFAULT_COMMIT_TEMPLATE);
  const [commitEditorTab, setCommitEditorTab] = useState<'json' | 'diff'>('json');
  const [commitPreviewDiff, setCommitPreviewDiff] = useState<DiffSummary | null>(null);
  const [commitSaving, setCommitSaving] = useState(false);
  const [deleteCommitTarget, setDeleteCommitTarget] = useState<ChangeCommit | null>(null);

  const [inspectCommit, setInspectCommit] = useState<ChangeCommit | null>(null);
  const [inspectCommitDiff, setInspectCommitDiff] = useState<DiffSummary | null>(null);

  const load = useCallback(async () => {
    try {
      const commitParams = new URLSearchParams();
      if (commitScope === 'unmerged') commitParams.set('unmerged', '1');
      if (commitOwner === 'mine') commitParams.set('mine', '1');

      const [prRes, cmRes, myRes, discRes] = await Promise.all([
        apiRequest<ListResponse<ChangeRequest>>(
          `/api/v1/changes/prs${statusFilter ? `?status=${encodeURIComponent(statusFilter)}` : ''}`,
        ),
        apiRequest<ListResponse<ChangeCommit>>(`/api/v1/changes/commits?${commitParams.toString()}`),
        apiRequest<ListResponse<ChangeCommit>>('/api/v1/changes/commits?mine=1&unmerged=1'),
        apiRequest<ListResponse<Discussion>>('/api/v1/changes/discussions'),
      ]);
      setPRs(prRes.items ?? []);
      setCommits(cmRes.items ?? []);
      setMyUnmergedCount((myRes.items ?? []).length);
      setDiscussions(discRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load change requests');
    }
  }, [statusFilter, commitScope, commitOwner]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    const prId = searchParams.get('pr');
    const openPr = searchParams.get('openPr');
    const tabParam = searchParams.get('tab');
    if (prId) {
      navigate(`/changes/prs/${encodeURIComponent(prId)}`, { replace: true });
      return;
    }
    if (openPr === '1') {
      navigate('/changes/prs/new', { replace: true });
      return;
    }
    if (tabParam === 'commits' || tabParam === 'discussions' || tabParam === 'prs') {
      setTab(tabParam);
      const next = new URLSearchParams(searchParams);
      next.delete('tab');
      setSearchParams(next, { replace: true });
    }
  }, [searchParams, setSearchParams, navigate]);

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
      navigate(`/changes/discussions/${encodeURIComponent(created.id)}`);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to create discussion');
    } finally {
      setDiscCreating(false);
    }
  };

  const handleForkLiveRelease = async () => {
    try {
      const exp = await apiRequest<Record<string, unknown>>('/api/v1/config/export');
      setCommitPayload(
        JSON.stringify(
          {
            listeners: exp.listeners ?? [],
            upstreams: exp.upstreams ?? [],
            containers: exp.containers ?? [],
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
      toast.success('Forked live config snapshot into commit editor');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to fork live config');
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
      window.dispatchEvent(new Event('velda:draft-changed'));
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
      window.dispatchEvent(new Event('velda:draft-changed'));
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

  const toggleCommitSelection = (cid: string) => {
    setSelectedCommitIds((prev) =>
      prev.includes(cid) ? prev.filter((x) => x !== cid) : [...prev, cid],
    );
  };

  const selectableCommits = useMemo(
    () => commits.filter((c) => !c.merged_pr_id && (isAdmin || c.author_id === user?.id)),
    [commits, isAdmin, user?.id],
  );
  const allCommitsSelected =
    selectableCommits.length > 0 && selectableCommits.every((c) => selectedCommitIds.includes(c.id));

  const toggleSelectAllCommits = () => {
    if (allCommitsSelected) {
      setSelectedCommitIds([]);
    } else {
      setSelectedCommitIds(selectableCommits.map((c) => c.id));
    }
  };

  const goToNewPR = (explicitCommitIds?: string[]) => {
    const ids = explicitCommitIds ?? selectedCommitIds;
    if (ids.length > 0) {
      navigate(`/changes/prs/new?commits=${encodeURIComponent(ids.join(','))}`);
    } else {
      navigate('/changes/prs/new');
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
                <Plus className="w-3.5 h-3.5" /> New Discussion
              </Button>
            )}
            {tab === 'commits' && canCommit && (
              <Button
                onClick={() => {
                  setCommitEditorTab('json');
                  setCommitDrawerOpen(true);
                }}
              >
                <Plus className="w-3.5 h-3.5" /> New Commit
              </Button>
            )}
            {canCreatePR && (
              <Button variant="primary" onClick={() => goToNewPR()}>
                <GitPullRequest className="w-3.5 h-3.5" />{' '}
                {selectedCommitIds.length > 0
                  ? `Create PR (${selectedCommitIds.length} commit${selectedCommitIds.length > 1 ? 's' : ''})`
                  : 'New Pull Request'}
              </Button>
            )}
          </>
        }
      />

      {myUnmergedCount > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-[var(--velda-accent)]/35 dark:border-[var(--velda-accent-dark)]/35 bg-[var(--velda-accent)]/5 dark:bg-[var(--velda-accent-dark)]/10 px-4 py-2.5 text-xs">
          <div className="flex items-center gap-2 text-[#24292E] dark:text-[#F0F2F5]">
            <GitCommitHorizontal className="h-4 w-4 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] shrink-0" />
            <span>
              <strong>{user?.username}</strong> has{' '}
              <strong className="mono">{myUnmergedCount}</strong> staged personal commit
              {myUnmergedCount > 1 ? 's' : ''} ready to compare and open a Pull Request.
            </span>
          </div>
          {canCreatePR && (
            <Button size="sm" variant="primary" onClick={() => navigate('/changes/prs/new')}>
              <GitPullRequest className="h-3.5 w-3.5" /> Compare &amp; Create PR
            </Button>
          )}
        </div>
      )}

      <TabBar<'prs' | 'commits' | 'discussions'>
        active={tab}
        onChange={setTab}
        tabs={[
          {
            key: 'prs',
            label: 'Pull Requests',
            icon: GitPullRequest,
            count: prs.filter((p) => p.status === 'open' || p.status === 'approved').length,
          },
          {
            key: 'commits',
            label: 'Commits',
            icon: GitCommitHorizontal,
            count: commits.length,
          },
          {
            key: 'discussions',
            label: 'Discussions',
            icon: MessageSquare,
            count: openDiscussionsCount,
          },
        ]}
      />

      {tab === 'prs' && (
        <Panel
          title="Pull Requests"
          subtitle="Git-style config governance: review aggregated diffs, verify compiler checks, approve, and merge into immutable releases"
          actions={
            <div className="flex flex-wrap items-center gap-1">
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
              title="No Pull Requests yet"
              description="Edit any gateway resource or save a declarative commit, then compare and open a Pull Request."
              action={
                canCreatePR && (
                  <Button variant="primary" size="sm" onClick={() => navigate('/changes/prs/new')}>
                    <GitPullRequest className="h-3.5 w-3.5" /> New Pull Request
                  </Button>
                )
              }
            />
          ) : (
            <Table
              sort={prSort}
              onSort={setPrSort}
              headers={[
                { label: 'Pull Request', sortKey: 'title' },
                { label: 'Commits', sortKey: 'commits' },
                { label: 'Status', sortKey: 'status' },
                { label: 'Author', sortKey: 'author' },
                { label: 'Reviewer', sortKey: 'reviewer' },
                { label: 'Created', sortKey: 'created' },
              ]}
            >
              {sortRows(prs, prSort, {
                title: (pr) => pr.title,
                commits: (pr) => pr.commit_ids?.length ?? 0,
                status: (pr) => pr.status,
                author: (pr) => pr.author_name,
                reviewer: (pr) => pr.reviewer_name ?? '',
                created: (pr) => Date.parse(pr.created_at),
              }).map((pr) => (
                <tr
                  key={pr.id}
                  onClick={() => navigate(`/changes/prs/${encodeURIComponent(pr.id)}`)}
                  className="hover:bg-slate-50 dark:hover:bg-[#22252B]/70 cursor-pointer"
                >
                  <td className="py-2.5 px-3">
                    <div className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{pr.title}</div>
                    <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5]">
                      {pr.id} · base rev #{pr.base_revision}
                      {pr.applied_revision ? ` -> published rev #${pr.applied_revision}` : ''}
                      {pr.comment_count > 0 ? ` · ${pr.comment_count} comment${pr.comment_count > 1 ? 's' : ''}` : ''}
                    </div>
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone="blue" className="mono">
                      {pr.commit_ids?.length ?? 0} commit{(pr.commit_ids?.length ?? 0) === 1 ? '' : 's'}
                    </Badge>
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
                  <td className="py-2.5 px-3 mono text-[12px]">{pr.author_name}</td>
                  <td className="py-2.5 px-3 mono text-[12px] text-slate-500 dark:text-[#8E95A5]">
                    {pr.reviewer_name || '—'}
                  </td>
                  <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                    {formatRelativeTime(pr.created_at)}
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Panel>
      )}

      {tab === 'commits' && (
        <Panel
          title="Staged & Historical Commits"
          subtitle="Every resource edit creates an isolated personal commit. Select commits to compare and open a Pull Request."
          actions={
            <div className="flex flex-wrap items-center gap-2">
              <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] overflow-hidden text-xs">
                <button
                  type="button"
                  onClick={() => setCommitScope('unmerged')}
                  className={`px-2.5 py-1 cursor-pointer ${
                    commitScope === 'unmerged'
                      ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white font-medium'
                      : 'text-slate-600 dark:text-[#8E95A5]'
                  }`}
                >
                  Staged
                </button>
                <button
                  type="button"
                  onClick={() => setCommitScope('all')}
                  className={`px-2.5 py-1 cursor-pointer ${
                    commitScope === 'all'
                      ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white font-medium'
                      : 'text-slate-600 dark:text-[#8E95A5]'
                  }`}
                >
                  All
                </button>
              </div>
              <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] overflow-hidden text-xs">
                <button
                  type="button"
                  onClick={() => setCommitOwner('all')}
                  className={`px-2.5 py-1 cursor-pointer ${
                    commitOwner === 'all'
                      ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white font-medium'
                      : 'text-slate-600 dark:text-[#8E95A5]'
                  }`}
                >
                  Team
                </button>
                <button
                  type="button"
                  onClick={() => setCommitOwner('mine')}
                  className={`px-2.5 py-1 cursor-pointer ${
                    commitOwner === 'mine'
                      ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white font-medium'
                      : 'text-slate-600 dark:text-[#8E95A5]'
                  }`}
                >
                  Mine
                </button>
              </div>
              {selectableCommits.length > 0 && (
                <label className="inline-flex items-center gap-1.5 text-xs text-slate-600 dark:text-[#CCCCDC] cursor-pointer select-none ml-1">
                  <input type="checkbox" checked={allCommitsSelected} onChange={toggleSelectAllCommits} />
                  <span>Select all</span>
                </label>
              )}
              {selectedCommitIds.length > 0 && (
                <Button size="sm" variant="ghost" onClick={() => setSelectedCommitIds([])}>
                  Clear ({selectedCommitIds.length})
                </Button>
              )}
            </div>
          }
        >
          {commits.length === 0 ? (
            <EmptyState
              icon={<GitCommitHorizontal className="h-5 w-5" />}
              title="No commits found"
              description="Edit any Listener, Upstream, Route, Plugin, TLS, or ETP, or create a declarative JSON commit."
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
                { label: 'State', sortKey: 'state' },
                { label: 'Summary', sortKey: 'summary' },
                { label: 'Author', sortKey: 'author' },
                { label: 'Created', sortKey: 'created' },
                'Actions',
              ]}
            >
              {sortRows(commits, commitSort, {
                message: (c) => c.message,
                state: (c) => (c.merged_pr_id ? 'merged' : 'staged'),
                summary: (c) => c.summary,
                author: (c) => c.author_name,
                created: (c) => Date.parse(c.created_at),
              }).map((c) => {
                const isMerged = Boolean(c.merged_pr_id);
                const ownCommit = canManageCommit(c);
                const selectable = !isMerged && ownCommit;
                const checked = selectedCommitIds.includes(c.id);
                return (
                  <tr
                    key={c.id}
                    onClick={() => {
                      if (selectable) toggleCommitSelection(c.id);
                    }}
                    className={
                      checked
                        ? 'bg-[#FF780A]/8 hover:bg-[#FF780A]/12 cursor-pointer'
                        : !selectable
                          ? 'opacity-75 hover:bg-slate-50 dark:hover:bg-[#22252B]/40'
                          : 'hover:bg-slate-50 dark:hover:bg-[#22252B]/60 cursor-pointer'
                    }
                  >
                    <td className="py-2.5 pl-3 pr-1 w-8" onClick={(e) => e.stopPropagation()}>
                      <input
                        type="checkbox"
                        aria-label={`Select commit ${c.id}`}
                        disabled={!selectable}
                        title={!ownCommit ? 'Only the commit author or an admin can bundle this commit' : undefined}
                        checked={checked}
                        onChange={() => {
                          if (selectable) toggleCommitSelection(c.id);
                        }}
                      />
                    </td>
                    <td className="py-2.5 px-3">
                      <div className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{c.message}</div>
                      <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5]">
                        {c.id} · {shortHash(c.payload_hash, 10)} · base rev #{c.base_revision}
                      </div>
                    </td>
                    <td className="py-2.5 px-3">
                      {isMerged ? (
                        <Badge tone="emerald" className="mono">
                          merged · {c.merged_pr_id}
                        </Badge>
                      ) : (
                        <Badge tone="amber">staged</Badge>
                      )}
                    </td>
                    <td className="py-2.5 px-3 mono text-[12px]">{c.summary}</td>
                    <td className="py-2.5 px-3 mono text-[12px]">{c.author_name}</td>
                    <td className="py-2.5 px-3 text-slate-500 dark:text-[#8E95A5]">
                      {formatRelativeTime(c.created_at)}
                    </td>
                    <td className="py-2.5 px-3 flex items-center gap-1.5" onClick={(e) => e.stopPropagation()}>
                      <Button size="sm" onClick={() => void openInspectCommit(c)}>
                        <FileDiff className="w-3.5 h-3.5" /> Diff
                      </Button>
                      {!isMerged && canCommit && ownCommit && (
                        <Button
                          size="sm"
                          variant="danger"
                          title="Discard staged commit"
                          aria-label={`Delete commit ${c.id}`}
                          onClick={() => setDeleteCommitTarget(c)}
                        >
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
                  onClick={() => navigate(`/changes/discussions/${encodeURIComponent(d.id)}`)}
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
                    <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5] mt-0.5">{d.id}</div>
                  </td>
                  <td
                    className="py-2.5 px-3"
                    onClick={(e) => {
                      if (d.linked_pr_id) {
                        e.stopPropagation();
                        navigate(`/changes/prs/${encodeURIComponent(d.linked_pr_id)}`);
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

      {/* New Commit Drawer */}
      <Drawer
        open={commitDrawerOpen}
        onClose={() => setCommitDrawerOpen(false)}
        title="New Declarative Commit"
        subtitle="Stage an isolated JSON patch or full snapshot without affecting other operators."
        width="max-w-3xl"
        footer={
          <>
            <Button onClick={() => void handleForkLiveRelease()}>Fork Live Config</Button>
            <Button onClick={() => void handlePreviewCommitDiff()}>Preview Diff</Button>
            <Button
              variant="primary"
              disabled={commitSaving || commitMsg.trim().length < 2}
              onClick={() => void handleCreateCommit()}
            >
              {commitSaving ? 'Saving…' : 'Save Commit'}
            </Button>
          </>
        }
      >
        <div className="space-y-4">
          <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
            <div className="md:col-span-2">
              <Field label="Commit Message" required>
                <Input
                  value={commitMsg}
                  onChange={(e) => setCommitMsg(e.target.value)}
                  placeholder="chore(orders): add rate-limit plugin rl-orders-v1"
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

          <TabBar<'json' | 'diff'>
            active={commitEditorTab}
            onChange={setCommitEditorTab}
            tabs={[
              { key: 'json', label: 'Payload JSON' },
              { key: 'diff', label: 'Diff Preview', count: commitPreviewDiff?.items.length },
            ]}
          />

          {commitEditorTab === 'json' ? (
            <Textarea
              rows={16}
              className="mono text-xs"
              value={commitPayload}
              onChange={(e) => setCommitPayload(e.target.value)}
            />
          ) : commitPreviewDiff ? (
            <SpecDiffView diff={commitPreviewDiff} />
          ) : (
            <div className="py-8 text-center text-xs text-slate-500">Click "Preview Diff" to compute diff.</div>
          )}
        </div>
      </Drawer>

      {/* Inspect Single Commit Diff Drawer */}
      <Drawer
        open={Boolean(inspectCommit)}
        onClose={() => setInspectCommit(null)}
        title={inspectCommit ? inspectCommit.message : 'Commit Diff'}
        subtitle={
          inspectCommit
            ? `${inspectCommit.id} · by ${inspectCommit.author_name} · base rev #${inspectCommit.base_revision}`
            : undefined
        }
        width="max-w-3xl"
        footer={
          inspectCommit && !inspectCommit.merged_pr_id && canCreatePR && canManageCommit(inspectCommit) ? (
            <Button variant="primary" onClick={() => goToNewPR([inspectCommit.id])}>
              <GitPullRequest className="w-3.5 h-3.5" /> Open PR with This Commit
            </Button>
          ) : undefined
        }
      >
        {inspectCommitDiff ? (
          <SpecDiffView diff={inspectCommitDiff} />
        ) : (
          <div className="py-10 text-center text-xs text-slate-500">Computing commit diff…</div>
        )}
      </Drawer>

      {/* New Discussion Drawer */}
      <Drawer
        open={newDiscDrawerOpen}
        onClose={() => setNewDiscDrawerOpen(false)}
        title="New Discussion"
        subtitle="Start a design discussion, operational RFC, or PR-linked thread"
        width="max-w-2xl"
        footer={
          <>
            <Button variant="ghost" onClick={() => setNewDiscDrawerOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              disabled={discCreating || discTitle.trim().length < 2 || discBody.trim().length === 0}
              onClick={() => void handleCreateDiscussion()}
            >
              {discCreating ? 'Creating…' : 'Create Discussion'}
            </Button>
          </>
        }
      >
        <div className="space-y-3.5">
          <Field label="Title" required>
            <Input
              value={discTitle}
              onChange={(e) => setDiscTitle(e.target.value)}
              placeholder="RFC: Split Orders API onto dedicated mTLS listener"
            />
          </Field>
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <Field label="Labels (comma-separated)">
              <Input
                value={discLabelsRaw}
                onChange={(e) => setDiscLabelsRaw(e.target.value)}
                placeholder="rfc, security, routing"
              />
            </Field>
            <Field label="Linked Pull Request (optional)">
              <Select value={discLinkedPR} onChange={(e) => setDiscLinkedPR(e.target.value)}>
                <option value="">None</option>
                {prs.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.id} · {p.title}
                  </option>
                ))}
              </Select>
            </Field>
          </div>
          <Field label="Body" required>
            <Textarea
              rows={8}
              value={discBody}
              onChange={(e) => setDiscBody(e.target.value)}
              placeholder="Context, tradeoffs, and open questions for the team…"
            />
          </Field>
        </div>
      </Drawer>

      <ConfirmDialog
        open={Boolean(deleteCommitTarget)}
        title="Discard Staged Commit?"
        message={`Permanently delete staged commit "${deleteCommitTarget?.message}" (${deleteCommitTarget?.id})?`}
        confirmLabel="Delete Commit"
        onCancel={() => setDeleteCommitTarget(null)}
        onConfirm={() => void handleDeleteCommit()}
      />
    </div>
  );
}
