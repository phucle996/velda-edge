import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import {
  GitPullRequest,
  GitCommitHorizontal,
  Check,
  X,
  GitMerge,
  Eye,
  RefreshCw,
  Plus,
  FileDiff,
  FileCode2,
} from 'lucide-react';
import { apiRequest, formatRelativeTime, shortHash } from '../../api/client';
import type { ChangeCommit, ChangeRequest, DiffSummary, ListResponse } from '../../api/types';
import { useAuth } from '../auth/AuthContext';
import { JsonEditor } from '../../components/JsonEditor';
import {
  Badge,
  Button,
  EmptyState,
  Field,
  Input,
  Modal,
  PageHeader,
  Panel,
  Select,
  TabBar,
  Table,
  Textarea,
} from '../../components/ui';

type MainTab = 'prs' | 'commits';
type InspectTab = 'diff' | 'payload';

export function ChangesPage() {
  const { can } = useAuth();
  const [tab, setTab] = useState<MainTab>('prs');
  const [statusFilter, setStatusFilter] = useState<string>('');
  const [prs, setPRs] = useState<ChangeRequest[]>([]);
  const [commits, setCommits] = useState<ChangeCommit[]>([]);
  const [diff, setDiff] = useState<DiffSummary | null>(null);
  const [diffSummary, setDiffSummary] = useState('');
  const [diffError, setDiffError] = useState<string | null>(null);

  const [createOpen, setCreateOpen] = useState(false);
  const [title, setTitle] = useState('');
  const [description, setDescription] = useState('');
  const [selectedCommitIds, setSelectedCommitIds] = useState<string[]>([]);

  const [commitOpen, setCommitOpen] = useState(false);
  const [commitMsg, setCommitMsg] = useState('');
  const [commitMode, setCommitMode] = useState<'merge' | 'replace'>('merge');
  const [commitPayload, setCommitPayload] = useState(
    JSON.stringify({ listeners: [], upstreams: [], routes: [], plugins: [] }, null, 2)
  );

  const [inspectPR, setInspectPR] = useState<ChangeRequest | null>(null);
  const [inspectTab, setInspectTab] = useState<InspectTab>('diff');

  const load = async () => {
    try {
      const q = statusFilter ? `?status=${encodeURIComponent(statusFilter)}` : '';
      const [prRes, cmtRes] = await Promise.all([
        apiRequest<ListResponse<ChangeRequest>>(`/api/v1/changes/prs${q}`),
        apiRequest<ListResponse<ChangeCommit>>('/api/v1/changes/commits'),
      ]);
      setPRs(prRes.items ?? []);
      setCommits(cmtRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load change requests');
    }

    try {
      const dRes = await apiRequest<{ diff: DiffSummary; summary: string }>('/api/v1/changes/draft-diff');
      setDiff(dRes.diff);
      setDiffSummary(dRes.summary);
      setDiffError(null);
    } catch (err) {
      setDiff(null);
      setDiffError(err instanceof Error ? err.message : 'Draft failed cross-domain validation');
    }
  };

  useEffect(() => {
    void load();
  }, [statusFilter]);

  const createPR = async () => {
    try {
      const isBundle = selectedCommitIds.length > 0;
      await apiRequest('/api/v1/changes/prs', {
        method: 'POST',
        body: {
          title: title.trim(),
          description: description.trim(),
          kind: isBundle ? 'commit_bundle' : 'draft_release',
          commit_ids: isBundle ? selectedCommitIds : [],
        },
      });
      toast.success('Opened Change Request PR');
      setCreateOpen(false);
      setTitle('');
      setDescription('');
      setSelectedCommitIds([]);
      setTab('prs');
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to open PR');
    }
  };

  const createCommit = async () => {
    try {
      const parsed = JSON.parse(commitPayload || '{}');
      await apiRequest('/api/v1/changes/commits', {
        method: 'POST',
        body: { message: commitMsg.trim(), mode: commitMode, payload: parsed },
      });
      toast.success('Saved declarative commit');
      setCommitOpen(false);
      setCommitMsg('');
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to create commit');
    }
  };

  const reviewPR = async (pr: ChangeRequest, approve: boolean) => {
    const comment = prompt(approve ? 'Approval note (optional):' : 'Rejection reason:') ?? '';
    try {
      await apiRequest(`/api/v1/changes/prs/${encodeURIComponent(pr.id)}/${approve ? 'approve' : 'reject'}`, {
        method: 'POST',
        body: { comment },
      });
      toast.success(approve ? `Approved PR ${pr.id}` : `Rejected PR ${pr.id}`);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Review action failed');
    }
  };

  const mergePR = async (pr: ChangeRequest) => {
    if (!confirm(`Merge PR "${pr.title}" and publish a new snapshot to velda-sync?`)) return;
    try {
      const res = await apiRequest<{ release: { revision: number } }>(
        `/api/v1/changes/prs/${encodeURIComponent(pr.id)}/merge`,
        { method: 'POST' }
      );
      toast.success(`Merged & published Release rev #${res.release.revision}`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Merge failed');
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader
        title="Change Requests (PR Gate)"
        subtitle="Mandatory review gate: CRUD edits stay in Working Draft until a PR is approved and merged into a live Release"
        actions={
          <>
            <Button onClick={() => void load()}>
              <RefreshCw className="w-3.5 h-3.5" /> Refresh
            </Button>
            {tab === 'commits' && can('change:create') && (
              <Button variant="primary" onClick={() => setCommitOpen(true)}>
                <Plus className="w-3.5 h-3.5" /> New Commit
              </Button>
            )}
            {can('change:create') && (
              <Button
                variant="amber"
                onClick={() => {
                  setSelectedCommitIds([]);
                  setCreateOpen(true);
                }}
                disabled={Boolean(diffError)}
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
          { key: 'commits', label: 'Commits', icon: GitCommitHorizontal, count: commits.length },
        ]}
      />

      {tab === 'prs' ? (
        <>
          <Panel
            title="Working Draft vs Active Release Diff"
            subtitle={diffSummary || (diff ? `Comparing Working Draft against rev #${diff.base_revision}` : '')}
          >
            {diffError ? (
              <div className="rounded border border-rose-500/30 bg-rose-500/10 p-3 text-[12.5px] text-rose-700 dark:text-[#ff7383]">
                Working Draft validation error (fix before opening PR): {diffError}
              </div>
            ) : !diff?.has_changes ? (
              <div className="text-[12.5px] text-slate-500 dark:text-[#8e95a5]">
                Working Draft matches Active Release (rev #{diff?.base_revision ?? 0}). No pending changes.
              </div>
            ) : (
              <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-3">
                {Object.entries(diff.domains).map(([domain, d]) => {
                  const total = d.added.length + d.modified.length + d.removed.length;
                  return (
                    <div
                      key={domain}
                      className="rounded border border-slate-200 dark:border-gf-border p-3 bg-slate-50 dark:bg-[#111217]"
                    >
                      <div className="flex items-center justify-between mb-2">
                        <span className="font-semibold uppercase text-[11px] tracking-wider">{domain}</span>
                        <Badge tone={total > 0 ? 'amber' : 'neutral'}>{total} changes</Badge>
                      </div>
                      <div className="space-y-1 text-[12px] mono">
                        {d.added.map((id) => (
                          <div key={`+${id}`} className="text-emerald-600 dark:text-[#73bf69]">
                            + {id}
                          </div>
                        ))}
                        {d.modified.map((id) => (
                          <div key={`~${id}`} className="text-amber-600 dark:text-ember-400">
                            ~ {id}
                          </div>
                        ))}
                        {d.removed.map((id) => (
                          <div key={`-${id}`} className="text-rose-600 dark:text-[#ff7383]">
                            - {id}
                          </div>
                        ))}
                        {total === 0 && <div className="text-slate-400">unchanged</div>}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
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
              <EmptyState title="No change requests found" description="Open a Release PR from the current Working Draft." />
            ) : (
              <Table headers={['PR', 'Kind', 'Status', 'Author / Reviewer', 'Release', 'Created', 'Actions']}>
                {prs.map((pr) => (
                  <tr key={pr.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                    <td className="py-2.5 px-3">
                      <div className="font-medium text-slate-900 dark:text-[#f0f2f5]">{pr.title}</div>
                      <div className="text-[11px] text-slate-500 dark:text-[#8e95a5] mono">
                        {pr.id} · {shortHash(pr.payload_hash, 10)} · {pr.summary}
                      </div>
                    </td>
                    <td className="py-2.5 px-3">
                      <Badge tone="neutral">{pr.kind}</Badge>
                    </td>
                    <td className="py-2.5 px-3">
                      <Badge
                        tone={
                          pr.status === 'merged'
                            ? 'green'
                            : pr.status === 'approved'
                              ? 'blue'
                              : pr.status === 'rejected'
                                ? 'red'
                                : 'amber'
                        }
                      >
                        {pr.status}
                      </Badge>
                    </td>
                    <td className="py-2.5 px-3 mono text-[12px]">
                      <div>by {pr.author_name}</div>
                      {pr.reviewer_name && (
                        <div className="text-[11px] text-slate-500 dark:text-[#8e95a5]">
                          rev: {pr.reviewer_name}
                        </div>
                      )}
                    </td>
                    <td className="py-2.5 px-3 mono">
                      {pr.applied_revision ? <Badge tone="green">rev #{pr.applied_revision}</Badge> : '—'}
                    </td>
                    <td className="py-2.5 px-3 text-slate-500 dark:text-[#8e95a5]">
                      {formatRelativeTime(pr.created_at)}
                    </td>
                    <td className="py-2.5 px-3 flex items-center gap-1.5 flex-wrap">
                      <Button
                        size="sm"
                        onClick={() => {
                          setInspectTab('diff');
                          setInspectPR(pr);
                        }}
                        title="Inspect PR"
                      >
                        <Eye className="w-3 h-3" />
                      </Button>
                      {pr.status === 'open' && can('change:review') && (
                        <>
                          <Button size="sm" variant="primary" onClick={() => void reviewPR(pr, true)}>
                            <Check className="w-3 h-3" /> Approve
                          </Button>
                          <Button size="sm" variant="danger" onClick={() => void reviewPR(pr, false)}>
                            <X className="w-3 h-3" /> Reject
                          </Button>
                        </>
                      )}
                      {pr.status === 'approved' && can('change:merge') && (
                        <Button size="sm" variant="amber" onClick={() => void mergePR(pr)}>
                          <GitMerge className="w-3 h-3" /> Merge &amp; Publish
                        </Button>
                      )}
                    </td>
                  </tr>
                ))}
              </Table>
            )}
          </Panel>
        </>
      ) : (
        <Panel
          title="Declarative Commits"
          subtitle="Git-style declarative bundles you can group into a commit_bundle Pull Request"
        >
          {commits.length === 0 ? (
            <EmptyState title="No commits yet" description="Create a declarative JSON commit to stage changes." />
          ) : (
            <Table headers={['Commit', 'Mode', 'Summary', 'Author', 'Created', 'Actions']}>
              {commits.map((c) => (
                <tr key={c.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                  <td className="py-2.5 px-3">
                    <div className="font-medium text-slate-900 dark:text-[#f0f2f5]">{c.message}</div>
                    <div className="text-[11px] mono text-slate-500 dark:text-[#8e95a5]">
                      {c.id} · {shortHash(c.payload_hash, 10)} · base rev #{c.base_revision}
                    </div>
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone="blue">{c.mode}</Badge>
                  </td>
                  <td className="py-2.5 px-3 mono text-[12px]">{c.summary}</td>
                  <td className="py-2.5 px-3 mono text-[12px]">{c.author_name}</td>
                  <td className="py-2.5 px-3 text-slate-500 dark:text-[#8e95a5]">
                    {formatRelativeTime(c.created_at)}
                  </td>
                  <td className="py-2.5 px-3">
                    {can('change:create') && (
                      <Button
                        size="sm"
                        variant="amber"
                        onClick={() => {
                          setSelectedCommitIds([c.id]);
                          setTitle(c.message);
                          setCreateOpen(true);
                        }}
                      >
                        <GitPullRequest className="w-3 h-3" /> Open PR
                      </Button>
                    )}
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Panel>
      )}

      <Modal
        open={createOpen}
        title={selectedCommitIds.length > 0 ? 'Open Commit Bundle PR' : 'Open Release Change Request (PR)'}
        onClose={() => setCreateOpen(false)}
      >
        <div className="space-y-3.5">
          <Field label="Title">
            <Input
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              placeholder="Enable rate-limit on /v1/ API routes"
            />
          </Field>
          <Field label="Description">
            <Textarea
              rows={3}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              placeholder="Explain what changed and rollback impact…"
            />
          </Field>
          <div className="flex justify-end gap-2 pt-2">
            <Button onClick={() => setCreateOpen(false)}>Cancel</Button>
            <Button variant="amber" onClick={() => void createPR()}>
              Open PR
            </Button>
          </div>
        </div>
      </Modal>

      <Modal open={commitOpen} title="New Declarative Commit" onClose={() => setCommitOpen(false)} width="max-w-3xl">
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <div className="sm:col-span-2">
              <Field label="Commit Message">
                <Input
                  value={commitMsg}
                  onChange={(e) => setCommitMsg(e.target.value)}
                  placeholder="Add staging upstream endpoints"
                />
              </Field>
            </div>
            <Field label="Apply Mode">
              <Select value={commitMode} onChange={(e) => setCommitMode(e.target.value as 'merge' | 'replace')}>
                <option value="merge">merge</option>
                <option value="replace">replace</option>
              </Select>
            </Field>
          </div>
          <JsonEditor label="Declarative Payload (JSON)" value={commitPayload} onChange={setCommitPayload} rows={12} />
          <div className="flex justify-end gap-2 pt-2">
            <Button onClick={() => setCommitOpen(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void createCommit()}>
              Save Commit
            </Button>
          </div>
        </div>
      </Modal>

      <Modal
        open={Boolean(inspectPR)}
        title={inspectPR ? `PR ${inspectPR.id}: ${inspectPR.title}` : ''}
        subtitle={inspectPR?.description}
        onClose={() => setInspectPR(null)}
        width="max-w-4xl"
      >
        {inspectPR && (
          <div className="space-y-3">
            <TabBar<InspectTab>
              active={inspectTab}
              onChange={setInspectTab}
              tabs={[
                { key: 'diff', label: 'Diff', icon: FileDiff },
                { key: 'payload', label: 'Payload JSON', icon: FileCode2 },
              ]}
            />
            {inspectPR.review_comment && (
              <div className="rounded border border-slate-200 dark:border-gf-border p-2.5 text-[12px]">
                <span className="font-semibold">Review comment:</span> {inspectPR.review_comment}
              </div>
            )}
            <pre className="rounded border border-slate-200 dark:border-gf-border bg-slate-50 dark:bg-[#0d0e12] p-3 text-[11.5px] mono overflow-x-auto max-h-[56vh]">
              {JSON.stringify(inspectTab === 'diff' ? inspectPR.diff ?? {} : inspectPR.payload ?? {}, null, 2)}
            </pre>
          </div>
        )}
      </Modal>
    </div>
  );
}
