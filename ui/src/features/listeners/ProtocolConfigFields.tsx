import { Check } from 'lucide-react';
import type { AiModel, ETP, LlmUpstream } from '../../api/types';
import { Field, Input, Panel, Select, Switch } from '../../components/ui';
import {
  formatBytes,
  formatDurationMs,
  formatDurationSecs,
  type AiForm,
  type AltSvcForm,
  type AppProto,
  type GrpcForm,
  type Http1Form,
  type Http2Form,
  type Http3Form,
  type ListenerFormState,
  type TcpForm,
} from './schema';

const ALLOWED_QUOTA_ETP_KINDS = new Set([
  'valkey',
  'redis',
  'dragonfly',
  'aws_elasticache',
  'gcp_memorystore',
  'upstash',
  'postgres',
  'mysql',
]);

function NumInput({
  value,
  min = 1,
  max,
  disabled,
  onChange,
}: {
  value: number;
  min?: number;
  max?: number;
  disabled?: boolean;
  onChange: (n: number) => void;
}) {
  return (
    <Input
      type="number"
      className="mono"
      min={min}
      max={max}
      disabled={disabled}
      value={Number.isFinite(value) ? value : 0}
      onChange={(e) => onChange(e.target.value === '' ? 0 : Number(e.target.value))}
    />
  );
}

function AltSvcEditor({
  scope,
  value,
  disabled,
  onChange,
}: {
  scope: string;
  value: AltSvcForm;
  disabled?: boolean;
  onChange: (next: AltSvcForm) => void;
}) {
  return (
    <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] p-3 mt-4 space-y-2.5">
      <div className="flex items-center justify-between gap-2">
        <div>
          <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
            HTTP/3 Alt-Svc Advertisement ({scope})
          </div>
          <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
            Advertise an HTTP/3 QUIC port via the <code className="mono">Alt-Svc</code> header
          </div>
        </div>
        <Switch
          checked={value.enabled}
          disabled={disabled}
          onChange={(enabled) => onChange({ ...value, enabled })}
          label="Enable Alt-Svc"
        />
      </div>
      {value.enabled && (
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 pt-1">
          <Field label="Alt-Svc Port" hint="1–65535" required>
            <NumInput
              value={value.port}
              min={1}
              max={65535}
              disabled={disabled}
              onChange={(port) => onChange({ ...value, port })}
            />
          </Field>
          <Field label="Max Age" hint={formatDurationSecs(value.max_age)} required>
            <NumInput
              value={value.max_age}
              disabled={disabled}
              onChange={(max_age) => onChange({ ...value, max_age })}
            />
          </Field>
          <div className="flex items-end pb-1.5">
            <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
              <Switch
                checked={value.persist}
                disabled={disabled}
                onChange={(persist) => onChange({ ...value, persist })}
                label="Persist Alt-Svc"
              />
              <span>Persist (persist=1)</span>
            </label>
          </div>
        </div>
      )}
    </div>
  );
}

function Http1Section({
  value,
  disabled,
  onChange,
}: {
  value: Http1Form;
  disabled?: boolean;
  onChange: (next: Http1Form) => void;
}) {
  return (
    <Panel
      title="Protocol Config · HTTP/1.1"
      subtitle="All HTTP/1.1 connection limits, timeouts, and buffer capacities are explicitly declared (> 0)."
    >
      <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-3">
        <Field label="Max Body Size" hint={formatBytes(value.max_body_size)} required>
          <NumInput
            value={value.max_body_size}
            disabled={disabled}
            onChange={(max_body_size) => onChange({ ...value, max_body_size })}
          />
        </Field>
        <Field label="Max Header Size" hint={formatBytes(value.max_header_size)} required>
          <NumInput
            value={value.max_header_size}
            disabled={disabled}
            onChange={(max_header_size) => onChange({ ...value, max_header_size })}
          />
        </Field>
        <Field label="Idle Timeout" hint={formatDurationMs(value.idle_timeout_ms)} required>
          <NumInput
            value={value.idle_timeout_ms}
            disabled={disabled}
            onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })}
          />
        </Field>
        <Field
          label="Header Read Timeout"
          hint={formatDurationMs(value.header_read_timeout_ms)}
          required
        >
          <NumInput
            value={value.header_read_timeout_ms}
            disabled={disabled}
            onChange={(header_read_timeout_ms) => onChange({ ...value, header_read_timeout_ms })}
          />
        </Field>
        <Field label="Max Keepalive Reqs" hint="per conn" required>
          <NumInput
            value={value.max_keepalive_requests}
            disabled={disabled}
            onChange={(max_keepalive_requests) => onChange({ ...value, max_keepalive_requests })}
          />
        </Field>
        <Field
          label="Client Body Buffer"
          hint={formatBytes(value.client_body_buffer_size)}
          required
        >
          <NumInput
            value={value.client_body_buffer_size}
            disabled={disabled}
            onChange={(client_body_buffer_size) => onChange({ ...value, client_body_buffer_size })}
          />
        </Field>
        <Field
          label="Initial Buffer Cap"
          hint={formatBytes(value.initial_buffer_capacity)}
          required
        >
          <NumInput
            value={value.initial_buffer_capacity}
            disabled={disabled}
            onChange={(initial_buffer_capacity) => onChange({ ...value, initial_buffer_capacity })}
          />
        </Field>
        <Field label="Shrink Threshold" hint={formatBytes(value.shrink_threshold)} required>
          <NumInput
            value={value.shrink_threshold}
            disabled={disabled}
            onChange={(shrink_threshold) => onChange({ ...value, shrink_threshold })}
          />
        </Field>
      </div>
      <AltSvcEditor
        scope="HTTP/1.1"
        value={value.alt_svc}
        disabled={disabled}
        onChange={(alt_svc) => onChange({ ...value, alt_svc })}
      />
    </Panel>
  );
}

