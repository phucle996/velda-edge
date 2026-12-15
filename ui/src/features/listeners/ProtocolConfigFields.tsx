import { Plus, Trash2 } from 'lucide-react';
import type { ETP, LlmUpstream } from '../../api/types';
import { Button, Field, Input, Panel, Select, Switch } from '../../components/ui';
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
  type RawForm,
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

function RawSection({
  value,
  disabled,
  onChange,
}: {
  value: RawForm;
  disabled?: boolean;
  onChange: (next: RawForm) => void;
}) {
  return (
    <Panel
      title="Protocol Config · Raw L4"
      subtitle="Explicit L4 tunnel copy buffer size and idle session timeout."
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
  llmUpstreams,
  disabled,
  onChange,
}: {
  value: AiForm;
  etps: ETP[];
  llmUpstreams: LlmUpstream[];
  disabled?: boolean;
  onChange: (next: AiForm) => void;
}) {
  const quotaEtps = etps.filter((e) => e.enabled && ALLOWED_QUOTA_ETP_KINDS.has(e.kind));

  const addMapping = (model = '', llm_upstream_id = llmUpstreams[0]?.id ?? '') => {
    onChange({
      ...value,
      model_mappings: [...value.model_mappings, { model, llm_upstream_id }],
    });
  };

  const updateMapping = (idx: number, patch: Partial<{ model: string; llm_upstream_id: string }>) => {
    onChange({
      ...value,
      model_mappings: value.model_mappings.map((m, i) => (i === idx ? { ...m, ...patch } : m)),
    });
  };

  const removeMapping = (idx: number) => {
    onChange({
      ...value,
      model_mappings: value.model_mappings.filter((_, i) => i !== idx),
    });
  };

  return (
    <Panel
      title="Protocol Config · AI Gateway (OpenAI Wire)"
      subtitle="Dedicated streaming-only AI Gateway listener. Bypasses HTTP Router; routes exact model names to LLM Upstreams with mandatory ETP quota storage (fail-closed)."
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
          <div className="flex items-center justify-between gap-2">
            <div>
              <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                Explicit Model Mappings
              </div>
              <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                Exact OpenAI model name → LLM Upstream (no aliases, no cross-model fallback). Empty serves nothing (404).
              </div>
            </div>
            <Button
              type="button"
              size="sm"
              variant="secondary"
              disabled={disabled}
              onClick={() => addMapping()}
            >
              <Plus className="w-3.5 h-3.5" /> Add Model Mapping
            </Button>
          </div>

          {value.model_mappings.length === 0 ? (
            <div className="rounded-md border border-dashed border-[#DCE1E7] dark:border-[#2C3235] px-3 py-4 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
              No models mapped — this AI listener will return 404 model_not_found for all models until mapped.
            </div>
          ) : (
            <div className="space-y-2">
              {value.model_mappings.map((m, idx) => {
                const selectedUps = llmUpstreams.find((u) => u.id === m.llm_upstream_id);
                return (
                  <div
                    key={idx}
                    className="grid grid-cols-1 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] gap-2 items-center"
                  >
                    <Input
                      className="mono"
                      disabled={disabled}
                      placeholder="llama-3.3-70b-instruct"
                      value={m.model}
                      list={`ai-models-${idx}`}
                      onChange={(e) => updateMapping(idx, { model: e.target.value })}
                    />
                    {selectedUps && selectedUps.models.length > 0 && (
                      <datalist id={`ai-models-${idx}`}>
                        {selectedUps.models.map((mn) => (
                          <option key={mn} value={mn} />
                        ))}
                      </datalist>
                    )}
                    <Select
                      disabled={disabled}
                      value={m.llm_upstream_id}
                      onChange={(e) => {
                        const nextUid = e.target.value;
                        const nextU = llmUpstreams.find((u) => u.id === nextUid);
                        updateMapping(idx, {
                          llm_upstream_id: nextUid,
                          ...(!m.model && nextU?.models?.[0] ? { model: nextU.models[0] } : {}),
                        });
                      }}
                    >
                      <option value="">Select LLM Upstream…</option>
                      {llmUpstreams.map((u) => (
                        <option key={u.id} value={u.id}>
                          {u.id} ({u.models.length > 0 ? u.models.join(', ') : u.transport})
                        </option>
                      ))}
                      {m.llm_upstream_id && !llmUpstreams.some((u) => u.id === m.llm_upstream_id) && (
                        <option value={m.llm_upstream_id}>{m.llm_upstream_id} (saved)</option>
                      )}
                    </Select>
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      disabled={disabled}
                      onClick={() => removeMapping(idx)}
                      aria-label="Remove mapping"
                    >
                      <Trash2 className="w-3.5 h-3.5 text-red-500" />
                    </Button>
                  </div>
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
  llmUpstreams = [],
  disabled,
  onChange,
}: {
  protocol: AppProto;
  form: ListenerFormState;
  etps?: ETP[];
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
      {(protocol === 'grpc' || protocol === 'grpc_h3') && (
        <GrpcSection
          value={form.grpc}
          disabled={disabled}
          onChange={(grpc) => onChange({ grpc })}
        />
      )}
      {(protocol === 'tcp' || protocol === 'udp' || protocol === 'etp') && (
        <RawSection
          value={form.raw}
          disabled={disabled}
          onChange={(raw) => onChange({ raw })}
        />
      )}
      {(protocol === 'ai' || protocol === 'ai_h3') && (
        <AiSection
          value={form.ai}
          etps={etps}
          llmUpstreams={llmUpstreams}
          disabled={disabled}
          onChange={(ai) => onChange({ ai })}
        />
      )}
    </>
  );
}
