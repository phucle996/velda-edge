import { useCallback, useEffect, useState } from 'react';
import { toast } from 'sonner';
import {
  AlertTriangle,
  Bell,
  BellOff,
  Check,
  CheckCircle2,
  Clock,
  History,
  Lock,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  Save,
  Send,
  ShieldAlert,
  Trash2,
  Webhook,
  X,
  XCircle,
} from 'lucide-react';
import { apiRequest } from '../../../api/client';
import type { ObsConnection } from '../../../api/types';
import { useAuth } from '../../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  Field,
  Input,
  Panel,
  Select,
  Switch,
} from '../../../components/ui';
import {
  CHANNEL_KIND_META,
  OPERATOR_LABELS,
  type AlertChannelKind,
  type AlertChannelView,
  type AlertEvent,
  type AlertOperator,
  type AlertRule,
  type AlertSeverity,
  type AlertSource,
  type AlertSummary,
  type DeliveryResult,
} from './types';

type ActiveTab = 'rules' | 'channels' | 'history';

function severityTone(sev: AlertSeverity): 'rose' | 'amber' | 'blue' {
  if (sev === 'critical') return 'rose';
  if (sev === 'warning') return 'amber';
  return 'blue';
}

function stateBadge(rule: AlertRule) {
  const silenced = Boolean(rule.silenced_until && Date.parse(rule.silenced_until) > Date.now());
  if (!rule.enabled) {
    return <Badge tone="neutral">disabled</Badge>;
  }
  if (silenced) {
    return (
      <Badge tone="purple" className="inline-flex items-center gap-1">
        <BellOff className="w-2.5 h-2.5" /> silenced
      </Badge>
    );
  }
  if (rule.state === 'firing') {
    return (
      <Badge tone="rose" className="inline-flex items-center gap-1">
        <ShieldAlert className="w-2.5 h-2.5" /> FIRING
      </Badge>
    );
  }
  if (rule.state === 'pending') {
    return (
      <Badge tone="amber" className="inline-flex items-center gap-1">
        <Clock className="w-2.5 h-2.5" /> PENDING
      </Badge>
    );
  }
  return (
    <Badge tone="emerald" className="inline-flex items-center gap-1">
      <CheckCircle2 className="w-2.5 h-2.5" /> OK
    </Badge>
  );
}

function formatTimeShort(ts?: string) {
  if (!ts) return '—';
  const d = new Date(ts);
  return Number.isNaN(d.getTime()) ? '—' : d.toLocaleString();
}