function Http2Section({
  value,
  disabled,
  onChange,
}: {
  value: Http2Form;
  disabled?: boolean;
  onChange: (next: Http2Form) => void;
}) {
  return (
    <Panel
      title="Protocol Config · HTTP/2"
      subtitle="Explicit RFC 9113 framing, flow-control windows, rapid-reset guards (CVE-2023-44487), and connection limits."
      actions={
        <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
          <Switch
            checked={value.enable_push}
            disabled={disabled}
            onChange={(enable_push) => onChange({ ...value, enable_push })}
            label="Enable HTTP/2 Server Push"
          />
          <span>Server Push</span>
        </label>
      }
    >
      <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3">
        <Field label="Max Body Size" hint={formatBytes(value.max_body_size)} required>
          <NumInput
            value={value.max_body_size}
            disabled={disabled}
            onChange={(max_body_size) => onChange({ ...value, max_body_size })}
          />
        </Field>
        <Field label="Max Header Size" hint={formatBytes(value.max_header_size)} required>
          <NumInput
            value={value.max_header_size}
            disabled={disabled}
            onChange={(max_header_size) => onChange({ ...value, max_header_size })}
          />
        </Field>
        <Field label="Idle Timeout" hint={formatDurationMs(value.idle_timeout_ms)} required>
          <NumInput
            value={value.idle_timeout_ms}
            disabled={disabled}
            onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })}
          />
        </Field>
        <Field label="Max Concurrent Streams" hint="streams" required>
          <NumInput
            value={value.max_concurrent_streams}
            disabled={disabled}
            onChange={(max_concurrent_streams) => onChange({ ...value, max_concurrent_streams })}
          />
        </Field>
        <Field
          label="Conn Window Size"
          hint={`${formatBytes(value.initial_connection_window_size)} (>= 65535)`}
          required
        >
          <NumInput
            value={value.initial_connection_window_size}
            min={65535}
            disabled={disabled}
            onChange={(initial_connection_window_size) =>
              onChange({ ...value, initial_connection_window_size })
            }
          />
        </Field>
        <Field
          label="Stream Window Size"
          hint={`${formatBytes(value.initial_stream_window_size)} (>= 65535)`}
          required
        >
          <NumInput
            value={value.initial_stream_window_size}
            min={65535}
            disabled={disabled}
            onChange={(initial_stream_window_size) =>
              onChange({ ...value, initial_stream_window_size })
            }
          />
        </Field>
        <Field label="Max Frame Size" hint={formatBytes(value.max_frame_size)} required>
          <NumInput
            value={value.max_frame_size}
            min={16384}
            max={16777215}
            disabled={disabled}
            onChange={(max_frame_size) => onChange({ ...value, max_frame_size })}
          />
        </Field>
        <Field label="Max Send Buffer" hint={formatBytes(value.max_send_buffer_size)} required>
          <NumInput
            value={value.max_send_buffer_size}
            disabled={disabled}
            onChange={(max_send_buffer_size) => onChange({ ...value, max_send_buffer_size })}
          />
        </Field>
        <Field label="Max Consecutive Resets" hint="CVE-2023-44487" required>
          <NumInput
            value={value.max_consecutive_resets}
            disabled={disabled}
            onChange={(max_consecutive_resets) => onChange({ ...value, max_consecutive_resets })}
          />
        </Field>
        <Field label="Pending Control Frames" hint="frames" required>
          <NumInput
            value={value.max_pending_control_frames}
            disabled={disabled}
            onChange={(max_pending_control_frames) =>
              onChange({ ...value, max_pending_control_frames })
            }
          />
        </Field>
        <Field label="Continuation Frames" hint="frames" required>
          <NumInput
            value={value.max_continuation_frames}
            disabled={disabled}
            onChange={(max_continuation_frames) => onChange({ ...value, max_continuation_frames })}
          />
        </Field>
        <Field label="Max Reqs / Connection" hint="requests" required>
          <NumInput
            value={value.max_requests_per_connection}
            disabled={disabled}
            onChange={(max_requests_per_connection) =>
              onChange({ ...value, max_requests_per_connection })
            }
          />
        </Field>
        <Field
          label="Max Conn Duration"
          hint={formatDurationSecs(value.max_connection_duration_secs)}
          required
        >
          <NumInput
            value={value.max_connection_duration_secs}
            disabled={disabled}
            onChange={(max_connection_duration_secs) =>
              onChange({ ...value, max_connection_duration_secs })
            }
          />
        </Field>
      </div>
      <AltSvcEditor
        scope="HTTP/2"
        value={value.alt_svc}
        disabled={disabled}
        onChange={(alt_svc) => onChange({ ...value, alt_svc })}
      />
    </Panel>
  );
}

