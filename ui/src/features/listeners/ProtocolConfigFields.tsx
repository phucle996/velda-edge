import type { ReactNode } from 'react';
import { Badge, Field, Input, Switch } from '../../components/ui';
import type {
  AltSvcForm,
  AppProto,
  GrpcForm,
  Http1Form,
  Http2Form,
  Http3Form,
  ListenerFormState,
  RawForm,
} from './schema';

export function SectionCard({
  title,
  badge,
  description,
  children,
}: {
  title: string;
  badge?: string;
  description?: string;
  children: ReactNode;
}) {
  return (
    <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#111217]/60 p-3.5 space-y-3">
      <div className="flex items-start justify-between gap-2 border-b border-[#DCE1E7]/70 dark:border-[#2C3235] pb-2">
        <div>
          <h3 className="text-[12.5px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">{title}</h3>
          {description && (
            <p className="text-[11px] text-slate-500 dark:text-[#8E95A5] mt-0.5">{description}</p>
          )}
        </div>
        {badge && <Badge tone="amber">{badge}</Badge>}
      </div>
      {children}
    </div>
  );
}

function NumInput({
  value,
  min = 1,
  max,
  onChange,
}: {
  value: number;
  min?: number;
  max?: number;
  onChange: (n: number) => void;
}) {
  return (
    <Input
      type="number"
      className="mono"
      min={min}
      max={max}
      value={Number.isFinite(value) ? value : 0}
      onChange={(e) => onChange(e.target.value === '' ? 0 : Number(e.target.value))}
    />
  );
}

function AltSvcEditor({
  value,
  onChange,
}: {
  value: AltSvcForm;
  onChange: (next: AltSvcForm) => void;
}) {
  return (
    <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-2.5 space-y-2.5">
      <div className="flex items-center justify-between">
        <div>
          <div className="text-xs font-medium text-[#24292E] dark:text-[#CCCCDC]">
            HTTP/3 Alt-Svc Advertisement
          </div>
          <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
            Advertise an HTTP/3 QUIC port via the <code className="mono">Alt-Svc</code> header
          </div>
        </div>
        <Switch
          checked={value.enabled}
          onChange={(enabled) => onChange({ ...value, enabled })}
          label="Enable Alt-Svc"
        />
      </div>
      {value.enabled && (
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5 pt-1">
          <Field label="Alt-Svc Port" hint="1–65535" required>
            <NumInput
              value={value.port}
              min={1}
              max={65535}
              onChange={(port) => onChange({ ...value, port })}
            />
          </Field>
          <Field label="Max Age" hint="secs" required>
            <NumInput value={value.max_age} onChange={(max_age) => onChange({ ...value, max_age })} />
          </Field>
          <div className="flex items-end pb-1.5">
            <label className="flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC]">
              <Switch
                checked={value.persist}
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
  onChange,
}: {
  value: Http1Form;
  onChange: (next: Http1Form) => void;
}) {
  return (
    <SectionCard
      title="Protocol Config · HTTP/1.1"
      badge="REQUIRED"
      description="All HTTP/1.1 connection limits, timeouts, and buffer capacities must be explicitly declared (> 0)."
    >
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <Field label="Max Body Size" hint="bytes" required>
          <NumInput value={value.max_body_size} onChange={(max_body_size) => onChange({ ...value, max_body_size })} />
        </Field>
        <Field label="Max Header Size" hint="bytes" required>
          <NumInput value={value.max_header_size} onChange={(max_header_size) => onChange({ ...value, max_header_size })} />
        </Field>
        <Field label="Idle Timeout" hint="ms" required>
          <NumInput value={value.idle_timeout_ms} onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })} />
        </Field>
        <Field label="Header Read Timeout" hint="ms" required>
          <NumInput
            value={value.header_read_timeout_ms}
            onChange={(header_read_timeout_ms) => onChange({ ...value, header_read_timeout_ms })}
          />
        </Field>
        <Field label="Max Keepalive Requests" hint="per conn" required>
          <NumInput
            value={value.max_keepalive_requests}
            onChange={(max_keepalive_requests) => onChange({ ...value, max_keepalive_requests })}
          />
        </Field>
        <Field label="Client Body Buffer Size" hint="bytes" required>
          <NumInput
            value={value.client_body_buffer_size}
            onChange={(client_body_buffer_size) => onChange({ ...value, client_body_buffer_size })}
          />
        </Field>
        <Field label="Initial Buffer Capacity" hint="bytes" required>
          <NumInput
            value={value.initial_buffer_capacity}
            onChange={(initial_buffer_capacity) => onChange({ ...value, initial_buffer_capacity })}
          />
        </Field>
        <Field label="Shrink Threshold" hint="bytes" required>
          <NumInput value={value.shrink_threshold} onChange={(shrink_threshold) => onChange({ ...value, shrink_threshold })} />
        </Field>
      </div>
      <AltSvcEditor value={value.alt_svc} onChange={(alt_svc) => onChange({ ...value, alt_svc })} />
    </SectionCard>
  );
}

