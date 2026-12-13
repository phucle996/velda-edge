import { useCallback, useEffect, useState } from 'react';
import { Link, useNavigate, useParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowLeft,
  CheckCircle2,
  FileDiff,
  GitCommit,
  GitMerge,
  GitPullRequest,
  MessageSquare,
  RefreshCw,
  Send,
  XCircle,
} from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { ChangeRequestDetail, PRCheck } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  Field,
  Input,
  Panel,
  Textarea,
  cn,
} from '../../components/ui';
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
            {check.status === 'pass' ? 'Passed' : check.status === 'warn' ? 'Pending' : 'Blocked'}
          </Badge>
        </div>
        <p className="text-[11.5px] text-slate-500 dark:text-[#8E95A5] mt-0.5 break-words mono">{check.detail}</p>
      </div>
    </div>
  );
}

export function PRDetailPage() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const { user, can } = useAuth();

  const canComment = can('changes:pr:comment');
  const canReview = can('changes:pr:review');
  const canCreatePR = can('changes:pr:create');
  const canMerge = can('changes:pr:merge');

  const [pr, setPR] = useState<ChangeRequestDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [notFound, setNotFound] = useState(false);
  const [tab, setTab] = useState<'conversation' | 'commits' | 'diff'>('conversation');

  const [commentBody, setCommentBody] = useState('');
  const [commentBusy, setCommentBusy] = useState(false);
  const [reviewNote, setReviewNote] = useState('');
  const [actionBusy, setActionBusy] = useState(false);
  const [confirmMergeOpen, setConfirmMergeOpen] = useState(false);

  const load = useCallback(async (silent = false) => {
    if (!id) return;
    if (!silent) setLoading(true);
    setNotFound(false);
    try {
      const detail = await apiRequest<ChangeRequestDetail>(
        `/api/v1/changes/prs/${encodeURIComponent(id)}`,
      );
      setPR(detail);
    } catch (err) {
      if (!silent) setNotFound(true);
      toast.error(err instanceof Error ? err.message : 'Failed to load Pull Request');
    } finally {
      if (!silent) setLoading(false);
    }
  }, [id]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleComment = async () => {
    if (!pr || !commentBody.trim()) return;
    setCommentBusy(true);
    try {
      await apiRequest(`/api/v1/changes/prs/${encodeURIComponent(pr.id)}/comments`, {
        method: 'POST',
        body: { body: commentBody.trim() },
      });
      setCommentBody('');
      await load(true);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to post comment');
    } finally {
      setCommentBusy(false);
    }
  };

  const handleReview = async (approve: boolean) => {
    if (!pr) return;
    setActionBusy(true);
    try {
      await apiRequest(
        `/api/v1/changes/prs/${encodeURIComponent(pr.id)}/${approve ? 'approve' : 'reject'}`,
        {
          method: 'POST',
          body: { comment: reviewNote.trim() },
        },
      );
      toast.success(approve ? `Approved ${pr.id}` : `Rejected ${pr.id}`);
      setReviewNote('');
      await load(true);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Review action failed');
      await load(true);
    } finally {
      setActionBusy(false);
    }
  };

  const handleRebase = async () => {
    if (!pr) return;
    setActionBusy(true);
    try {
      const updated = await apiRequest<ChangeRequestDetail>(
        `/api/v1/changes/prs/${encodeURIComponent(pr.id)}/rebase`,
        { method: 'POST' },
      );
      setPR(updated);
      toast.success(`Rebased ${pr.id} onto Release #${updated.base_revision}`);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Rebase failed');
      await load(true);
    } finally {
      setActionBusy(false);
    }
  };

  const handleMerge = async () => {
    if (!pr) return;
    setActionBusy(true);
    try {
      const res = await apiRequest<{ release: { revision: number } }>(
        `/api/v1/changes/prs/${encodeURIComponent(pr.id)}/merge`,
        { method: 'POST' },
      );
      toast.success(`Merged & published Release rev #${res.release.revision}`);
      setConfirmMergeOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load(true);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Merge failed');
      setConfirmMergeOpen(false);
      await load(true);
    } finally {
      setActionBusy(false);
    }
  };

  if (loading) {
    return <div className="py-16 text-center text-xs text-slate-500">Loading Pull Request…</div>;
  }

  if (notFound || !pr) {
    return (
      <EmptyState
        icon={<GitPullRequest className="w-5 h-5" />}
        title="Pull Request not found"
        description="This change request does not exist or could not be loaded."
        action={
          <Button onClick={() => navigate('/changes')}>
            <ArrowLeft className="w-3.5 h-3.5" /> Back to Change Requests
          </Button>
        }
      />
    );
  }

  const statusTone =
    pr.status === 'merged'
      ? 'emerald'
      : pr.status === 'approved'
        ? 'blue'
        : pr.status === 'rejected'
          ? 'rose'
          : 'amber';

  const isSelfAuthor =
    user?.role !== 'admin' &&
    (user?.id === pr.author_id || (pr.commits ?? []).some((c) => c.author_id === user?.id));
  const canRebase =
    user?.role === 'admin' || canMerge || (canCreatePR && user?.id === pr.author_id);
  const hasFailedCheck = (pr.checks ?? []).some((c) => c.status === 'fail');

  return (
    <div className="space-y-4">
      {/* Header */}
      <div className="space-y-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Link
            to="/changes"
            className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-500 hover:text-[#24292E] dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]"
          >
            <ArrowLeft className="w-3.5 h-3.5" /> Back to Pull Requests
          </Link>
          <Button size="sm" onClick={() => void load(true)}>
            <RefreshCw className="w-3.5 h-3.5" /> Refresh
          </Button>
        </div>

        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="space-y-1.5 min-w-0">
            <h1 className="text-xl font-bold tracking-tight text-[#24292E] dark:text-[#F0F2F5] break-words">
              {pr.title}{' '}
              <span className="mono text-sm font-normal text-slate-400 dark:text-[#6E7687]">{pr.id}</span>
            </h1>
            <div className="flex flex-wrap items-center gap-2 text-xs text-slate-500 dark:text-[#8E95A5]">
              <Badge tone={statusTone}>{pr.status}</Badge>
              {pr.applied_revision != null && (
                <Link to="/releases">
                  <Badge tone="emerald">Published rev #{pr.applied_revision}</Badge>
                </Link>
              )}
              <span>
                <strong className="text-[#24292E] dark:text-[#F0F2F5]">{pr.author_name}</strong> wants to merge{' '}
                {pr.commit_ids.length > 0 ? `${pr.commit_ids.length} commit(s)` : 'snapshot'} into{' '}
                <code className="mono text-[#24292E] dark:text-[#F0F2F5]">Release #{pr.base_revision}</code> · opened{' '}
                {formatRelativeTime(pr.created_at)}
              </span>
            </div>
          </div>
        </div>
      </div>

      {/* Stale Base Conflict Banner */}
      {pr.stale_base && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[#FF9830]/40 bg-[#FF9830]/10 px-4 py-3 text-xs text-amber-900 dark:text-[#FF9830]">
          <div className="flex items-center gap-2">
            <AlertTriangle className="w-4 h-4 shrink-0" />
            <span>
              <strong>Base conflict detected:</strong> Base revision #{pr.base_revision} is behind active live revision #
              {pr.live_revision}. Rebase onto rev #{pr.live_revision} and re-approve before merging.
            </span>
          </div>
          {canRebase && (
            <Button size="sm" variant="amber" onClick={() => void handleRebase()} disabled={actionBusy}>
              <RefreshCw className="w-3.5 h-3.5" /> Rebase on rev #{pr.live_revision}
            </Button>
          )}
        </div>
      )}

      {/* GitHub PR Tabs */}
      <div className="flex items-center gap-1 border-b border-[#DCE1E7] dark:border-[#2C3235] overflow-x-auto">
        <button
          type="button"
          onClick={() => setTab('conversation')}
          className={cn(
            'inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium border-b-2 -mb-px transition-colors cursor-pointer shrink-0',
            tab === 'conversation'
              ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 hover:text-[#24292E] dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]',
          )}
        >
          <MessageSquare className="w-3.5 h-3.5" />
          Conversation
          <span className="rounded-full bg-slate-200/80 dark:bg-[#22252B] px-1.5 py-0.5 text-[10px] mono">
            {pr.comments.length}
          </span>
        </button>

        <button
          type="button"
          onClick={() => setTab('commits')}
          className={cn(
            'inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium border-b-2 -mb-px transition-colors cursor-pointer shrink-0',
            tab === 'commits'
              ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 hover:text-[#24292E] dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]',
          )}
        >
          <GitCommit className="w-3.5 h-3.5" />
          Commits
          <span className="rounded-full bg-slate-200/80 dark:bg-[#22252B] px-1.5 py-0.5 text-[10px] mono">
            {pr.commits?.length ?? pr.commit_ids.length}
          </span>
        </button>

        <button
          type="button"
          onClick={() => setTab('diff')}
          className={cn(
            'inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium border-b-2 -mb-px transition-colors cursor-pointer shrink-0',
            tab === 'diff'
              ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 hover:text-[#24292E] dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]',
          )}
        >
          <FileDiff className="w-3.5 h-3.5" />
          Config Changed
          <span className="rounded-full bg-slate-200/80 dark:bg-[#22252B] px-1.5 py-0.5 text-[10px] mono">
            {pr.diff_summary?.items?.length ?? 0}
          </span>
        </button>
      </div>

      {tab === 'diff' ? (
        <Panel
          title="Aggregated Config Diff"
          subtitle={`Comparing proposed bundle against base Release #${pr.base_revision}`}
        >
          {pr.diff_summary ? (
            <SpecDiffView diff={pr.diff_summary} emptyText="No config changes recorded in this Pull Request." />
          ) : (
            <div className="py-8 text-center text-xs text-slate-500">No diff available.</div>
          )}
        </Panel>
      ) : tab === 'commits' ? (
        <Panel
          title="Included Commits"
          subtitle="Immutable commits bundled into this Pull Request in chronological order"
        >
          {(pr.commits ?? []).length === 0 ? (
            <EmptyState
              icon={<GitCommit className="w-5 h-5" />}
              title="No commits linked"
              description="This Pull Request was created from a full snapshot."
            />
          ) : (
            <div className="divide-y divide-[#DCE1E7] dark:divide-[#262A31]">
              {(pr.commits ?? []).map((c) => (
                <div key={c.id} className="py-3 flex flex-wrap items-center justify-between gap-2">
                  <div className="min-w-0">
                    <div className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">{c.message}</div>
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
        </Panel>
      ) : (
        <div className="grid grid-cols-1 xl:grid-cols-[minmax(0,1fr)_300px] gap-4 items-start">
          {/* Conversation Timeline + Checks & Merge Box */}
          <div className="space-y-4 min-w-0">
            <Panel
              title={`${pr.author_name} opened this Pull Request`}
              subtitle={formatRelativeTime(pr.created_at)}
            >
              <div className="text-xs text-[#24292E] dark:text-[#E6E9F0] whitespace-pre-wrap leading-relaxed">
                {pr.description || <span className="italic text-slate-400">No description provided.</span>}
              </div>
            </Panel>

            {pr.review_comment && (
              <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-4 py-3 text-xs flex items-start gap-2.5">
                {pr.status === 'rejected' ? (
                  <XCircle className="w-4 h-4 text-[#F2495C] shrink-0 mt-0.5" />
                ) : (
                  <CheckCircle2 className="w-4 h-4 text-[#73BF69] shrink-0 mt-0.5" />
                )}
                <div className="min-w-0">
                  <div className="font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                    {pr.reviewer_name || 'Reviewer'} {pr.status === 'rejected' ? 'rejected' : 'approved'} this PR
                    {pr.reviewed_at && (
                      <span className="ml-2 font-normal text-slate-500 dark:text-[#8E95A5]">
                        {formatRelativeTime(pr.reviewed_at)}
                      </span>
                    )}
                  </div>
                  <p className="text-slate-600 dark:text-[#B8C0CC] mt-1 whitespace-pre-wrap">{pr.review_comment}</p>
                </div>
              </div>
            )}

            {/* Comments */}
            {pr.comments.length > 0 && (
              <div className="space-y-3">
                {pr.comments.map((cm) => (
                  <div
                    key={cm.id}
                    className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] overflow-hidden"
                  >
                    <div className="flex items-center justify-between px-4 py-2 bg-slate-50/70 dark:bg-[#141619] border-b border-[#DCE1E7] dark:border-[#262A31] text-[11.5px]">
                      <span className="font-semibold text-[#24292E] dark:text-[#F0F2F5]">{cm.author_name}</span>
                      <span className="text-slate-500 dark:text-[#8E95A5]">{formatRelativeTime(cm.created_at)}</span>
                    </div>
                    <div className="px-4 py-3 text-xs text-[#24292E] dark:text-[#E6E9F0] whitespace-pre-wrap">
                      {cm.body}
                    </div>
                  </div>
                ))}
              </div>
            )}

            {/* GitHub-style Checks + Review/Merge Box */}
            <Panel
              title="Checks & Merge Status"
              subtitle="Live validation checks and governance gates"
            >
              <div className="space-y-4">
                {(pr.checks ?? []).length > 0 && (
                  <div>
                    {(pr.checks ?? []).map((chk) => (
                      <CheckRow key={chk.id} check={chk} />
                    ))}
                  </div>
                )}

                {pr.status === 'open' && canReview && (
                  <div className="space-y-3 pt-2 border-t border-[#DCE1E7] dark:border-[#262A31]">
                    <Field label="Review note">
                      <Input
                        value={reviewNote}
                        onChange={(e) => setReviewNote(e.target.value)}
                        placeholder="Optional review note (e.g. LGTM, verified rate limits & probes)…"
                      />
                    </Field>
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      {isSelfAuthor ? (
                        <span className="text-[11.5px] text-amber-700 dark:text-[#FF9830]">
                          Separation of duties: ask another reviewer to approve your PR.
                        </span>
                      ) : (
                        <span className="text-[11.5px] text-slate-500 dark:text-[#8E95A5]">
                          Reviewers approve or reject; operators merge approved PRs.
                        </span>
                      )}
                      <div className="flex items-center gap-2">
                        <Button
                          variant="danger"
                          onClick={() => void handleReview(false)}
                          disabled={actionBusy}
                        >
                          <XCircle className="w-3.5 h-3.5" /> Reject
                        </Button>
                        <Button
                          variant="primary"
                          onClick={() => void handleReview(true)}
                          disabled={actionBusy || isSelfAuthor}
                        >
                          <CheckCircle2 className="w-3.5 h-3.5" /> Approve
                        </Button>
                      </div>
                    </div>
                  </div>
                )}

                {pr.status === 'approved' && (
                  <div className="flex flex-wrap items-center justify-between gap-3 pt-2 border-t border-[#DCE1E7] dark:border-[#262A31]">
                    <div className="text-xs text-slate-600 dark:text-[#B8C0CC]">
                      {pr.stale_base
                        ? 'Rebase required before this PR can be merged.'
                        : hasFailedCheck
                          ? 'Resolve failing checks before merging.'
                          : 'Approved and ready to merge into an immutable Release.'}
                    </div>
                    <div className="flex items-center gap-2">
                      {pr.stale_base && canRebase && (
                        <Button variant="amber" onClick={() => void handleRebase()} disabled={actionBusy}>
                          <RefreshCw className="w-3.5 h-3.5" /> Rebase on rev #{pr.live_revision}
                        </Button>
                      )}
                      {canMerge && (
                        <Button
                          variant="primary"
                          onClick={() => setConfirmMergeOpen(true)}
                          disabled={actionBusy || pr.stale_base || hasFailedCheck}
                        >
                          <GitMerge className="w-3.5 h-3.5" /> Merge &amp; Publish Release
                        </Button>
                      )}
                    </div>
                  </div>
                )}

                {pr.status === 'merged' && (
                  <div className="flex items-center justify-between gap-3 pt-2 border-t border-[#DCE1E7] dark:border-[#262A31] text-xs">
                    <span className="text-emerald-700 dark:text-[#73BF69] font-medium">
                      Merged and published as Release #{pr.applied_revision}.
                    </span>
                    <Link
                      to="/releases"
                      className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#1C1F23] px-2.5 py-1 text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] hover:border-[var(--velda-accent)]"
                    >
                      View Releases
                    </Link>
                  </div>
                )}
              </div>
            </Panel>

            {/* Add Comment Box */}
            {canComment && (
              <Panel title="Add a Comment">
                <div className="space-y-3">
                  <Textarea
                    rows={3}
                    value={commentBody}
                    onChange={(e) => setCommentBody(e.target.value)}
                    placeholder="Leave a review comment or follow-up note…"
                  />
                  <div className="flex justify-end">
                    <Button
                      variant="primary"
                      disabled={commentBusy || !commentBody.trim()}
                      onClick={() => void handleComment()}
                    >
                      <Send className="w-3.5 h-3.5" /> {commentBusy ? 'Posting…' : 'Comment'}
                    </Button>
                  </div>
                </div>
              </Panel>
            )}
          </div>

          {/* Right Metadata Sidebar */}
          <aside className="space-y-4">
            <Panel title="Metadata">
              <dl className="space-y-2.5 text-xs">
                <div className="flex items-center justify-between gap-2">
                  <dt className="text-slate-500 dark:text-[#8E95A5]">Status</dt>
                  <dd><Badge tone={statusTone}>{pr.status}</Badge></dd>
                </div>
                <div className="flex items-center justify-between gap-2">
                  <dt className="text-slate-500 dark:text-[#8E95A5]">Author</dt>
                  <dd className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{pr.author_name}</dd>
                </div>
                <div className="flex items-center justify-between gap-2">
                  <dt className="text-slate-500 dark:text-[#8E95A5]">Reviewer</dt>
                  <dd className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{pr.reviewer_name || 'Pending'}</dd>
                </div>
                <div className="flex items-center justify-between gap-2">
                  <dt className="text-slate-500 dark:text-[#8E95A5]">Base Revision</dt>
                  <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">rev #{pr.base_revision}</dd>
                </div>
                <div className="flex items-center justify-between gap-2">
                  <dt className="text-slate-500 dark:text-[#8E95A5]">Live Revision</dt>
                  <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">rev #{pr.live_revision}</dd>
                </div>
                <div className="flex items-center justify-between gap-2">
                  <dt className="text-slate-500 dark:text-[#8E95A5]">Commits</dt>
                  <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">{pr.commit_ids.length}</dd>
                </div>
                <div className="flex items-center justify-between gap-2">
                  <dt className="text-slate-500 dark:text-[#8E95A5]">Payload Hash</dt>
                  <dd className="mono text-[11px] text-[#24292E] dark:text-[#F0F2F5]">
                    {pr.payload_hash ? pr.payload_hash.slice(0, 12) : '—'}
                  </dd>
                </div>
                {pr.diff_summary && (
                  <div className="pt-2 border-t border-[#DCE1E7] dark:border-[#262A31] flex flex-wrap gap-1.5">
                    <Badge tone="emerald" className="mono">+{pr.diff_summary.added}</Badge>
                    <Badge tone="amber" className="mono">~{pr.diff_summary.modified}</Badge>
                    <Badge tone="rose" className="mono">-{pr.diff_summary.removed}</Badge>
                  </div>
                )}
              </dl>
            </Panel>
          </aside>
        </div>
      )}

      <ConfirmDialog
        open={confirmMergeOpen}
        title="Merge & Publish Immutable Release?"
        message={`Merge "${pr.title}" (${pr.id}) and atomically publish Release rev #${pr.live_revision + 1} to velda-sync?`}
        confirmLabel="Merge & Publish"
        variant="primary"
        busy={actionBusy}
        onCancel={() => setConfirmMergeOpen(false)}
        onConfirm={() => void handleMerge()}
      />
    </div>
  );
}
