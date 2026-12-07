import { useCallback, useEffect, useMemo, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  ArrowLeft,
  Calendar,
  GitPullRequest,
  MessageSquare,
  RefreshCw,
  RotateCcw,
  Send,
  Tag,
  Users,
  XCircle,
} from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { DiscussionDetail } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { Badge, Button, EmptyState, Panel, Textarea } from '../../components/ui';

function AuthorAvatar({ name, primary = false }: { name: string; primary?: boolean }) {
  const initial = (name.trim()[0] || '?').toUpperCase();
  return (
    <div
      className={
        primary
          ? 'w-8 h-8 rounded-full flex items-center justify-center text-xs font-bold text-white shrink-0'
          : 'w-7 h-7 rounded-full flex items-center justify-center text-[11px] font-semibold bg-slate-200 dark:bg-[#22252B] text-[#24292E] dark:text-[#E6E9F0] ring-1 ring-[#DCE1E7] dark:ring-[#30363D] shrink-0'
      }
      style={
        primary
          ? { backgroundImage: 'linear-gradient(135deg, var(--velda-rail-from), var(--velda-rail-to))' }
          : undefined
      }
    >
      {initial}
    </div>
  );
}

export function DiscussionDetailPage() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const { can } = useAuth();
  const { t } = useTranslation();
  const canComment = can('changes:pr:comment');

  const [discussion, setDiscussion] = useState<DiscussionDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [notFound, setNotFound] = useState(false);
  const [reply, setReply] = useState('');
  const [replyBusy, setReplyBusy] = useState(false);
  const [statusBusy, setStatusBusy] = useState(false);

  const load = useCallback(async () => {
    if (!id) return;
    setLoading(true);
    setNotFound(false);
    try {
      const detail = await apiRequest<DiscussionDetail>(
        `/api/v1/changes/discussions/${encodeURIComponent(id)}`,
      );
      setDiscussion(detail);
    } catch (err) {
      setNotFound(true);
      toast.error(err instanceof Error ? err.message : 'Failed to load discussion');
    } finally {
      setLoading(false);
    }
  }, [id]);

  useEffect(() => {
    void load();
  }, [load]);

  const handlePostReply = async () => {
    if (!discussion || !reply.trim()) return;
    setReplyBusy(true);
    try {
      await apiRequest(
        `/api/v1/changes/discussions/${encodeURIComponent(discussion.id)}/comments`,
        {
          method: 'POST',
          body: { body: reply.trim() },
        },
      );
      setReply('');
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to post reply');
    } finally {
      setReplyBusy(false);
    }
  };

  const handleToggleStatus = async () => {
    if (!discussion) return;
    const nextStatus = discussion.status === 'open' ? 'closed' : 'open';
    setStatusBusy(true);
    try {
      await apiRequest(
        `/api/v1/changes/discussions/${encodeURIComponent(discussion.id)}/status`,
        {
          method: 'POST',
          body: { status: nextStatus },
        },
      );
      toast.success(nextStatus === 'closed' ? 'Discussion closed' : 'Discussion reopened');
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update status');
    } finally {
      setStatusBusy(false);
    }
  };

  const participants = useMemo(() => {
    if (!discussion) return [];
    const seen = new Set<string>();
    const list: string[] = [];
    const push = (name?: string) => {
      if (!name || seen.has(name)) return;
      seen.add(name);
      list.push(name);
    };
    push(discussion.author_name);
    for (const cm of discussion.comments ?? []) push(cm.author_name);
    return list;
  }, [discussion]);

  if (loading && !discussion) {
    return (
      <div className="space-y-4">
        <Button size="sm" variant="ghost" onClick={() => navigate('/changes?tab=discussions')}>
          <ArrowLeft className="w-3.5 h-3.5" /> Back to Discussions
        </Button>
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-12 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
          Loading discussion…
        </div>
      </div>
    );
  }

  if (notFound || !discussion) {
    return (
      <div className="space-y-4">
        <Button size="sm" variant="ghost" onClick={() => navigate('/changes?tab=discussions')}>
          <ArrowLeft className="w-3.5 h-3.5" /> Back to Discussions
        </Button>
        <Panel>
          <EmptyState
            icon={<MessageSquare className="w-5 h-5" />}
            title="Discussion not found"
            description="This discussion thread may have been removed or its ID is invalid."
            action={
              <Button variant="primary" size="sm" onClick={() => navigate('/changes?tab=discussions')}>
                Return to Discussions
              </Button>
            }
          />
        </Panel>
      </div>
    );
  }

  const replies = discussion.comments ?? [];

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2 min-w-0">
          <Button size="sm" variant="secondary" onClick={() => navigate('/changes?tab=discussions')}>
            <ArrowLeft className="w-3.5 h-3.5" /> Discussions
          </Button>
          <span className="mono text-xs text-slate-500 dark:text-[#8E95A5] truncate">
            {discussion.id}
          </span>
        </div>

        <div className="flex items-center gap-2">
          <Button size="sm" onClick={() => void load()} disabled={loading}>
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />{' '}
            {t('common.refresh')}
          </Button>
          {canComment && (
            <Button
              size="sm"
              variant={discussion.status === 'open' ? 'secondary' : 'primary'}
              onClick={() => void handleToggleStatus()}
              disabled={statusBusy}
            >
              {discussion.status === 'open' ? (
                <>
                  <XCircle className="w-3.5 h-3.5" /> Close Discussion
                </>
              ) : (
                <>
                  <RotateCcw className="w-3.5 h-3.5" /> Reopen Discussion
                </>
              )}
            </Button>
          )}
        </div>
      </div>

      <div className="pb-4 border-b border-[#DCE1E7] dark:border-[#2C3235] space-y-2.5">
        <div className="flex flex-wrap items-center gap-2.5">
          <Badge tone={discussion.status === 'open' ? 'emerald' : 'neutral'}>
            {discussion.status}
          </Badge>
          <h1 className="text-[20px] font-semibold text-[#24292E] dark:text-[#F0F2F5] leading-snug">
            {discussion.title}
          </h1>
        </div>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-slate-500 dark:text-[#8E95A5]">
          <span>
            Started by{' '}
            <strong className="mono text-[#24292E] dark:text-[#F0F2F5]">
              {discussion.author_name}
            </strong>
          </span>
          <span>·</span>
          <span>created {formatRelativeTime(discussion.created_at)}</span>
          <span>·</span>
          <span>updated {formatRelativeTime(discussion.updated_at)}</span>
          <span>·</span>
          <span className="inline-flex items-center gap-1">
            <MessageSquare className="w-3.5 h-3.5" /> {replies.length}{' '}
            {replies.length === 1 ? 'reply' : 'replies'}
          </span>
        </div>
      </div>

      <div className="grid grid-cols-1 lg:grid-cols-[minmax(0,1fr)_280px] gap-5 items-start">
        <div className="space-y-4 min-w-0">
          <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] overflow-hidden">
            <div className="flex items-center justify-between gap-3 px-4 py-2.5 border-b border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#141619]">
              <div className="flex items-center gap-2.5 min-w-0">
                <AuthorAvatar name={discussion.author_name} primary />
                <div className="flex flex-wrap items-center gap-2 min-w-0">
                  <span className="mono text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                    {discussion.author_name}
                  </span>
                  <Badge tone="neutral">Author</Badge>
                </div>
              </div>
              <span className="text-[11px] text-slate-500 dark:text-[#8E95A5] shrink-0">
                {formatRelativeTime(discussion.created_at)}
              </span>
            </div>
            <div className="px-4 py-4 text-[13px] leading-relaxed whitespace-pre-wrap text-[#24292E] dark:text-[#D8DEE9]">
              {discussion.body?.trim() ? (
                discussion.body
              ) : (
                <span className="italic text-slate-400 dark:text-[#6E7687]">
                  No description provided.
                </span>
              )}
            </div>
          </div>

          <div className="space-y-3">
            <div className="flex items-center justify-between">
              <h2 className="text-xs font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                Conversation ({replies.length})
              </h2>
            </div>

            {replies.length === 0 ? (
              <div className="rounded-md border border-dashed border-[#DCE1E7] dark:border-[#2C3235] bg-white/50 dark:bg-[#181B1F]/50">
                <EmptyState
                  icon={<MessageSquare className="w-4 h-4" />}
                  title="No replies yet"
                  description="Add the first reply below to continue this discussion."
                />
              </div>
            ) : (
              <div className="relative pl-5 space-y-3 before:content-[''] before:absolute before:left-2 before:top-2 before:bottom-2 before:w-px before:bg-[#DCE1E7] dark:before:bg-[#2C3235]">
                {replies.map((cm) => (
                  <div
                    key={cm.id}
                    className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] overflow-hidden"
                  >
                    <div className="flex items-center justify-between gap-2 px-4 py-2 border-b border-slate-100 dark:border-[#23272E] bg-slate-50/50 dark:bg-[#141619]/70">
                      <div className="flex items-center gap-2 min-w-0">
                        <AuthorAvatar
                          name={cm.author_name}
                          primary={cm.author_name === discussion.author_name}
                        />
                        <span className="mono text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate">
                          {cm.author_name}
                        </span>
                        {cm.author_name === discussion.author_name && (
                          <Badge tone="neutral">Author</Badge>
                        )}
                      </div>
                      <span className="text-[11px] text-slate-500 dark:text-[#8E95A5] shrink-0">
                        {formatRelativeTime(cm.created_at)}
                      </span>
                    </div>
                    <div className="px-4 py-3 text-[13px] leading-relaxed whitespace-pre-wrap text-[#24292E] dark:text-[#D8DEE9]">
                      {cm.body}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>

          {canComment && (
            <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-4 space-y-3">
              <div className="flex items-center justify-between">
                <span className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                  Add a reply
                </span>
                <span className="text-[11px] text-slate-400 dark:text-[#6E7687] mono">
                  Ctrl+Enter to send
                </span>
              </div>
              <Textarea
                rows={4}
                value={reply}
                onChange={(e) => setReply(e.target.value)}
                onKeyDown={(e) => {
                  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && reply.trim() && !replyBusy) {
                    e.preventDefault();
                    void handlePostReply();
                  }
                }}
                placeholder="Write a reply…"
              />
              <div className="flex items-center justify-end gap-2">
                {discussion.status === 'open' && (
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => void handleToggleStatus()}
                    disabled={statusBusy}
                  >
                    <XCircle className="w-3.5 h-3.5" /> Close Discussion
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="primary"
                  onClick={() => void handlePostReply()}
                  disabled={replyBusy || !reply.trim()}
                >
                  <Send className="w-3.5 h-3.5" /> {replyBusy ? 'Posting…' : 'Post Reply'}
                </Button>
              </div>
            </div>
          )}
        </div>

        <aside className="space-y-3">
          <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
            <div className="p-3.5 space-y-2">
              <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                <Tag className="w-3.5 h-3.5" /> Labels
              </div>
              {(discussion.labels ?? []).length > 0 ? (
                <div className="flex flex-wrap gap-1.5">
                  {discussion.labels.map((lbl) => (
                    <Badge key={lbl} tone="blue">
                      {lbl}
                    </Badge>
                  ))}
                </div>
              ) : (
                <div className="text-xs text-slate-400 dark:text-[#6E7687]">No labels</div>
              )}
            </div>

            <div className="p-3.5 space-y-2">
              <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                <GitPullRequest className="w-3.5 h-3.5" /> Linked Pull Request
              </div>
              {discussion.linked_pr_id ? (
                <button
                  type="button"
                  onClick={() =>
                    navigate(`/changes?tab=prs&pr=${encodeURIComponent(discussion.linked_pr_id!)}`)
                  }
                  className="w-full flex items-center justify-between gap-2 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] hover:border-[var(--velda-accent)] dark:hover:border-[var(--velda-accent-dark)] px-2.5 py-2 text-xs font-medium text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] transition-colors cursor-pointer"
                >
                  <span className="inline-flex items-center gap-1.5 mono truncate">
                    <GitPullRequest className="w-3.5 h-3.5 shrink-0" />
                    {discussion.linked_pr_id}
                  </span>
                  <span className="text-[11px] shrink-0">Open →</span>
                </button>
              ) : (
                <div className="text-xs text-slate-400 dark:text-[#6E7687]">None linked</div>
              )}
            </div>

            <div className="p-3.5 space-y-2">
              <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                <Users className="w-3.5 h-3.5" /> Participants ({participants.length})
              </div>
              <div className="flex flex-wrap gap-1.5">
                {participants.map((name) => (
                  <span
                    key={name}
                    className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-2 py-1 text-[11.5px] mono text-[#24292E] dark:text-[#CCCCDC]"
                  >
                    <span className="w-4 h-4 rounded-full bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] flex items-center justify-center text-[10px] font-bold">
                      {name[0]?.toUpperCase() || '?'}
                    </span>
                    {name}
                  </span>
                ))}
              </div>
            </div>

            <div className="p-3.5 space-y-1.5 text-xs text-slate-500 dark:text-[#8E95A5]">
              <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider">
                <Calendar className="w-3.5 h-3.5" /> Timeline
              </div>
              <div className="flex justify-between gap-2">
                <span>Created</span>
                <span className="mono text-[#24292E] dark:text-[#CCCCDC]">
                  {formatRelativeTime(discussion.created_at)}
                </span>
              </div>
              <div className="flex justify-between gap-2">
                <span>Updated</span>
                <span className="mono text-[#24292E] dark:text-[#CCCCDC]">
                  {formatRelativeTime(discussion.updated_at)}
                </span>
              </div>
            </div>
          </div>
        </aside>
      </div>
    </div>
  );
}