function Http3Section({
  value,
  disabled,
  onChange,
}: {
  value: Http3Form;
  disabled?: boolean;
  onChange: (next: Http3Form) => void;
}) {
  return (
    <Panel
      title="Protocol Config · HTTP/3 (QUIC)"
      subtitle="Explicit RFC 9114 QUIC stream concurrency, QPACK dynamic table, and timeout limits."
    >
      <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3">
        <Field label="Max Body Size" hint={formatBytes(value.max_body_size)} required>
          <NumInput
            value={value.max_body_size}
            disabled={disabled}
            onChange={(max_body_size) => onChange({ ...value, max_body_size })}
          />
        </Field>
        <Field label="Max Header Size" hint={formatBytes(value.max_header_size)} required>
          <NumInput
            value={value.max_header_size}
            disabled={disabled}
            onChange={(max_header_size) => onChange({ ...value, max_header_size })}
          />
        </Field>
        <Field label="Idle Timeout" hint={formatDurationMs(value.idle_timeout_ms)} required>
          <NumInput
            value={value.idle_timeout_ms}
            disabled={disabled}
            onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })}
          />
        </Field>
        <Field label="Max Bi-Di Streams" hint="streams" required>
          <NumInput
            value={value.max_concurrent_streams}
            disabled={disabled}
            onChange={(max_concurrent_streams) => onChange({ ...value, max_concurrent_streams })}
          />
        </Field>
        <Field label="Max Uni Streams" hint="streams" required>
          <NumInput
            value={value.max_concurrent_uni_streams}
            disabled={disabled}
            onChange={(max_concurrent_uni_streams) =>
              onChange({ ...value, max_concurrent_uni_streams })
            }
          />
        </Field>
        <Field
          label="QPACK Table Capacity"
          hint={formatBytes(value.max_qpack_table_capacity)}
          required
        >
          <NumInput
            value={value.max_qpack_table_capacity}
            disabled={disabled}
            onChange={(max_qpack_table_capacity) =>
              onChange({ ...value, max_qpack_table_capacity })
            }
          />
        </Field>
      </div>
    </Panel>
  );
}

