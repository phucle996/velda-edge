import { Field, Input, Panel, Switch } from '../../components/ui';
import {
  formatBytes,
  formatDurationMs,
  formatDurationSecs,
  type AltSvcForm,
  type AppProto,
  type GrpcForm,
  type Http1Form,
  type Http2Form,
  type Http3Form,
  type ListenerFormState,
  type RawForm,
} from './schema';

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

export function ProtocolConfigFields({
  appProto,
  form,
  disabled,
  onChange,
}: {
  appProto: AppProto;
  form: ListenerFormState;
  disabled?: boolean;
  onChange: (patch: Partial<ListenerFormState>) => void;
}) {
  return (
    <>
      {appProto === 'http' && form.transport === 'tcp' && (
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
      {appProto === 'http' && form.transport === 'udp' && (
        <Http3Section
          value={form.http3}
          disabled={disabled}
          onChange={(http3) => onChange({ http3 })}
        />
      )}
      {appProto === 'grpc' && (
        <GrpcSection
          value={form.grpc}
          disabled={disabled}
          onChange={(grpc) => onChange({ grpc })}
        />
      )}
      {(appProto === 'raw' || appProto === 'etp') && (
        <RawSection
          value={form.raw}
          disabled={disabled}
          onChange={(raw) => onChange({ raw })}
        />
      )}
    </>
  );
}
