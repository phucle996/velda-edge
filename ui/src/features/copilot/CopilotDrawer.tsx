import { useEffect, useRef, useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  GitPullRequest,
  Loader2,
  MessageSquare,
  Send,
  Settings,
  ShieldCheck,
  Sparkles,
  Trash2,
  Upload,
  X,
} from 'lucide-react';
import { apiRequest, copyToClipboard } from '../../api/client';
import { useAuth } from '../../auth/AuthContext';
import { Badge, Button, Field, Input, Select } from '../../components/ui';

interface CopilotSettings {
  provider: 'openai' | 'gemini' | 'anthropic';
  endpoint: string;
  model: string;
  api_key: string;
  has_api_key: boolean;
  temperature: number;
  max_tokens: number;
  enabled: boolean;
  source: string;
}

interface ValidationReport {
  valid: boolean;
  mode?: string;
  listeners?: number;
  upstreams?: number;
  tls?: number;
  etp?: number;
  plugins?: number;
  routes?: number;
  summary?: string;
  error?: string;
}

interface ChatTurn {
  id: string;
  serverId?: number;
  role: 'user' | 'assistant';
  content: string;
  bundle?: Record<string, unknown> | null;
  validation?: ValidationReport | null;
  repaired?: boolean;
  loadedDocs?: string[];
  lookupRounds?: number;
  applied?: boolean;
  provider?: string;
  model?: string;
}

interface StoredMessageDTO {
  id: number;
  role: 'user' | 'assistant';
  content: string;
  bundle?: Record<string, unknown> | null;
  validation?: ValidationReport | null;
  repaired?: boolean;
  loaded_docs?: string[];
  lookup_rounds?: number;
  applied?: boolean;
  provider?: string;
  model?: string;
}

const PROVIDER_PRESETS = [
  {
    label: 'OpenAI',
    provider: 'openai' as const,
    endpoint: 'https://api.openai.com/v1',
    model: 'gpt-4o-mini',
  },
  {
    label: 'Ollama (Local)',
    provider: 'openai' as const,
    endpoint: 'http://127.0.0.1:11434/v1',
    model: 'qwen2.5-coder:14b',
  },
  {
    label: 'Google Gemini',
    provider: 'gemini' as const,
    endpoint: 'https://generativelanguage.googleapis.com',
    model: 'gemini-2.5-flash',
  },
  {
    label: 'Anthropic Claude',
    provider: 'anthropic' as const,
    endpoint: 'https://api.anthropic.com',
    model: 'claude-sonnet-4-20250514',
  },
];

function stripVeldaConfigBlock(text: string): string {
  return text.replace(/```(?:velda-config|json)?\s*\n\{[\s\S]*?\}\s*```/g, '').trim();
}

function summarizeCounts(v: ValidationReport): string {
  return [
    v.listeners ? `${v.listeners} listener${v.listeners > 1 ? 's' : ''}` : '',
    v.upstreams ? `${v.upstreams} upstream${v.upstreams > 1 ? 's' : ''}` : '',
    v.tls ? `${v.tls} tls` : '',
    v.etp ? `${v.etp} etp` : '',
    v.plugins ? `${v.plugins} plugin${v.plugins > 1 ? 's' : ''}` : '',
    v.routes ? `${v.routes} route${v.routes > 1 ? 's' : ''}` : '',
  ]
    .filter(Boolean)
    .join(' · ');
}