function GrpcSection({
  value,
  disabled,
  onChange,
}: {
  value: GrpcForm;
  disabled?: boolean;
  onChange: (next: GrpcForm) => void;
}) {
  return (
    <Panel
      title="Protocol Config · gRPC"
      subtitle="Explicit gRPC message size, stream concurrency, keepalive ping, and call deadline limits."
    >
      <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3">
        <Field label="Max Message Size" hint={formatBytes(value.max_message_size)} required>
          <NumInput
            value={value.max_message_size}
            disabled={disabled}
            onChange={(max_message_size) => onChange({ ...value, max_message_size })}
          />
        </Field>
        <Field label="Max Header Size" hint={formatBytes(value.max_header_size)} required>
          <NumInput
            value={value.max_header_size}
            disabled={disabled}
            onChange={(max_header_size) => onChange({ ...value, max_header_size })}
          />
        </Field>
        <Field label="Idle Timeout" hint={formatDurationMs(value.idle_timeout_ms)} required>
          <NumInput
            value={value.idle_timeout_ms}
            disabled={disabled}
            onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })}
          />
        </Field>
        <Field label="Max Concurrent Streams" hint="streams" required>
          <NumInput
            value={value.max_concurrent_streams}
            disabled={disabled}
            onChange={(max_concurrent_streams) => onChange({ ...value, max_concurrent_streams })}
          />
        </Field>
        <Field
          label="Keepalive Ping Interval"
          hint={formatDurationMs(value.keepalive_ping_interval_ms)}
          required
        >
          <NumInput
            value={value.keepalive_ping_interval_ms}
            disabled={disabled}
            onChange={(keepalive_ping_interval_ms) =>
              onChange({ ...value, keepalive_ping_interval_ms })
            }
          />
        </Field>
        <Field
          label="Keepalive Ping Timeout"
          hint={formatDurationMs(value.keepalive_ping_timeout_ms)}
          required
        >
          <NumInput
            value={value.keepalive_ping_timeout_ms}
            disabled={disabled}
            onChange={(keepalive_ping_timeout_ms) =>
              onChange({ ...value, keepalive_ping_timeout_ms })
            }
          />
        </Field>
        <Field
          label="Max Call Duration"
          hint={formatDurationMs(value.max_call_duration_ms)}
          required
        >
          <NumInput
            value={value.max_call_duration_ms}
            disabled={disabled}
            onChange={(max_call_duration_ms) => onChange({ ...value, max_call_duration_ms })}
          />
        </Field>
      </div>
    </Panel>
  );
}

function TcpSection({
  value,
  disabled,
  onChange,
}: {
  value: TcpForm;
  disabled?: boolean;
  onChange: (next: TcpForm) => void;
}) {
  return (
    <Panel
      title="Protocol Config · L4 TCP"
      subtitle="Explicit L4 TCP tunnel copy buffer size and idle session timeout."
    >
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <Field label="Copy Buffer Size" hint={formatBytes(value.copy_buffer_size)} required>
          <NumInput
            value={value.copy_buffer_size}
            disabled={disabled}
            onChange={(copy_buffer_size) => onChange({ ...value, copy_buffer_size })}
          />
        </Field>
        <Field label="Idle Timeout" hint={formatDurationMs(value.idle_timeout_ms)} required>
          <NumInput
            value={value.idle_timeout_ms}
            disabled={disabled}
            onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })}
          />
        </Field>
      </div>
    </Panel>
  );
}