function Http2Section({
  value,
  onChange,
}: {
  value: Http2Form;
  onChange: (next: Http2Form) => void;
}) {
  return (
    <SectionCard
      title="Protocol Config · HTTP/2"
      badge="REQUIRED"
      description="Explicit RFC 9113 framing, flow-control windows, rapid-reset guards, and connection limits."
    >
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <Field label="Max Body Size" hint="bytes" required>
          <NumInput value={value.max_body_size} onChange={(max_body_size) => onChange({ ...value, max_body_size })} />
        </Field>
        <Field label="Max Header Size" hint="bytes" required>
          <NumInput value={value.max_header_size} onChange={(max_header_size) => onChange({ ...value, max_header_size })} />
        </Field>
        <Field label="Idle Timeout" hint="ms" required>
          <NumInput value={value.idle_timeout_ms} onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })} />
        </Field>
        <Field label="Max Concurrent Streams" hint="streams" required>
          <NumInput
            value={value.max_concurrent_streams}
            onChange={(max_concurrent_streams) => onChange({ ...value, max_concurrent_streams })}
          />
        </Field>
        <Field label="Initial Connection Window Size" hint="bytes >= 65535" required>
          <NumInput
            value={value.initial_connection_window_size}
            min={65535}
            onChange={(initial_connection_window_size) =>
              onChange({ ...value, initial_connection_window_size })
            }
          />
        </Field>
        <Field label="Initial Stream Window Size" hint="bytes >= 65535" required>
          <NumInput
            value={value.initial_stream_window_size}
            min={65535}
            onChange={(initial_stream_window_size) =>
              onChange({ ...value, initial_stream_window_size })
            }
          />
        </Field>
        <Field label="Max Frame Size" hint="16384–16777215" required>
          <NumInput
            value={value.max_frame_size}
            min={16384}
            max={16777215}
            onChange={(max_frame_size) => onChange({ ...value, max_frame_size })}
          />
        </Field>
        <Field label="Max Send Buffer Size" hint="bytes" required>
          <NumInput
            value={value.max_send_buffer_size}
            onChange={(max_send_buffer_size) => onChange({ ...value, max_send_buffer_size })}
          />
        </Field>
        <Field label="Max Consecutive Resets" hint="CVE-2023-44487" required>
          <NumInput
            value={value.max_consecutive_resets}
            onChange={(max_consecutive_resets) => onChange({ ...value, max_consecutive_resets })}
          />
        </Field>
        <Field label="Max Pending Control Frames" hint="frames" required>
          <NumInput
            value={value.max_pending_control_frames}
            onChange={(max_pending_control_frames) => onChange({ ...value, max_pending_control_frames })}
          />
        </Field>
        <Field label="Max Continuation Frames" hint="frames" required>
          <NumInput
            value={value.max_continuation_frames}
            onChange={(max_continuation_frames) => onChange({ ...value, max_continuation_frames })}
          />
        </Field>
        <Field label="Max Requests Per Connection" hint="requests" required>
          <NumInput
            value={value.max_requests_per_connection}
            onChange={(max_requests_per_connection) =>
              onChange({ ...value, max_requests_per_connection })
            }
          />
        </Field>
        <Field label="Max Connection Duration" hint="secs" required>
          <NumInput
            value={value.max_connection_duration_secs}
            onChange={(max_connection_duration_secs) =>
              onChange({ ...value, max_connection_duration_secs })
            }
          />
        </Field>
        <div className="flex items-end pb-1.5">
          <label className="flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC]">
            <Switch
              checked={value.enable_push}
              onChange={(enable_push) => onChange({ ...value, enable_push })}
              label="Enable HTTP/2 Server Push"
            />
            <span>Enable Server Push</span>
          </label>
        </div>
      </div>
      <AltSvcEditor value={value.alt_svc} onChange={(alt_svc) => onChange({ ...value, alt_svc })} />
    </SectionCard>
  );
}