export function AlertsPage() {
  const { can } = useAuth();
  const canWrite = can('observability:alerts:write');

  const [tab, setTab] = useState<ActiveTab>('rules');
  const [loading, setLoading] = useState(true);
  const [summary, setSummary] = useState<AlertSummary>({
    total_rules: 0,
    enabled_rules: 0,
    firing_rules: 0,
    pending_rules: 0,
    silenced_rules: 0,
    channel_count: 0,
  });
  const [rules, setRules] = useState<AlertRule[]>([]);
  const [channels, setChannels] = useState<AlertChannelView[]>([]);
  const [events, setEvents] = useState<AlertEvent[]>([]);
  const [connections, setConnections] = useState<ObsConnection[]>([]);

  // Rule editor state
  const [ruleFormOpen, setRuleFormOpen] = useState(false);
  const [editingRuleId, setEditingRuleId] = useState<string | null>(null);
  const [editingRuleBuiltin, setEditingRuleBuiltin] = useState(false);
  const [rId, setRId] = useState('');
  const [rName, setRName] = useState('');
  const [rDesc, setRDesc] = useState('');
  const [rSource, setRSource] = useState<AlertSource>('metrics');
  const [rConnId, setRConnId] = useState('');
  const [rQuery, setRQuery] = useState('');
  const [rOp, setROp] = useState<AlertOperator>('gt');
  const [rThreshold, setRThreshold] = useState('0');
  const [rEvalSec, setREvalSec] = useState('60');
  const [rForSec, setRForSec] = useState('60');
  const [rCooldownSec, setRCooldownSec] = useState('300');
  const [rSeverity, setRSeverity] = useState<AlertSeverity>('warning');
  const [rChannels, setRChannels] = useState<string[]>([]);
  const [rEnabled, setREnabled] = useState(true);
  const [savingRule, setSavingRule] = useState(false);
  const [evaluatingId, setEvaluatingId] = useState<string | null>(null);
  const [deleteRuleTarget, setDeleteRuleTarget] = useState<AlertRule | null>(null);

  // Channel editor state (write-only secrets — never returned from API)
  const [chFormOpen, setChFormOpen] = useState(false);
  const [editingCh, setEditingCh] = useState<AlertChannelView | null>(null);
  const [cId, setCId] = useState('');
  const [cName, setCName] = useState('');
  const [cKind, setCKind] = useState<AlertChannelKind>('slack');
  const [cEnabled, setCEnabled] = useState(true);
  const [cChatId, setCChatId] = useState('');
  const [cTimeoutSec, setCTimeoutSec] = useState('10');
  const [cWebhookUrl, setCWebhookUrl] = useState('');
  const [cBotToken, setCBotToken] = useState('');
  const [cSigningSecret, setCSigningSecret] = useState('');
  const [cAuthHeader, setCAuthHeader] = useState('');
  const [savingCh, setSavingCh] = useState(false);
  const [testingChId, setTestingChId] = useState<string | null>(null);
  const [deleteChTarget, setDeleteChTarget] = useState<AlertChannelView | null>(null);

  const fetchAll = useCallback(async () => {
    setLoading(true);
    try {
      const [sumRes, ruleRes, chRes, evRes, connRes] = await Promise.all([
        apiRequest<AlertSummary>('/api/v1/obs/alerts/summary'),
        apiRequest<{ items: AlertRule[] }>('/api/v1/obs/alerts/rules'),
        apiRequest<{ items: AlertChannelView[] }>('/api/v1/obs/alerts/channels'),
        apiRequest<{ items: AlertEvent[] }>('/api/v1/obs/alerts/events?limit=100'),
        apiRequest<{ items: ObsConnection[] }>('/api/v1/obs/connections').catch(() => ({
          items: [] as ObsConnection[],
        })),
      ]);
      setSummary(sumRes);
      setRules(ruleRes.items ?? []);
      setChannels(chRes.items ?? []);
      setEvents(evRes.items ?? []);
      setConnections(connRes.items ?? []);
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Failed to load observability alerts');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void fetchAll();
  }, [fetchAll]);

  const openNewRule = () => {
    setEditingRuleId(null);
    setEditingRuleBuiltin(false);
    setRId('');
    setRName('');
    setRDesc('');
    setRSource('metrics');
    setRConnId('');
    setRQuery('');
    setROp('gt');
    setRThreshold('0');
    setREvalSec('60');
    setRForSec('60');
    setRCooldownSec('300');
    setRSeverity('warning');
    setRChannels(channels.filter((c) => c.enabled).map((c) => c.id));
    setREnabled(true);
    setRuleFormOpen(true);
    setTab('rules');
  };

  const openEditRule = (rule: AlertRule) => {
    setEditingRuleId(rule.id);
    setEditingRuleBuiltin(rule.builtin);
    setRId(rule.id);
    setRName(rule.name);
    setRDesc(rule.description);
    setRSource(rule.source);
    setRConnId(rule.connection_id);
    setRQuery(rule.query);
    setROp(rule.operator);
    setRThreshold(String(rule.threshold));
    setREvalSec(String(rule.eval_interval_sec));
    setRForSec(String(rule.for_duration_sec));
    setRCooldownSec(String(rule.cooldown_sec));
    setRSeverity(rule.severity);
    setRChannels(rule.channel_ids ?? []);
    setREnabled(rule.enabled);
    setRuleFormOpen(true);
  };

  const handleSaveRule = async () => {
    const cleanId = rId.trim().toLowerCase();
    if (!cleanId || !rName.trim()) {
      toast.error('Rule ID and name are required');
      return;
    }
    setSavingRule(true);
    try {
      const url = editingRuleId
        ? `/api/v1/obs/alerts/rules/${encodeURIComponent(editingRuleId)}`
        : '/api/v1/obs/alerts/rules';
      await apiRequest(url, {
        method: editingRuleId ? 'PUT' : 'POST',
        body: {
          id: cleanId,
          name: rName.trim(),
          description: rDesc.trim(),
          source: rSource,
          connection_id: rSource === 'tls_cert' ? '' : rConnId,
          query: rSource === 'tls_cert' ? '' : rQuery.trim(),
          operator: rOp,
          threshold: Number(rThreshold) || 0,
          eval_interval_sec: Number(rEvalSec) || 60,
          for_duration_sec: Math.max(0, Number(rForSec) || 0),
          cooldown_sec: Math.max(0, Number(rCooldownSec) || 0),
          severity: rSeverity,
          channel_ids: rChannels,
          enabled: rEnabled,
        },
      });
      toast.success(editingRuleId ? `Updated alert rule "${cleanId}"` : `Created alert rule "${cleanId}"`);
      setRuleFormOpen(false);
      await fetchAll();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Failed to save alert rule');
    } finally {
      setSavingRule(false);
    }
  };

  const handleDeleteRule = async () => {
    if (!deleteRuleTarget) return;
    try {
      await apiRequest(`/api/v1/obs/alerts/rules/${encodeURIComponent(deleteRuleTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted rule "${deleteRuleTarget.id}"`);
      setDeleteRuleTarget(null);
      await fetchAll();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Failed to delete rule');
    }
  };

  const handleEvaluateNow = async (rule: AlertRule) => {
    setEvaluatingId(rule.id);
    try {
      const updated = await apiRequest<AlertRule>(
        `/api/v1/obs/alerts/rules/${encodeURIComponent(rule.id)}/evaluate`,
        { method: 'POST' },
      );
      toast.success(`Evaluated "${rule.name}": ${updated.state.toUpperCase()}`);
      await fetchAll();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Evaluation failed');
    } finally {
      setEvaluatingId(null);
    }
  };

  const handleSilence = async (rule: AlertRule, minutes: number) => {
    try {
      await apiRequest(`/api/v1/obs/alerts/rules/${encodeURIComponent(rule.id)}/silence`, {
        method: 'POST',
        body: { duration_minutes: minutes },
      });
      toast.success(
        minutes > 0 ? `Silenced "${rule.name}" for ${minutes >= 60 ? `${minutes / 60}h` : `${minutes}m`}` : `Unsilenced "${rule.name}"`,
      );
      await fetchAll();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Failed to update silence');
    }
  };

  const openNewChannel = () => {
    setEditingCh(null);
    setCId('');
    setCName('');
    setCKind('slack');
    setCEnabled(true);
    setCChatId('');
    setCTimeoutSec('10');
    setCWebhookUrl('');
    setCBotToken('');
    setCSigningSecret('');
    setCAuthHeader('');
    setChFormOpen(true);
    setTab('channels');
  };

  const openEditChannel = (ch: AlertChannelView) => {
    setEditingCh(ch);
    setCId(ch.id);
    setCName(ch.name);
    setCKind(ch.kind);
    setCEnabled(ch.enabled);
    setCChatId(typeof ch.config?.chat_id === 'string' ? ch.config.chat_id : '');
    setCTimeoutSec(typeof ch.config?.timeout_sec === 'number' ? String(ch.config.timeout_sec) : '10');
    // Write-only secret inputs always start empty; leaving them blank preserves stored encrypted secrets.
    setCWebhookUrl('');
    setCBotToken('');
    setCSigningSecret('');
    setCAuthHeader('');
    setChFormOpen(true);
  };

  const handleSaveChannel = async () => {
    const cleanId = cId.trim().toLowerCase();
    if (!cleanId || !cName.trim()) {
      toast.error('Channel ID and name are required');
      return;
    }
    const secrets: Record<string, string> = {};
    if (cKind === 'telegram') {
      if (cBotToken.trim()) secrets.bot_token = cBotToken.trim();
    } else {
      if (cWebhookUrl.trim()) secrets.webhook_url = cWebhookUrl.trim();
      if (cKind === 'webhook') {
        if (cSigningSecret.trim()) secrets.signing_secret = cSigningSecret.trim();
        if (cAuthHeader.trim()) secrets.auth_header = cAuthHeader.trim();
      }
    }
    const config: Record<string, unknown> = {
      timeout_sec: Math.min(30, Math.max(2, Number(cTimeoutSec) || 10)),
    };
    if (cKind === 'telegram') {
      config.chat_id = cChatId.trim();
    }

    setSavingCh(true);
    try {
      const url = editingCh
        ? `/api/v1/obs/alerts/channels/${encodeURIComponent(editingCh.id)}`
        : '/api/v1/obs/alerts/channels';
      await apiRequest(url, {
        method: editingCh ? 'PUT' : 'POST',
        body: {
          id: cleanId,
          name: cName.trim(),
          kind: cKind,
          config,
          secrets,
          enabled: cEnabled,
        },
      });
      toast.success(editingCh ? `Updated channel "${cleanId}"` : `Created channel "${cleanId}"`);
      setChFormOpen(false);
      await fetchAll();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Failed to save channel');
    } finally {
      setSavingCh(false);
    }
  };

  const handleDeleteChannel = async () => {
    if (!deleteChTarget) return;
    try {
      await apiRequest(`/api/v1/obs/alerts/channels/${encodeURIComponent(deleteChTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted channel "${deleteChTarget.id}"`);
      setDeleteChTarget(null);
      await fetchAll();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Failed to delete channel');
    }
  };

  const handleTestChannel = async (ch: AlertChannelView) => {
    setTestingChId(ch.id);
    try {
      const res = await apiRequest<DeliveryResult>(
        `/api/v1/obs/alerts/channels/${encodeURIComponent(ch.id)}/test`,
        { method: 'POST' },
      );
      if (res.ok) {
        toast.success(`Test alert delivered to "${ch.name}" (HTTP ${res.status_code ?? 200})`);
      } else {
        toast.error(`Test alert failed for "${ch.name}": ${res.error || 'unknown error'}`);
      }
      await fetchAll();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : 'Test delivery failed');
    } finally {
      setTestingChId(null);
    }
  };

  const filteredConnections = connections.filter((c) => c.enabled && c.signal === rSource);

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-[#24292E] dark:text-[#F0F2F5] flex items-center gap-2">
            <Bell className="w-5 h-5 text-[var(--velda-accent)]" />
            Alerts & Notifications
          </h1>
          <p className="text-xs text-slate-500 dark:text-[#8E95A5] mt-0.5">
            Evaluate built-in and custom health rules over Observability data sources and TLS certificates, delivering alerts via write-only encrypted channels.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <Button size="sm" variant="ghost" onClick={() => void fetchAll()} disabled={loading}>
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
            Refresh
          </Button>
          {canWrite && tab === 'channels' && (
            <Button size="sm" variant="primary" onClick={openNewChannel}>
              <Plus className="w-3.5 h-3.5" /> New Channel
            </Button>
          )}
          {canWrite && tab !== 'channels' && (
            <Button size="sm" variant="primary" onClick={openNewRule}>
              <Plus className="w-3.5 h-3.5" /> New Rule
            </Button>
          )}
        </div>
      </div>

      {/* KPI Summary Strip */}
      <div className="grid grid-cols-2 md:grid-cols-5 gap-2.5">
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-3.5 py-2.5">
          <div className="text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">Firing</div>
          <div className={`text-lg font-semibold mono mt-0.5 ${summary.firing_rules > 0 ? 'text-rose-500' : 'text-[#24292E] dark:text-[#F0F2F5]'}`}>
            {summary.firing_rules}
          </div>
        </div>
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-3.5 py-2.5">
          <div className="text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">Pending</div>
          <div className={`text-lg font-semibold mono mt-0.5 ${summary.pending_rules > 0 ? 'text-amber-500' : 'text-[#24292E] dark:text-[#F0F2F5]'}`}>
            {summary.pending_rules}
          </div>
        </div>
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-3.5 py-2.5">
          <div className="text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">Enabled Rules</div>
          <div className="text-lg font-semibold mono mt-0.5 text-[#24292E] dark:text-[#F0F2F5]">
            {summary.enabled_rules} / {summary.total_rules}
          </div>
        </div>
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-3.5 py-2.5">
          <div className="text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">Silenced</div>
          <div className="text-lg font-semibold mono mt-0.5 text-[#24292E] dark:text-[#F0F2F5]">
            {summary.silenced_rules}
          </div>
        </div>
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-3.5 py-2.5">
          <div className="text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">Channels</div>
          <div className="text-lg font-semibold mono mt-0.5 text-[#24292E] dark:text-[#F0F2F5]">
            {summary.channel_count}
          </div>
        </div>
      </div>

      {/* Tabs */}
      <div className="flex items-center gap-1 border-b border-[#DCE1E7] dark:border-[#2C3235]">
        <button
          type="button"
          onClick={() => setTab('rules')}
          className={`inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium border-b-2 -mb-px transition-colors cursor-pointer ${
            tab === 'rules'
              ? 'border-[var(--velda-accent)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
          }`}
        >
          <Bell className="w-3.5 h-3.5" />
          Alert Rules
          <Badge tone={summary.firing_rules > 0 ? 'rose' : 'neutral'} className="ml-0.5">
            {rules.length}
          </Badge>
        </button>
        <button
          type="button"
          onClick={() => setTab('channels')}
          className={`inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium border-b-2 -mb-px transition-colors cursor-pointer ${
            tab === 'channels'
              ? 'border-[var(--velda-accent)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
          }`}
        >
          <Webhook className="w-3.5 h-3.5" />
          Notification Channels
          <Badge tone="neutral" className="ml-0.5">
            {channels.length}
          </Badge>
        </button>
        <button
          type="button"
          onClick={() => setTab('history')}
          className={`inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium border-b-2 -mb-px transition-colors cursor-pointer ${
            tab === 'history'
              ? 'border-[var(--velda-accent)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
          }`}
        >
          <History className="w-3.5 h-3.5" />
          Alert History
          <Badge tone="neutral" className="ml-0.5">
            {events.length}
          </Badge>
        </button>
      </div>

      {/* TAB 1: ALERT RULES */}
      {tab === 'rules' && (
        <div className="space-y-4">
          {ruleFormOpen && (
            <Panel
              title={editingRuleId ? `Edit Alert Rule: ${editingRuleId}` : 'New Alert Rule'}
              subtitle="Configure evaluation source, threshold, anti-flap duration, and notification channels."
              actions={
                <div className="flex items-center gap-2">
                  <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer">
                    <Switch checked={rEnabled} onChange={setREnabled} label="Enabled" disabled={!canWrite} />
                    <span>Enabled</span>
                  </label>
                  <Button size="sm" variant="ghost" onClick={() => setRuleFormOpen(false)}>
                    <X className="w-3.5 h-3.5" />
                  </Button>
                </div>
              }
            >
              <div className="space-y-3.5">
                <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                  <Field label="Rule ID" hint="slug" required>
                    <Input
                      value={rId}
                      onChange={(e) => setRId(e.target.value)}
                      disabled={Boolean(editingRuleId)}
                      placeholder="custom-high-latency"
                      className="mono text-xs"
                    />
                  </Field>
                  <Field label="Rule Name" required>
                    <Input
                      value={rName}
                      onChange={(e) => setRName(e.target.value)}
                      placeholder="High API Latency"
                      className="text-xs"
                    />
                  </Field>
                  <Field label="Severity" required>
                    <Select value={rSeverity} onChange={(e) => setRSeverity(e.target.value as AlertSeverity)}>
                      <option value="critical">critical</option>
                      <option value="warning">warning</option>
                      <option value="info">info</option>
                    </Select>
                  </Field>
                </div>

                <Field label="Description">
                  <Input
                    value={rDesc}
                    onChange={(e) => setRDesc(e.target.value)}
                    placeholder="What condition this rule detects and why it matters"
                    className="text-xs"
                  />
                </Field>

                <div className="grid grid-cols-1 md:grid-cols-4 gap-3">
                  <Field label="Signal Source" required>
                    <Select
                      value={rSource}
                      disabled={editingRuleBuiltin}
                      onChange={(e) => setRSource(e.target.value as AlertSource)}
                    >
                      <option value="metrics">Metrics (PromQL)</option>
                      <option value="logs">Logs (LogQL / Match Count)</option>
                      <option value="tls_cert">TLS Certificate Expiry (Days)</option>
                    </Select>
                  </Field>
                  {rSource !== 'tls_cert' && (
                    <Field label="Observability Connection" hint="Blank = default">
                      <Select value={rConnId} onChange={(e) => setRConnId(e.target.value)}>
                        <option value="">Default {rSource} connection</option>
                        {filteredConnections.map((c) => (
                          <option key={c.id} value={c.id}>
                            {c.name} ({c.provider})
                          </option>
                        ))}
                      </Select>
                    </Field>
                  )}
                  <Field label="Condition" required>
                    <Select value={rOp} onChange={(e) => setROp(e.target.value as AlertOperator)}>
                      <option value="gt">&gt; greater than</option>
                      <option value="gte">&gt;= greater or equal</option>
                      <option value="lt">&lt; less than</option>
                      <option value="lte">&lt;= less or equal</option>
                      <option value="eq">== equal to</option>
                    </Select>
                  </Field>
                  <Field label={rSource === 'tls_cert' ? 'Threshold (days)' : 'Threshold'} required>
                    <Input
                      type="number"
                      step="any"
                      value={rThreshold}
                      onChange={(e) => setRThreshold(e.target.value)}
                      className="mono text-xs"
                    />
                  </Field>
                </div>

                {rSource !== 'tls_cert' && (
                  <Field label={rSource === 'metrics' ? 'PromQL Query' : 'Log Query'} required>
                    <textarea
                      rows={2}
                      value={rQuery}
                      onChange={(e) => setRQuery(e.target.value)}
                      placeholder={
                        rSource === 'metrics'
                          ? 'sum(increase(velda_container_traps_total[5m]))'
                          : '{job="velda-edge"} |= "OOMKilled"'
                      }
                      className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-2.5 py-1.5 mono text-xs text-[#24292E] dark:text-[#F0F2F5]"
                    />
                  </Field>
                )}

                <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                  <Field label="Eval Interval (sec)" hint="30..86400">
                    <Input
                      type="number"
                      min={30}
                      max={86400}
                      value={rEvalSec}
                      onChange={(e) => setREvalSec(e.target.value)}
                      className="mono text-xs"
                    />
                  </Field>
                  <Field label="For Duration (sec)" hint="Anti-flap wait (0 = immediate)">
                    <Input
                      type="number"
                      min={0}
                      max={86400}
                      value={rForSec}
                      onChange={(e) => setRForSec(e.target.value)}
                      className="mono text-xs"
                    />
                  </Field>
                  <Field label="Repeat Cooldown (sec)" hint="Min gap between alerts">
                    <Input
                      type="number"
                      min={0}
                      max={604800}
                      value={rCooldownSec}
                      onChange={(e) => setRCooldownSec(e.target.value)}
                      className="mono text-xs"
                    />
                  </Field>
                </div>

                <Field label="Notification Channels" hint="Select channels notified when this rule fires or resolves">
                  {channels.length === 0 ? (
                    <div className="text-xs text-slate-500 dark:text-[#8E95A5] rounded border border-dashed border-[#DCE1E7] dark:border-[#2C3235] px-3 py-2 flex items-center justify-between">
                      <span>No notification channels configured yet.</span>
                      {canWrite && (
                        <Button size="sm" variant="secondary" type="button" onClick={openNewChannel}>
                          <Plus className="w-3 h-3" /> Add Channel
                        </Button>
                      )}
                    </div>
                  ) : (
                    <div className="flex flex-wrap gap-2">
                      {channels.map((ch) => {
                        const selected = rChannels.includes(ch.id);
                        return (
                          <button
                            key={ch.id}
                            type="button"
                            onClick={() =>
                              setRChannels((prev) =>
                                prev.includes(ch.id) ? prev.filter((x) => x !== ch.id) : [...prev, ch.id],
                              )
                            }
                            className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded border text-xs transition-colors cursor-pointer ${
                              selected
                                ? 'border-[var(--velda-accent)] bg-[var(--velda-accent)]/10 text-[#24292E] dark:text-[#F0F2F5]'
                                : 'border-[#DCE1E7] dark:border-[#2C3235] text-slate-600 dark:text-[#A5AEBE]'
                            }`}
                          >
                            {selected && <Check className="w-3 h-3 text-[var(--velda-accent)]" />}
                            <span className="font-medium">{ch.name}</span>
                            <span className="text-[10px] uppercase text-slate-400">{ch.kind}</span>
                          </button>
                        );
                      })}
                    </div>
                  )}
                </Field>

                <div className="flex justify-end gap-2">
                  <Button variant="ghost" onClick={() => setRuleFormOpen(false)}>
                    Cancel
                  </Button>
                  <Button variant="primary" disabled={!canWrite || savingRule} onClick={() => void handleSaveRule()}>
                    <Save className="w-3.5 h-3.5" />
                    {savingRule ? 'Saving…' : editingRuleId ? 'Save Rule' : 'Create Rule'}
                  </Button>
                </div>
              </div>
            </Panel>
          )}

          <Panel
            title="Alert Rules"
            subtitle="Built-in health rules are seeded automatically. Bind notification channels to receive alerts."
          >
            <div className="overflow-x-auto">
              <table className="w-full text-xs">
                <thead>
                  <tr className="border-b border-[#DCE1E7] dark:border-[#2C3235] text-left text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                    <th className="py-2 pr-3">Rule</th>
                    <th className="py-2 pr-3">State</th>
                    <th className="py-2 pr-3">Condition</th>
                    <th className="py-2 pr-3">Last Evaluation</th>
                    <th className="py-2 pr-3">Channels</th>
                    <th className="py-2 text-right">Actions</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
                  {rules.map((rule) => {
                    const silenced = Boolean(rule.silenced_until && Date.parse(rule.silenced_until) > Date.now());
                    return (
                      <tr key={rule.id} className="hover:bg-slate-50/70 dark:hover:bg-[#1C1F23]/60">
                        <td className="py-2.5 pr-3">
                          <div className="flex items-center gap-1.5 flex-wrap">
                            <span className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{rule.name}</span>
                            <Badge tone={severityTone(rule.severity)}>{rule.severity}</Badge>
                            {rule.builtin && <Badge tone="neutral">built-in</Badge>}
                          </div>
                          {rule.description && (
                            <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] mt-0.5 max-w-md">
                              {rule.description}
                            </div>
                          )}
                        </td>
                        <td className="py-2.5 pr-3 whitespace-nowrap">{stateBadge(rule)}</td>
                        <td className="py-2.5 pr-3 whitespace-nowrap">
                          <div className="mono text-[11px] text-[#24292E] dark:text-[#F0F2F5]">
                            {rule.source === 'tls_cert' ? 'tls_days' : rule.source}{' '}
                            {OPERATOR_LABELS[rule.operator]} {rule.threshold}
                          </div>
                          <div className="text-[10.5px] text-slate-400">
                            every {rule.eval_interval_sec}s · for {rule.for_duration_sec}s
                          </div>
                        </td>
                        <td className="py-2.5 pr-3 max-w-xs">
                          {rule.last_error ? (
                            <div className="text-[11px] text-rose-500 flex items-center gap-1">
                              <AlertTriangle className="w-3 h-3 shrink-0" />
                              <span className="truncate" title={rule.last_error}>
                                {rule.last_error}
                              </span>
                            </div>
                          ) : (
                            <div className="text-[11px] text-slate-600 dark:text-[#C7CDD6] truncate" title={rule.last_detail}>
                              {rule.last_detail || 'Waiting for first evaluation'}
                            </div>
                          )}
                          <div className="text-[10px] text-slate-400 mt-0.5">{formatTimeShort(rule.last_eval_at)}</div>
                        </td>
                        <td className="py-2.5 pr-3">
                          {rule.channel_ids.length === 0 ? (
                            <span className="text-[11px] text-slate-400">None</span>
                          ) : (
                            <div className="flex flex-wrap gap-1">
                              {rule.channel_ids.map((cid) => {
                                const ch = channels.find((c) => c.id === cid);
                                return (
                                  <Badge key={cid} tone="blue" className="mono">
                                    {ch ? ch.name : cid}
                                  </Badge>
                                );
                              })}
                            </div>
                          )}
                        </td>
                        <td className="py-2.5 text-right whitespace-nowrap">
                          <div className="inline-flex items-center gap-1">
                            {canWrite && (
                              <>
                                <Button
                                  size="sm"
                                  variant="ghost"
                                  disabled={evaluatingId === rule.id}
                                  onClick={() => void handleEvaluateNow(rule)}
                                  title="Evaluate Now"
                                >
                                  <Play className="w-3.5 h-3.5" />
                                </Button>
                                <Button
                                  size="sm"
                                  variant="ghost"
                                  onClick={() => void handleSilence(rule, silenced ? 0 : 60)}
                                  title={silenced ? 'Unsilence rule' : 'Silence for 1 hour'}
                                >
                                  <BellOff className={`w-3.5 h-3.5 ${silenced ? 'text-purple-500' : ''}`} />
                                </Button>
                                <Button size="sm" variant="ghost" onClick={() => openEditRule(rule)} title="Edit rule">
                                  <Pencil className="w-3.5 h-3.5" />
                                </Button>
                                {!rule.builtin && (
                                  <Button
                                    size="sm"
                                    variant="ghost"
                                    onClick={() => setDeleteRuleTarget(rule)}
                                    title="Delete rule"
                                  >
                                    <Trash2 className="w-3.5 h-3.5 text-rose-500" />
                                  </Button>
                                )}
                              </>
                            )}
                          </div>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </Panel>
        </div>
      )}

      {/* TAB 2: NOTIFICATION CHANNELS */}
      {tab === 'channels' && (
        <div className="space-y-4">
          {chFormOpen && (
            <Panel
              title={editingCh ? `Edit Channel: ${editingCh.id}` : 'New Notification Channel'}
              subtitle="All webhook URLs, bot tokens, and signing secrets are write-only, encrypted at rest with cp-local.key, and never returned to the UI."
              actions={
                <div className="flex items-center gap-2">
                  <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer">
                    <Switch checked={cEnabled} onChange={setCEnabled} label="Enabled" disabled={!canWrite} />
                    <span>Enabled</span>
                  </label>
                  <Button size="sm" variant="ghost" onClick={() => setChFormOpen(false)}>
                    <X className="w-3.5 h-3.5" />
                  </Button>
                </div>
              }
            >
              <div className="space-y-3.5">
                <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                  <Field label="Channel ID" hint="slug (e.g. ops-slack)" required>
                    <Input
                      value={cId}
                      onChange={(e) => setCId(e.target.value)}
                      disabled={Boolean(editingCh)}
                      placeholder="ops-slack"
                      className="mono text-xs"
                    />
                  </Field>
                  <Field label="Display Name" required>
                    <Input
                      value={cName}
                      onChange={(e) => setCName(e.target.value)}
                      placeholder="Ops Slack #alerts"
                      className="text-xs"
                    />
                  </Field>
                  <Field label="Provider" required>
                    <Select
                      value={cKind}
                      disabled={Boolean(editingCh)}
                      onChange={(e) => setCKind(e.target.value as AlertChannelKind)}
                    >
                      <option value="slack">Slack Webhook</option>
                      <option value="discord">Discord Webhook</option>
                      <option value="telegram">Telegram Bot</option>
                      <option value="webhook">Generic Webhook (JSON + HMAC)</option>
                    </Select>
                  </Field>
                </div>

                {cKind === 'telegram' ? (
                  <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                    <Field
                      label="Telegram Bot Token"
                      hint={
                        editingCh?.configured_secrets.includes('bot_token')
                          ? 'Sealed in DB — leave blank to keep existing token'
                          : 'Write-only, never returned to UI'
                      }
                      required={!editingCh}
                    >
                      <Input
                        type="password"
                        value={cBotToken}
                        onChange={(e) => setCBotToken(e.target.value)}
                        placeholder={
                          editingCh?.configured_secrets.includes('bot_token')
                            ? 'Leave blank to preserve sealed token'
                            : '123456789:AA...'
                        }
                        className="mono text-xs"
                      />
                    </Field>
                    <Field label="Chat ID" hint="Group or channel ID (e.g. -1001234567890)" required>
                      <Input
                        value={cChatId}
                        onChange={(e) => setCChatId(e.target.value)}
                        placeholder="-1001234567890"
                        className="mono text-xs"
                      />
                    </Field>
                  </div>
                ) : (
                  <div className="space-y-3">
                    <Field
                      label="Webhook URL"
                      hint={
                        editingCh?.configured_secrets.includes('webhook_url')
                          ? 'Sealed in DB — leave blank to keep existing URL'
                          : CHANNEL_KIND_META[cKind].secretHint
                      }
                      required={!editingCh}
                    >
                      <Input
                        type="password"
                        value={cWebhookUrl}
                        onChange={(e) => setCWebhookUrl(e.target.value)}
                        placeholder={
                          editingCh?.configured_secrets.includes('webhook_url')
                            ? 'Leave blank to preserve sealed webhook URL'
                            : 'https://hooks.example.com/...'
                        }
                        className="mono text-xs"
                      />
                    </Field>
                    {cKind === 'webhook' && (
                      <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                        <Field
                          label="HMAC Signing Secret (Optional)"
                          hint="Sends X-Velda-Signature: sha256=..."
                        >
                          <Input
                            type="password"
                            value={cSigningSecret}
                            onChange={(e) => setCSigningSecret(e.target.value)}
                            placeholder={
                              editingCh?.configured_secrets.includes('signing_secret')
                                ? 'Leave blank to preserve sealed secret'
                                : 'Optional HMAC-SHA256 secret'
                            }
                            className="mono text-xs"
                          />
                        </Field>
                        <Field label="Authorization Header (Optional)" hint="e.g. Bearer ... (write-only)">
                          <Input
                            type="password"
                            value={cAuthHeader}
                            onChange={(e) => setCAuthHeader(e.target.value)}
                            placeholder={
                              editingCh?.configured_secrets.includes('auth_header')
                                ? 'Leave blank to preserve sealed header'
                                : 'Optional Authorization header value'
                            }
                            className="mono text-xs"
                          />
                        </Field>
                      </div>
                    )}
                  </div>
                )}

                <div className="max-w-xs">
                  <Field label="Delivery Timeout (sec)" hint="2..30">
                    <Input
                      type="number"
                      min={2}
                      max={30}
                      value={cTimeoutSec}
                      onChange={(e) => setCTimeoutSec(e.target.value)}
                      className="mono text-xs"
                    />
                  </Field>
                </div>

                <div className="flex justify-end gap-2">
                  <Button variant="ghost" onClick={() => setChFormOpen(false)}>
                    Cancel
                  </Button>
                  <Button variant="primary" disabled={!canWrite || savingCh} onClick={() => void handleSaveChannel()}>
                    <Save className="w-3.5 h-3.5" />
                    {savingCh ? 'Saving…' : editingCh ? 'Save Channel' : 'Create Channel'}
                  </Button>
                </div>
              </div>
            </Panel>
          )}

          <Panel
            title="Notification Channels"
            subtitle="Write-only encrypted destinations for alert delivery (Slack, Discord, Telegram, Generic Webhook)."
          >
            {channels.length === 0 ? (
              <div className="py-10 text-center space-y-2.5">
                <Webhook className="w-8 h-8 text-slate-400 mx-auto" />
                <p className="text-sm font-medium text-[#24292E] dark:text-[#F0F2F5]">No notification channels yet</p>
                <p className="text-xs text-slate-500 dark:text-[#8E95A5]">
                  Add a Slack, Discord, Telegram, or Webhook channel, then attach it to your Alert Rules.
                </p>
                {canWrite && (
                  <div className="pt-1">
                    <Button size="sm" variant="primary" onClick={openNewChannel}>
                      <Plus className="w-3.5 h-3.5" /> New Channel
                    </Button>
                  </div>
                )}
              </div>
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full text-xs">
                  <thead>
                    <tr className="border-b border-[#DCE1E7] dark:border-[#2C3235] text-left text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                      <th className="py-2 pr-3">Channel</th>
                      <th className="py-2 pr-3">Provider</th>
                      <th className="py-2 pr-3">Sealed Credentials</th>
                      <th className="py-2 pr-3">Config</th>
                      <th className="py-2 text-right">Actions</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
                    {channels.map((ch) => (
                      <tr key={ch.id} className="hover:bg-slate-50/70 dark:hover:bg-[#1C1F23]/60">
                        <td className="py-2.5 pr-3">
                          <div className="flex items-center gap-2">
                            <span
                              className={`w-2 h-2 rounded-full shrink-0 ${ch.enabled ? 'bg-emerald-500' : 'bg-rose-500'}`}
                            />
                            <div>
                              <div className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{ch.name}</div>
                              <div className="mono text-[10.5px] text-slate-400">{ch.id}</div>
                            </div>
                          </div>
                        </td>
                        <td className="py-2.5 pr-3">
                          <Badge tone="blue" className="uppercase">
                            {ch.kind}
                          </Badge>
                        </td>
                        <td className="py-2.5 pr-3">
                          <div className="flex flex-wrap gap-1">
                            {ch.configured_secrets.map((k) => (
                              <Badge key={k} tone="emerald" className="mono inline-flex items-center gap-1">
                                <Lock className="w-2.5 h-2.5" />
                                {k}
                              </Badge>
                            ))}
                          </div>
                        </td>
                        <td className="py-2.5 pr-3 mono text-[11px] text-slate-500 dark:text-[#8E95A5]">
                          {ch.kind === 'telegram' && typeof ch.config?.chat_id === 'string'
                            ? `chat_id=${ch.config.chat_id}`
                            : `timeout=${String(ch.config?.timeout_sec ?? 10)}s`}
                        </td>
                        <td className="py-2.5 text-right whitespace-nowrap">
                          {canWrite && (
                            <div className="inline-flex items-center gap-1">
                              <Button
                                size="sm"
                                variant="secondary"
                                disabled={testingChId === ch.id}
                                onClick={() => void handleTestChannel(ch)}
                                title="Send Test Notification"
                              >
                                <Send className="w-3 h-3" />
                                {testingChId === ch.id ? 'Sending…' : 'Send Test'}
                              </Button>
                              <Button size="sm" variant="ghost" onClick={() => openEditChannel(ch)} title="Edit">
                                <Pencil className="w-3.5 h-3.5" />
                              </Button>
                              <Button
                                size="sm"
                                variant="ghost"
                                onClick={() => setDeleteChTarget(ch)}
                                title="Delete"
                              >
                                <Trash2 className="w-3.5 h-3.5 text-rose-500" />
                              </Button>
                            </div>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </Panel>
        </div>
      )}

      {/* TAB 3: ALERT HISTORY */}
      {tab === 'history' && (
        <Panel
          title="Alert Delivery History"
          subtitle="Recent firing, recovery, and manual test events with per-channel delivery status."
        >
          {events.length === 0 ? (
            <div className="py-10 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
              No alert events recorded yet.
            </div>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-xs">
                <thead>
                  <tr className="border-b border-[#DCE1E7] dark:border-[#2C3235] text-left text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                    <th className="py-2 pr-3">Time</th>
                    <th className="py-2 pr-3">Event</th>
                    <th className="py-2 pr-3">Rule</th>
                    <th className="py-2 pr-3">Summary</th>
                    <th className="py-2">Deliveries</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
                  {events.map((ev) => (
                    <tr key={ev.id} className="hover:bg-slate-50/70 dark:hover:bg-[#1C1F23]/60">
                      <td className="py-2.5 pr-3 whitespace-nowrap text-[11px] text-slate-500 dark:text-[#8E95A5]">
                        {formatTimeShort(ev.created_at)}
                      </td>
                      <td className="py-2.5 pr-3 whitespace-nowrap">
                        <Badge
                          tone={
                            ev.event_type === 'firing'
                              ? 'rose'
                              : ev.event_type === 'resolved'
                                ? 'emerald'
                                : 'blue'
                          }
                          className="uppercase"
                        >
                          {ev.event_type}
                        </Badge>
                      </td>
                      <td className="py-2.5 pr-3">
                        <div className="font-medium text-[#24292E] dark:text-[#F0F2F5]">{ev.rule_name}</div>
                        <div className="mono text-[10.5px] text-slate-400">{ev.rule_id}</div>
                      </td>
                      <td className="py-2.5 pr-3 text-[11px] text-slate-600 dark:text-[#C7CDD6] max-w-md">
                        {ev.summary}
                      </td>
                      <td className="py-2.5">
                        {ev.deliveries.length === 0 ? (
                          <span className="text-[11px] text-slate-400">No channels attached</span>
                        ) : (
                          <div className="flex flex-wrap gap-1">
                            {ev.deliveries.map((d, i) => (
                              <span key={`${d.channel_id}-${i}`} title={d.error || `HTTP ${d.status_code ?? 200}`}>
                                <Badge
                                  tone={d.ok ? 'emerald' : 'rose'}
                                  className="inline-flex items-center gap-1"
                                >
                                  {d.ok ? (
                                    <CheckCircle2 className="w-2.5 h-2.5" />
                                  ) : (
                                    <XCircle className="w-2.5 h-2.5" />
                                  )}
                                  {d.channel_name}
                                  {d.status_code ? ` (${d.status_code})` : ''}
                                </Badge>
                              </span>
                            ))}
                          </div>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Panel>
      )}

      <ConfirmDialog
        open={Boolean(deleteRuleTarget)}
        title="Delete Alert Rule?"
        message={`Delete custom alert rule "${deleteRuleTarget?.name}"?`}
        confirmLabel="Delete Rule"
        onCancel={() => setDeleteRuleTarget(null)}
        onConfirm={() => void handleDeleteRule()}
      />
      <ConfirmDialog
        open={Boolean(deleteChTarget)}
        title="Delete Notification Channel?"
        message={`Delete channel "${deleteChTarget?.name}" and detach it from all alert rules?`}
        confirmLabel="Delete Channel"
        onCancel={() => setDeleteChTarget(null)}
        onConfirm={() => void handleDeleteChannel()}
      />
    </div>
  );
}