function AiSection({
  value,
  etps,
  aiModels,
  llmUpstreams,
  disabled,
  onChange,
}: {
  value: AiForm;
  etps: ETP[];
  aiModels: AiModel[];
  llmUpstreams: LlmUpstream[];
  disabled?: boolean;
  onChange: (next: AiForm) => void;
}) {
  const quotaEtps = etps.filter((e) => e.enabled && ALLOWED_QUOTA_ETP_KINDS.has(e.kind));
  const enabledModels = aiModels.filter((m) => m.enabled);

  const toggleModel = (modelId: string) => {
    const exists = value.model_ids.includes(modelId);
    onChange({
      ...value,
      model_ids: exists
        ? value.model_ids.filter((id) => id !== modelId)
        : [...value.model_ids, modelId],
    });
  };

  const selectedWireDupes = (() => {
    const seen = new Map<string, string>();
    const dupes: string[] = [];
    for (const id of value.model_ids) {
      const m = enabledModels.find((x) => x.id === id);
      if (!m) continue;
      if (seen.has(m.model_name)) {
        dupes.push(m.model_name);
      } else {
        seen.set(m.model_name, id);
      }
    }
    return dupes;
  })();

  return (
    <Panel
      title="Protocol Config · AI Gateway (OpenAI Wire)"
      subtitle="Dedicated streaming-only AI Gateway listener. Select AI Models to expose on this port with mandatory ETP quota storage (fail-closed)."
    >
      <div className="space-y-4">
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
          <Field label="Quota Storage ETP" hint="mandatory KV / SQL ETP" required>
            <Select
              value={value.quota_etp_id}
              disabled={disabled}
              onChange={(e) => onChange({ ...value, quota_etp_id: e.target.value })}
            >
              <option value="">Select storage ETP…</option>
              {quotaEtps.map((e) => (
                <option key={e.id} value={e.id}>
                  {e.id} ({e.kind})
                </option>
              ))}
              {value.quota_etp_id && !quotaEtps.some((e) => e.id === value.quota_etp_id) && (
                <option value={value.quota_etp_id}>{value.quota_etp_id} (saved)</option>
              )}
            </Select>
          </Field>
          <Field label="Max Request Body" hint={`${formatBytes(value.max_body_bytes)} (≤ 16 MiB)`} required>
            <NumInput
              value={value.max_body_bytes}
              min={1024}
              max={16 * 1024 * 1024}
              disabled={disabled}
              onChange={(max_body_bytes) => onChange({ ...value, max_body_bytes })}
            />
          </Field>
          <Field label="Idle Timeout" hint={formatDurationMs(value.idle_timeout_ms)} required>
            <NumInput
              value={value.idle_timeout_ms}
              min={1000}
              disabled={disabled}
              onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })}
            />
          </Field>
        </div>

        <div className="space-y-2 pt-2 border-t border-slate-100 dark:border-[#242830]">
          <div>
            <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
              Exposed AI Models ({value.model_ids.length} selected)
            </div>
            <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
              Select configured Models from AI Gateway → Models. Wire model_name must be unique within this listener.
            </div>
          </div>

          {selectedWireDupes.length > 0 && (
            <div className="rounded-md border border-red-400/50 bg-red-500/10 px-3 py-2 text-xs text-red-600 dark:text-red-400">
              Duplicate wire model_name on this listener: {selectedWireDupes.join(', ')}
            </div>
          )}

          {enabledModels.length === 0 ? (
            <div className="rounded-md border border-dashed border-[#DCE1E7] dark:border-[#2C3235] px-3 py-4 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
              No enabled AI Models configured yet. Create models under AI Gateway → Models first.
            </div>
          ) : (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              {enabledModels.map((m) => {
                const checked = value.model_ids.includes(m.id);
                return (
                  <button
                    key={m.id}
                    type="button"
                    disabled={disabled}
                    onClick={() => toggleModel(m.id)}
                    className={`flex items-center justify-between gap-2 rounded-md border px-3 py-2 text-left transition-colors cursor-pointer ${
                      checked
                        ? 'border-[var(--velda-accent)] bg-[var(--velda-accent)]/10 dark:bg-[var(--velda-accent-dark)]/20'
                        : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#101217] hover:bg-slate-50 dark:hover:bg-[#171A21]'
                    }`}
                  >
                    <div className="min-w-0">
                      <div className="mono text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                        {m.id}
                      </div>
                      <div className="mono text-[11px] text-slate-500 dark:text-[#8E95A5] truncate">
                        {m.model_name} → {m.llm_upstream_id}
                      </div>
                    </div>
                    <div
                      className={`w-4 h-4 rounded flex items-center justify-center shrink-0 border ${
                        checked
                          ? 'bg-[var(--velda-accent)] border-[var(--velda-accent)] text-white'
                          : 'border-slate-300 dark:border-[#3A4150]'
                      }`}
                    >
                      {checked && <Check className="w-3 h-3" />}
                    </div>
                  </button>
                );
              })}
            </div>
          )}
        </div>

        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] p-3 space-y-3">
          <div className="flex items-center justify-between gap-2">
            <div>
              <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                L1 Prompt Guardrail (Wire-Speed SIMD / DFA)
              </div>
              <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                Zero-IO in-memory protection against secret leaks, PII, prompt injection, and forbidden phrases on input and SSE output streams.
              </div>
            </div>
            <Switch
              checked={value.guardrail.enabled}
              disabled={disabled}
              onChange={(enabled) =>
                onChange({ ...value, guardrail: { ...value.guardrail, enabled } })
              }
              label="Enable L1 Guardrail"
            />
          </div>

          {value.guardrail.enabled && (
            <div className="space-y-3 pt-1">
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <Field label="Input Policy Action" hint="prompt injection always blocks">
                  <Select
                    value={value.guardrail.action}
                    disabled={disabled}
                    onChange={(e) =>
                      onChange({
                        ...value,
                        guardrail: {
                          ...value.guardrail,
                          action: e.target.value === 'redact' ? 'redact' : 'block',
                        },
                      })
                    }
                  >
                    <option value="block">Block (HTTP 400 guardrail_blocked)</option>
                    <option value="redact">Redact (mask secrets/PII with [REDACTED])</option>
                  </Select>
                </Field>
                <div className="flex items-end pb-1.5">
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={value.guardrail.scan_output}
                      disabled={disabled}
                      onChange={(scan_output) =>
                        onChange({ ...value, guardrail: { ...value.guardrail, scan_output } })
                      }
                      label="Scan SSE Output"
                    />
                    <span>Scan SSE output chunks &amp; cancel GPU on leak</span>
                  </label>
                </div>
              </div>

              <div className="flex flex-wrap gap-4 text-xs text-[#24292E] dark:text-[#CCCCDC]">
                <label className="inline-flex items-center gap-1.5 cursor-pointer">
                  <input
                    type="checkbox"
                    disabled={disabled}
                    checked={value.guardrail.detect_secrets}
                    onChange={(e) =>
                      onChange({
                        ...value,
                        guardrail: { ...value.guardrail, detect_secrets: e.target.checked },
                      })
                    }
                  />
                  <span>Secrets (API Keys, AWS, GitHub, JWT, PEM)</span>
                </label>
                <label className="inline-flex items-center gap-1.5 cursor-pointer">
                  <input
                    type="checkbox"
                    disabled={disabled}
                    checked={value.guardrail.detect_pii}
                    onChange={(e) =>
                      onChange({
                        ...value,
                        guardrail: { ...value.guardrail, detect_pii: e.target.checked },
                      })
                    }
                  />
                  <span>PII (Luhn Credit Cards, SSN, Emails)</span>
                </label>
                <label className="inline-flex items-center gap-1.5 cursor-pointer">
                  <input
                    type="checkbox"
                    disabled={disabled}
                    checked={value.guardrail.detect_prompt_injection}
                    onChange={(e) =>
                      onChange({
                        ...value,
                        guardrail: {
                          ...value.guardrail,
                          detect_prompt_injection: e.target.checked,
                        },
                      })
                    }
                  />
                  <span>Prompt Injection Signatures</span>
                </label>
              </div>

              <Field label="Custom Blocked Terms" hint="one phrase per line, ASCII case-insensitive (≤ 256)">
                <textarea
                  rows={3}
                  disabled={disabled}
                  placeholder={'Project-Orion\ninternal-secret-codename'}
                  value={value.guardrail.blocked_terms.join('\n')}
                  onChange={(e) =>
                    onChange({
                      ...value,
                      guardrail: {
                        ...value.guardrail,
                        blocked_terms: e.target.value.split('\n'),
                      },
                    })
                  }
                  className="w-full rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#111217] px-2.5 py-1.5 text-xs mono text-[#24292E] dark:text-[#E6E9F0] focus:outline-none focus:ring-1 focus:ring-blue-500"
                />
              </Field>
            </div>
          )}
        </div>

        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] p-3 space-y-3">
          <div className="flex items-center justify-between gap-2">
            <div>
              <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                2-Tier Prompt &amp; Semantic Cache (L1 RAM Arena + L2 Vector ETP)
              </div>
              <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                Tenant-, model-, temperature-, and context-isolated SSE cache. L1 serves exact/normalized hits from RAM (&lt;1 µs); L2 matches semantically via Embedding LLM Upstream + Storage ETP.
              </div>
            </div>
            <Switch
              checked={value.cache.enabled}
              disabled={disabled}
              onChange={(enabled) => onChange({ ...value, cache: { ...value.cache, enabled } })}
              label="Enable AI Cache"
            />
          </div>

          {value.cache.enabled && (
            <div className="space-y-3 pt-1">
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                <Field label="L1 RAM Budget" hint={formatBytes(value.cache.l1_max_bytes)}>
                  <NumInput
                    value={value.cache.l1_max_bytes}
                    min={1024 * 1024}
                    max={1024 * 1024 * 1024}
                    disabled={disabled}
                    onChange={(l1_max_bytes) =>
                      onChange({ ...value, cache: { ...value.cache, l1_max_bytes } })
                    }
                  />
                </Field>
                <Field label="Cache TTL" hint={formatDurationSecs(value.cache.ttl_secs)}>
                  <NumInput
                    value={value.cache.ttl_secs}
                    min={1}
                    max={86400}
                    disabled={disabled}
                    onChange={(ttl_secs) =>
                      onChange({ ...value, cache: { ...value.cache, ttl_secs } })
                    }
                  />
                </Field>
                <div className="flex items-end pb-1.5">
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={value.cache.semantic_enabled}
                      disabled={disabled}
                      onChange={(semantic_enabled) =>
                        onChange({ ...value, cache: { ...value.cache, semantic_enabled } })
                      }
                      label="Enable L2 Semantic Vector"
                    />
                    <span>Enable L2 Semantic Vector</span>
                  </label>
                </div>
              </div>

              {value.cache.semantic_enabled && (
                <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-3 pt-1">
                  <Field label="Embedding Upstream" required>
                    <Select
                      value={value.cache.embedding_upstream_id}
                      disabled={disabled}
                      onChange={(e) =>
                        onChange({
                          ...value,
                          cache: { ...value.cache, embedding_upstream_id: e.target.value },
                        })
                      }
                    >
                      <option value="">Select LLM Upstream…</option>
                      {llmUpstreams.map((u) => (
                        <option key={u.id} value={u.id}>
                          {u.id} ({u.transport})
                        </option>
                      ))}
                    </Select>
                  </Field>
                  <Field label="Embedding Model" required>
                    <Input
                      className="mono"
                      disabled={disabled}
                      placeholder="all-minilm"
                      value={value.cache.embedding_model}
                      onChange={(e) =>
                        onChange({
                          ...value,
                          cache: { ...value.cache, embedding_model: e.target.value },
                        })
                      }
                    />
                  </Field>
                  <Field label="Vector ETP" hint="default: quota ETP">
                    <Select
                      value={value.cache.vector_etp_id}
                      disabled={disabled}
                      onChange={(e) =>
                        onChange({
                          ...value,
                          cache: { ...value.cache, vector_etp_id: e.target.value },
                        })
                      }
                    >
                      <option value="">Reuse Quota ETP</option>
                      {quotaEtps.map((e) => (
                        <option key={e.id} value={e.id}>
                          {e.id} ({e.kind})
                        </option>
                      ))}
                    </Select>
                  </Field>
                  <Field label="Cosine Threshold" hint="0.80 – 0.9999">
                    <Input
                      type="number"
                      step="0.01"
                      min={0.8}
                      max={0.9999}
                      className="mono"
                      disabled={disabled}
                      value={value.cache.similarity_threshold}
                      onChange={(e) =>
                        onChange({
                          ...value,
                          cache: {
                            ...value.cache,
                            similarity_threshold: Number(e.target.value) || 0.92,
                          },
                        })
                      }
                    />
                  </Field>
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </Panel>
  );
}

export function ProtocolConfigFields({
  protocol,
  form,
  etps = [],
  aiModels = [],
  llmUpstreams = [],
  disabled,
  onChange,
}: {
  protocol: AppProto;
  form: ListenerFormState;
  etps?: ETP[];
  aiModels?: AiModel[];
  llmUpstreams?: LlmUpstream[];
  disabled?: boolean;
  onChange: (patch: Partial<ListenerFormState>) => void;
}) {
  return (
    <>
      {protocol === 'http' && (
        <>
          <Http1Section
            value={form.http1}
            disabled={disabled}
            onChange={(http1) => onChange({ http1 })}
          />
          <Http2Section
            value={form.http2}
            disabled={disabled}
            onChange={(http2) => onChange({ http2 })}
          />
        </>
      )}
      {protocol === 'http3' && (
        <Http3Section
          value={form.http3}
          disabled={disabled}
          onChange={(http3) => onChange({ http3 })}
        />
      )}
      {(protocol === 'grpc_h2' || protocol === 'grpc_h3') && (
        <GrpcSection
          value={form.grpc}
          disabled={disabled}
          onChange={(grpc) => onChange({ grpc })}
        />
      )}
      {(protocol === 'tcp' || protocol === 'etp') && (
        <TcpSection
          value={form.tcp}
          disabled={disabled}
          onChange={(tcp) => onChange({ tcp })}
        />
      )}
      {protocol === 'ai' && (
        <AiSection
          value={form.ai}
          etps={etps}
          aiModels={aiModels}
          llmUpstreams={llmUpstreams}
          disabled={disabled}
          onChange={(ai) => onChange({ ai })}
        />
      )}
    </>
  );
}