function Http3Section({
  value,
  onChange,
}: {
  value: Http3Form;
  onChange: (next: Http3Form) => void;
}) {
  return (
    <SectionCard
      title="Protocol Config · HTTP/3 (QUIC)"
      badge="REQUIRED"
      description="Explicit RFC 9114 QUIC stream concurrency, QPACK dynamic table, and timeout limits."
    >
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <Field label="Max Body Size" hint="bytes" required>
          <NumInput value={value.max_body_size} onChange={(max_body_size) => onChange({ ...value, max_body_size })} />
        </Field>
        <Field label="Max Header Size" hint="bytes" required>
          <NumInput value={value.max_header_size} onChange={(max_header_size) => onChange({ ...value, max_header_size })} />
        </Field>
        <Field label="Idle Timeout" hint="ms" required>
          <NumInput value={value.idle_timeout_ms} onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })} />
        </Field>
        <Field label="Max Concurrent Bi-Di Streams" hint="streams" required>
          <NumInput
            value={value.max_concurrent_streams}
            onChange={(max_concurrent_streams) => onChange({ ...value, max_concurrent_streams })}
          />
        </Field>
        <Field label="Max Concurrent Uni Streams" hint="streams" required>
          <NumInput
            value={value.max_concurrent_uni_streams}
            onChange={(max_concurrent_uni_streams) =>
              onChange({ ...value, max_concurrent_uni_streams })
            }
          />
        </Field>
        <Field label="Max QPACK Table Capacity" hint="bytes" required>
          <NumInput
            value={value.max_qpack_table_capacity}
            onChange={(max_qpack_table_capacity) => onChange({ ...value, max_qpack_table_capacity })}
          />
        </Field>
      </div>
    </SectionCard>
  );
}

function GrpcSection({
  value,
  onChange,
}: {
  value: GrpcForm;
  onChange: (next: GrpcForm) => void;
}) {
  return (
    <SectionCard
      title="Protocol Config · gRPC"
      badge="REQUIRED"
      description="Explicit gRPC message size, stream concurrency, keepalive ping, and call deadline limits."
    >
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <Field label="Max Message Size" hint="bytes" required>
          <NumInput value={value.max_message_size} onChange={(max_message_size) => onChange({ ...value, max_message_size })} />
        </Field>
        <Field label="Max Header Size" hint="bytes" required>
          <NumInput value={value.max_header_size} onChange={(max_header_size) => onChange({ ...value, max_header_size })} />
        </Field>
        <Field label="Idle Timeout" hint="ms" required>
          <NumInput value={value.idle_timeout_ms} onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })} />
        </Field>
        <Field label="Max Concurrent Streams" hint="streams" required>
          <NumInput
            value={value.max_concurrent_streams}
            onChange={(max_concurrent_streams) => onChange({ ...value, max_concurrent_streams })}
          />
        </Field>
        <Field label="Keepalive Ping Interval" hint="ms" required>
          <NumInput
            value={value.keepalive_ping_interval_ms}
            onChange={(keepalive_ping_interval_ms) =>
              onChange({ ...value, keepalive_ping_interval_ms })
            }
          />
        </Field>
        <Field label="Keepalive Ping Timeout" hint="ms" required>
          <NumInput
            value={value.keepalive_ping_timeout_ms}
            onChange={(keepalive_ping_timeout_ms) =>
              onChange({ ...value, keepalive_ping_timeout_ms })
            }
          />
        </Field>
        <Field label="Max Call Duration" hint="ms" required>
          <NumInput
            value={value.max_call_duration_ms}
            onChange={(max_call_duration_ms) => onChange({ ...value, max_call_duration_ms })}
          />
        </Field>
      </div>
    </SectionCard>
  );
}

function RawSection({
  value,
  onChange,
}: {
  value: RawForm;
  onChange: (next: RawForm) => void;
}) {
  return (
    <SectionCard
      title="Protocol Config · Raw L4"
      badge="REQUIRED"
      description="Explicit L4 tunnel buffer size and idle session timeout."
    >
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <Field label="Copy Buffer Size" hint="bytes" required>
          <NumInput value={value.copy_buffer_size} onChange={(copy_buffer_size) => onChange({ ...value, copy_buffer_size })} />
        </Field>
        <Field label="Idle Timeout" hint="ms" required>
          <NumInput value={value.idle_timeout_ms} onChange={(idle_timeout_ms) => onChange({ ...value, idle_timeout_ms })} />
        </Field>
      </div>
    </SectionCard>
  );
}

export function ProtocolConfigFields({
  appProto,
  form,
  onChange,
}: {
  appProto: AppProto;
  form: ListenerFormState;
  onChange: (patch: Partial<ListenerFormState>) => void;
}) {
  return (
    <>
      {(appProto === 'http' || appProto === 'http1') && (
        <Http1Section value={form.http1} onChange={(http1) => onChange({ http1 })} />
      )}
      {(appProto === 'http' || appProto === 'http2') && (
        <Http2Section value={form.http2} onChange={(http2) => onChange({ http2 })} />
      )}
      {appProto === 'http3' && (
        <Http3Section value={form.http3} onChange={(http3) => onChange({ http3 })} />
      )}
      {appProto === 'grpc' && (
        <GrpcSection value={form.grpc} onChange={(grpc) => onChange({ grpc })} />
      )}
      {appProto === 'raw' && (
        <RawSection value={form.raw} onChange={(raw) => onChange({ raw })} />
      )}
    </>
  );
}