export function CopilotDrawer({ open, onClose }: { open: boolean; onClose: () => void }) {
  const { can, user } = useAuth();
  const navigate = useNavigate();
  const location = useLocation();
  const canImport = can('config:import');

  const [tab, setTab] = useState<'chat' | 'settings'>('chat');
  const [settings, setSettings] = useState<CopilotSettings | null>(null);
  const [turns, setTurns] = useState<ChatTurn[]>([]);
  const [loadingHistory, setLoadingHistory] = useState(false);
  const [input, setInput] = useState('');
  const [sending, setSending] = useState(false);
  const [includeDraft, setIncludeDraft] = useState(true);
  const [autoFix, setAutoFix] = useState(true);
  const [expandedBundles, setExpandedBundles] = useState<Record<string, boolean>>({});
  const [applyingId, setApplyingId] = useState<string | null>(null);

  const [provider, setProvider] = useState<'openai' | 'gemini' | 'anthropic'>('openai');
  const [endpoint, setEndpoint] = useState('https://api.openai.com/v1');
  const [model, setModel] = useState('gpt-4o-mini');
  const [apiKey, setApiKey] = useState('');
  const [temperature, setTemperature] = useState('0.2');
  const [maxTokens, setMaxTokens] = useState('2048');
  const [enabled, setEnabled] = useState(true);
  const [savingSettings, setSavingSettings] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<{ ok: boolean; text: string } | null>(null);

  const scrollRef = useRef<HTMLDivElement>(null);

  const loadSettings = async () => {
    try {
      const cfg = await apiRequest<CopilotSettings>('/api/v1/copilot/config');
      setSettings(cfg);
      setProvider(cfg.provider || 'openai');
      setEndpoint(cfg.endpoint || '');
      setModel(cfg.model || '');
      setApiKey(cfg.api_key || '');
      setTemperature(String(cfg.temperature ?? 0.2));
      setMaxTokens(String(cfg.max_tokens ?? 2048));
      setEnabled(Boolean(cfg.enabled));
    } catch {
    }
  };

  const loadHistory = async () => {
    setLoadingHistory(true);
    try {
      const res = await apiRequest<{ items: StoredMessageDTO[] }>('/api/v1/copilot/messages');
      setTurns(
        (res.items ?? []).map((m) => ({
          id: `db-${m.id}`,
          serverId: m.id,
          role: m.role,
          content: m.content,
          bundle: m.bundle ?? null,
          validation: m.validation ?? null,
          repaired: m.repaired,
          loadedDocs: m.loaded_docs,
          lookupRounds: m.lookup_rounds,
          applied: m.applied,
          provider: m.provider,
          model: m.model,
        })),
      );
    } catch {
    } finally {
      setLoadingHistory(false);
    }
  };

  useEffect(() => {
    setTurns([]);
  }, [user?.id]);

  useEffect(() => {
    if (open) {
      void loadSettings();
      void loadHistory();
    }
  }, [open, user?.id]);

  useEffect(() => {
    if (scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [turns, sending]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose]);

  if (!open) return null;

  const sendMessage = async (overrideText?: string) => {
    const text = (overrideText ?? input).trim();
    if (!text || sending) return;
    const userTurn: ChatTurn = { id: `u-${Date.now()}`, role: 'user', content: text };
    const nextTurns = [...turns, userTurn];
    setTurns(nextTurns);
    if (!overrideText) setInput('');
    setSending(true);
    try {
      const res = await apiRequest<{
        message_id?: number;
        reply: string;
        bundle?: Record<string, unknown>;
        validation?: ValidationReport;
        repaired?: boolean;
        loaded_docs?: string[];
        lookup_rounds?: number;
        provider: string;
        model: string;
      }>('/api/v1/copilot/chat', {
        method: 'POST',
        body: {
          messages: nextTurns.map((t) => ({ role: t.role, content: t.content })),
          include_draft_context: includeDraft,
          auto_fix: autoFix,
          current_path: location.pathname,
        },
      });
      const turnId = res.message_id ? `db-${res.message_id}` : `a-${Date.now()}`;
      setTurns((prev) => [
        ...prev,
        {
          id: turnId,
          serverId: res.message_id,
          role: 'assistant',
          content: res.reply,
          bundle: res.bundle ?? null,
          validation: res.validation ?? null,
          repaired: res.repaired,
          loadedDocs: res.loaded_docs,
          lookupRounds: res.lookup_rounds,
          provider: res.provider,
          model: res.model,
        },
      ]);
      if (res.bundle) {
        setExpandedBundles((prev) => ({ ...prev, [turnId]: !res.validation?.valid }));
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Copilot request failed';
      toast.error(msg);
      setTurns((prev) => [
        ...prev,
        {
          id: `e-${Date.now()}`,
          role: 'assistant',
          content: `Error: ${msg}`,
        },
      ]);
    } finally {
      setSending(false);
    }
  };

  const applyBundle = async (turn: ChatTurn) => {
    if (!turn.bundle) return;
    setApplyingId(turn.id);
    try {
      const res = await apiRequest<{ note?: string }>('/api/v1/config/import', {
        method: 'POST',
        body: turn.bundle,
      });
      toast.success(res.note || 'Applied configuration to Working Draft');
      window.dispatchEvent(new Event('velda:draft-changed'));
      setTurns((prev) => prev.map((t) => (t.id === turn.id ? { ...t, applied: true } : t)));
      if (turn.serverId) {
        void apiRequest(`/api/v1/copilot/messages/${turn.serverId}/applied`, { method: 'POST' }).catch(() => {});
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to apply bundle');
    } finally {
      setApplyingId(null);
    }
  };

  const saveSettings = async () => {
    setSavingSettings(true);
    setTestResult(null);
    try {
      const saved = await apiRequest<CopilotSettings>('/api/v1/copilot/config', {
        method: 'PUT',
        body: {
          provider,
          endpoint: endpoint.trim(),
          model: model.trim(),
          api_key: apiKey.trim(),
          temperature: Number(temperature) || 0.2,
          max_tokens: Number(maxTokens) || 2048,
          enabled,
        },
      });
      setSettings(saved);
      setApiKey(saved.api_key || '');
      toast.success(`Saved AI Copilot (${saved.provider} · ${saved.model})`);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save Copilot settings');
    } finally {
      setSavingSettings(false);
    }
  };

  const runTest = async () => {
    setTesting(true);
    setTestResult(null);
    try {
      const res = await apiRequest<{
        ok: boolean;
        provider: string;
        model: string;
        latency_ms: number;
        reply?: string;
        error?: string;
      }>('/api/v1/copilot/test', { method: 'POST' });
      if (res.ok) {
        setTestResult({
          ok: true,
          text: `Connected to ${res.provider} (${res.model}) in ${res.latency_ms}ms`,
        });
      } else {
        setTestResult({ ok: false, text: res.error || 'Connection failed' });
      }
    } catch (err) {
      setTestResult({ ok: false, text: err instanceof Error ? err.message : 'Test failed' });
    } finally {
      setTesting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex justify-end bg-black/45 backdrop-blur-[1px]" onClick={onClose}>
      <div
        onClick={(e) => e.stopPropagation()}
        className="w-full max-w-[540px] h-full bg-white dark:bg-[#141619] border-l border-[#DCE1E7] dark:border-[#2C3235] shadow-2xl flex flex-col"
      >
        <div className="px-4 py-3 border-b border-[#DCE1E7] dark:border-[#2C3235] flex items-center justify-between gap-2 shrink-0">
          <div className="flex items-center gap-2 min-w-0">
            <div className="w-7 h-7 rounded-md bg-gradient-to-br from-[#FF780A] to-[#3871DC] flex items-center justify-center text-white shrink-0">
              <Sparkles className="w-4 h-4" />
            </div>
            <div className="min-w-0">
              <div className="flex items-center gap-1.5 text-[13.5px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                Velda AI Copilot
                <span
                  className={`w-2 h-2 rounded-full ${settings?.enabled ? 'bg-emerald-500' : 'bg-amber-400'}`}
                  title={settings?.enabled ? `Active: ${settings.provider} / ${settings.model}` : 'Not configured'}
                />
              </div>
              <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] truncate mono">
                {settings?.enabled ? `${settings.provider} · ${settings.model}` : 'Configure LLM provider to start'}
              </div>
            </div>
          </div>

          <div className="flex items-center gap-1 shrink-0">
            <Button
              size="sm"
              variant={tab === 'chat' ? 'primary' : 'ghost'}
              onClick={() => setTab('chat')}
            >
              <MessageSquare className="w-3.5 h-3.5" /> Chat
            </Button>
            {canImport && (
              <Button
                size="sm"
                variant={tab === 'settings' ? 'primary' : 'ghost'}
                onClick={() => setTab('settings')}
              >
                <Settings className="w-3.5 h-3.5" /> Setup
              </Button>
            )}
            <button
              type="button"
              onClick={onClose}
              aria-label="Close Copilot"
              className="p-1.5 rounded text-slate-400 hover:text-slate-700 hover:bg-slate-100 dark:hover:bg-[#22252B] dark:hover:text-[#F0F2F5] cursor-pointer"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        {tab === 'chat' ? (
          <>
            <div ref={scrollRef} className="flex-1 overflow-y-auto px-4 py-4 space-y-4">
              {settings && !settings.enabled && (
                <div className="rounded-md border border-amber-500/35 bg-amber-500/10 p-3 flex items-center justify-between gap-3">
                  <div className="text-xs text-amber-900 dark:text-[#FF9830]">
                    AI Copilot is not configured yet. Add OpenAI, local Ollama/vLLM, Gemini, or Claude credentials.
                  </div>
                  {canImport && (
                    <Button size="sm" variant="primary" onClick={() => setTab('settings')}>
                      Configure
                    </Button>
                  )}
                </div>
              )}

              {loadingHistory && turns.length === 0 ? (
                <div className="h-full min-h-[200px] flex items-center justify-center gap-2 text-xs text-slate-500 dark:text-[#8E95A5]">
                  <Loader2 className="w-3.5 h-3.5 animate-spin" /> Loading conversation…
                </div>
              ) : turns.length === 0 ? (
                <div className="h-full min-h-[260px] flex flex-col items-center justify-center text-center px-6 space-y-2.5">
                  <div className="w-10 h-10 rounded-lg bg-gradient-to-br from-[#FF780A]/15 to-[#3871DC]/15 border border-[#DCE1E7] dark:border-[#2C3235] flex items-center justify-center text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]">
                    <Sparkles className="w-5 h-5" />
                  </div>
                  <div className="text-sm font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                    Velda Edge AI Copilot
                  </div>
                  <p className="text-xs text-slate-500 dark:text-[#8E95A5] max-w-sm leading-relaxed">
                    Ask anything about Velda Edge or describe the configuration you want to build. The prompt harness loads only the exact specs and redacted draft resources needed, and dry-run validates every bundle before applying to Working Draft.
                  </p>
                </div>
              ) : (
                turns.map((turn) => {
                  const isUser = turn.role === 'user';
                  const displayBody = turn.bundle ? stripVeldaConfigBlock(turn.content) : turn.content;
                  const bundleJson = turn.bundle ? JSON.stringify(turn.bundle, null, 2) : '';
                  const expanded = Boolean(expandedBundles[turn.id]);

                  return (
                    <div key={turn.id} className={`flex flex-col ${isUser ? 'items-end' : 'items-start'} space-y-2`}>
                      <div
                        className={`max-w-[92%] rounded-lg px-3 py-2 text-[12.5px] leading-relaxed whitespace-pre-wrap ${
                          isUser
                            ? 'bg-[var(--velda-accent)] text-white'
                            : 'bg-slate-100 dark:bg-[#1D2026] text-[#24292E] dark:text-[#E2E8F0] border border-[#DCE1E7] dark:border-[#2C3235]'
                        }`}
                      >
                        {displayBody || (turn.bundle ? 'Generated configuration bundle:' : '')}
                      </div>

                      {!isUser && turn.loadedDocs && turn.loadedDocs.length > 0 && (
                        <div className="flex flex-wrap items-center gap-1 text-[10.5px] mono text-slate-400 dark:text-[#6E7687]">
                          <span>Harness:</span>
                          {turn.loadedDocs.map((d) => (
                            <span
                              key={d}
                              className="px-1.5 py-0.5 rounded bg-slate-100 dark:bg-[#181B1F] border border-[#DCE1E7] dark:border-[#2C3235]"
                            >
                              {d}
                            </span>
                          ))}
                          {turn.lookupRounds ? <span>({turn.lookupRounds} lookup)</span> : null}
                        </div>
                      )}

                      {turn.bundle && (
                        <div className="w-full rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] overflow-hidden">
                          <div className="px-3 py-2 border-b border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#111217] flex flex-wrap items-center justify-between gap-2">
                            <div className="flex flex-wrap items-center gap-1.5">
                              {turn.validation?.valid ? (
                                <Badge tone="green">
                                  <CheckCircle2 className="w-3 h-3" /> Dry-Run Valid
                                </Badge>
                              ) : (
                                <Badge tone="red">
                                  <AlertTriangle className="w-3 h-3" /> Dry-Run Failed
                                </Badge>
                              )}
                              {turn.repaired && <Badge tone="blue">Auto-repaired</Badge>}
                              {turn.validation?.valid && (
                                <span className="mono text-[11px] text-slate-500 dark:text-[#8E95A5]">
                                  {summarizeCounts(turn.validation)}
                                </span>
                              )}
                            </div>

                            <div className="flex items-center gap-1">
                              <button
                                type="button"
                                onClick={async () => {
                                  const ok = await copyToClipboard(bundleJson);
                                  if (ok) toast.success('Copied config JSON');
                                }}
                                className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-[11px] text-slate-500 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5] cursor-pointer"
                              >
                                <Copy className="w-3 h-3" /> Copy
                              </button>
                              <button
                                type="button"
                                onClick={() =>
                                  setExpandedBundles((prev) => ({ ...prev, [turn.id]: !prev[turn.id] }))
                                }
                                className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded text-[11px] text-slate-500 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5] cursor-pointer"
                              >
                                {expanded ? <ChevronDown className="w-3 h-3" /> : <ChevronRight className="w-3 h-3" />}
                                JSON
                              </button>
                            </div>
                          </div>

                          {turn.validation && !turn.validation.valid && (
                            <div className="px-3 py-2 bg-rose-500/8 border-b border-rose-500/20 text-[11.5px] text-rose-700 dark:text-[#FF7383] flex items-start justify-between gap-2">
                              <span className="mono break-words min-w-0 flex-1">{turn.validation.error}</span>
                              <Button
                                size="sm"
                                variant="secondary"
                                className="shrink-0"
                                disabled={sending}
                                onClick={() =>
                                  void sendMessage(
                                    `Fix the validation error in the previous JSON: ${turn.validation?.error}`,
                                  )
                                }
                              >
                                Ask AI to Fix
                              </Button>
                            </div>
                          )}

                          {expanded && (
                            <pre className="p-2.5 text-[11px] mono bg-[#F8FAFC] dark:bg-[#0D0E12] text-slate-800 dark:text-[#D8DEE9] overflow-x-auto max-h-60 border-b border-[#DCE1E7] dark:border-[#2C3235]">
                              {bundleJson}
                            </pre>
                          )}

                          <div className="px-3 py-2 flex flex-wrap items-center justify-between gap-2">
                            <span className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                              Applies to Working Draft only (never auto-publishes).
                            </span>
                            <div className="flex items-center gap-1.5">
                              {turn.applied ? (
                                <>
                                  <Badge tone="green">
                                    <Check className="w-3 h-3" /> Applied
                                  </Badge>
                                  <Button
                                    size="sm"
                                    variant="primary"
                                    onClick={() => {
                                      onClose();
                                      navigate('/changes?tab=draft');
                                    }}
                                  >
                                    <GitPullRequest className="w-3.5 h-3.5" /> Review Diff &amp; PR
                                  </Button>
                                </>
                              ) : (
                                canImport &&
                                turn.validation?.valid && (
                                  <Button
                                    size="sm"
                                    variant="amber"
                                    disabled={applyingId === turn.id}
                                    onClick={() => void applyBundle(turn)}
                                  >
                                    <Upload className="w-3.5 h-3.5" />
                                    {applyingId === turn.id ? 'Applying…' : 'Apply to Draft'}
                                  </Button>
                                )
                              )}
                            </div>
                          </div>
                        </div>
                      )}
                    </div>
                  );
                })
              )}

              {sending && (
                <div className="flex items-center gap-2 text-xs text-slate-500 dark:text-[#8E95A5]">
                  <Loader2 className="w-3.5 h-3.5 animate-spin" /> Generating &amp; dry-run validating…
                </div>
              )}
            </div>

            <div className="px-4 py-3 border-t border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#111217] space-y-2 shrink-0">
              <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-slate-500 dark:text-[#8E95A5]">
                <div className="flex items-center gap-3">
                  <label
                    className="inline-flex items-center gap-1.5 cursor-pointer select-none"
                    title="Working Draft secrets are strictly redacted before sending to LLM"
                  >
                    <input
                      type="checkbox"
                      checked={includeDraft}
                      onChange={(e) => setIncludeDraft(e.target.checked)}
                    />
                    <ShieldCheck className="w-3 h-3 text-emerald-500" />
                    <span>Draft context (redacted)</span>
                  </label>
                  <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
                    <input
                      type="checkbox"
                      checked={autoFix}
                      onChange={(e) => setAutoFix(e.target.checked)}
                    />
                    <span>Auto-repair JSON</span>
                  </label>
                </div>
                {turns.length > 0 && (
                  <button
                    type="button"
                    onClick={async () => {
                      setTurns([]);
                      try {
                        await apiRequest('/api/v1/copilot/messages', { method: 'DELETE' });
                      } catch {
                      }
                    }}
                    className="inline-flex items-center gap-1 hover:text-rose-500 cursor-pointer"
                  >
                    <Trash2 className="w-3 h-3" /> Clear
                  </button>
                )}
              </div>

              <div className="flex items-end gap-2">
                <textarea
                  rows={2}
                  value={input}
                  onChange={(e) => setInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && !e.shiftKey) {
                      e.preventDefault();
                      void sendMessage();
                    }
                  }}
                  placeholder="Describe the listener, upstream, route, plugin, or ETP you want…"
                  className="flex-1 resize-none rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-3 py-2 text-xs text-[#24292E] dark:text-[#F0F2F5] placeholder:text-slate-400 focus:outline-none focus:border-[var(--velda-accent)]"
                />
                <Button
                  variant="primary"
                  onClick={() => void sendMessage()}
                  disabled={sending || !input.trim() || !settings?.enabled}
                >
                  <Send className="w-3.5 h-3.5" />
                </Button>
              </div>
            </div>
          </>
        ) : (
          <div className="flex-1 overflow-y-auto px-4 py-4 space-y-4">
            <div className="space-y-1.5">
              <div className="text-[11px] font-semibold uppercase tracking-wide text-slate-400 dark:text-[#6E7687]">
                Quick Provider Presets
              </div>
              <div className="flex flex-wrap gap-1.5">
                {PROVIDER_PRESETS.map((p) => (
                  <Button
                    key={p.label}
                    size="sm"
                    variant="secondary"
                    onClick={() => {
                      setProvider(p.provider);
                      setEndpoint(p.endpoint);
                      setModel(p.model);
                      setEnabled(true);
                      setTestResult(null);
                    }}
                  >
                    {p.label}
                  </Button>
                ))}
              </div>
            </div>

            <Field label="Provider Protocol">
              <Select
                value={provider}
                onChange={(e) => setProvider(e.target.value as 'openai' | 'gemini' | 'anthropic')}
              >
                <option value="openai">OpenAI / Compatible (OpenAI, Ollama, vLLM, DeepSeek, Groq)</option>
                <option value="gemini">Google Gemini (generativelanguage API)</option>
                <option value="anthropic">Anthropic Claude (Messages API)</option>
              </Select>
            </Field>

            <Field label="Base Endpoint URL" hint="Supports internal Ollama/vLLM URLs for air-gapped environments">
              <Input
                value={endpoint}
                onChange={(e) => setEndpoint(e.target.value)}
                placeholder="https://api.openai.com/v1"
              />
            </Field>

            <Field label="Model ID">
              <Input value={model} onChange={(e) => setModel(e.target.value)} placeholder="gpt-4o-mini" />
            </Field>

            <Field label="API Key" hint="Encrypted at rest · optional for Ollama · leave •••••••• to keep">
              <Input
                type="password"
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
                placeholder="sk-… or leave blank for local Ollama"
              />
            </Field>

            <div className="grid grid-cols-2 gap-3">
              <Field label="Temperature (0.0 – 2.0)">
                <Input value={temperature} onChange={(e) => setTemperature(e.target.value)} />
              </Field>
              <Field label="Max Tokens (128 – 16384)">
                <Input value={maxTokens} onChange={(e) => setMaxTokens(e.target.value)} />
              </Field>
            </div>

            <label className="inline-flex items-center gap-2 text-xs text-slate-700 dark:text-[#CCCCDC] cursor-pointer select-none">
              <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
              <span>Enable AI Copilot in Console</span>
            </label>

            {testResult && (
              <div
                className={`rounded-md border px-3 py-2 text-xs ${
                  testResult.ok
                    ? 'border-emerald-500/35 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300'
                    : 'border-rose-500/35 bg-rose-500/10 text-rose-700 dark:text-[#FF7383]'
                }`}
              >
                {testResult.text}
              </div>
            )}

            <div className="flex items-center justify-end gap-2 pt-2">
              <Button variant="secondary" onClick={() => void runTest()} disabled={testing}>
                {testing ? 'Testing…' : 'Test Connection'}
              </Button>
              <Button variant="primary" onClick={() => void saveSettings()} disabled={savingSettings}>
                {savingSettings ? 'Saving…' : 'Save Settings'}
              </Button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
