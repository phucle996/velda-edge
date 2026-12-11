import { Field, Input, Select } from '../../../../components/ui';
import {
  EtpPicker,
  KvMapEditor,
  NumberInput,
  StringListEditor,
  SubSection,
  ToggleRow,
} from '../../editors';
import {
  asBool,
  asNumber,
  asString,
  asStringArray,
  asStringMap,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

export const SERVERLESS_ETP_KINDS = [
  'aws_lambda',
  'gcp_cloud_functions',
  'gcp_cloud_run',
  'azure_functions',
  'cloudflare_workers',
  'vercel_functions',
  'supabase_edge',
  'deno_deploy',
  'fastly_compute',
  'netlify_functions',
  'openwhisk',
  'openfaas',
  'knative',
  'alibaba_fc',
  'tencent_scf',
  'http_faas',
] as const;

function parseExtraHeaders(v: unknown): Record<string, string> {
  if (Array.isArray(v)) {
    const out: Record<string, string> = {};
    for (const pair of v) {
      if (Array.isArray(pair) && typeof pair[0] === 'string' && typeof pair[1] === 'string') {
        out[pair[0]] = pair[1];
      }
    }
    return out;
  }
  return asStringMap(v);
}

function ServerlessInvokeForm({ config, onChange, etps }: PluginFormProps) {
  const etpId = typeof config.etp_id === 'string' ? config.etp_id : null;
  const functionName = asString(config.function_name);
  const qualifier = asString(config.qualifier);
  const pathOverride = asString(config.path_override);
  const invocationMode = asString(config.invocation_mode, 'sync');
  const payloadFormat = asString(config.payload_format, 'raw_http');
  const timeoutMs = asNumber(config.timeout_ms, 5000);
  const maxRequestBodyBytes = asNumber(config.max_request_body_bytes, 1048576);
  const maxResponseBodyBytes = asNumber(config.max_response_body_bytes, 4194304);
  const forwardRequestBody = asBool(config.forward_request_body, true);
  const forwardHeaders = asStringArray(config.forward_headers);
  const stripHeaders = asStringArray(config.strip_headers);
  const extraHeaders = parseExtraHeaders(config.extra_headers);
  const fallbackBehavior = asString(config.fallback_behavior, 'fail_closed');
  const asyncQueueCapacity = asNumber(config.async_queue_capacity, 1024);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <SubSection
        title="Serverless / FaaS ETP Transport"
        description="Bind this single plugin to any of the 16 Serverless ETP providers (AWS Lambda, GCP, Azure, Cloudflare Workers, Vercel, Supabase, Deno, Fastly, Netlify, OpenWhisk, OpenFaaS, Knative, Alibaba FC, Tencent SCF, or Generic HTTP FaaS)."
      >
        <EtpPicker
          label="Serverless ETP Transport"
          value={etpId}
          etps={etps}
          allowedKinds={SERVERLESS_ETP_KINDS}
          required
          onChange={(id) => patch({ etp_id: id ?? '' })}
        />
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
          <Field label="Function Name Override" hint="overrides ETP default_function">
            <Input
              value={functionName}
              onChange={(e) => patch({ function_name: e.target.value || null })}
              placeholder="e.g. orders-processor"
              className="mono"
            />
          </Field>
          <Field label="Qualifier / Alias" hint="AWS Lambda alias or version">
            <Input
              value={qualifier}
              onChange={(e) => patch({ qualifier: e.target.value || null })}
              placeholder="e.g. prod"
              className="mono"
            />
          </Field>
          <Field label="Path Override" hint="explicit target path starting with /">
            <Input
              value={pathOverride}
              onChange={(e) => patch({ path_override: e.target.value || null })}
              placeholder="derived from ETP if blank"
              className="mono"
            />
          </Field>
        </div>
      </SubSection>

      <SubSection
        title="Execution & Payload Contract"
        description="Choose synchronous short-circuit response or zero-block fire-and-forget async dispatch."
      >
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
          <Field label="Invocation Mode" required>
            <Select
              value={invocationMode}
              onChange={(e) => patch({ invocation_mode: e.target.value })}
            >
              <option value="sync">sync (RequestResponse)</option>
              <option value="async">async (Fire-and-forget 202)</option>
            </Select>
          </Field>
          <Field label="Payload Format" required>
            <Select
              value={payloadFormat}
              onChange={(e) => patch({ payload_format: e.target.value })}
            >
              <option value="raw_http">raw_http (Native HTTP proxy)</option>
              <option value="api_gateway_v2">api_gateway_v2 (AWS HTTP API v2 JSON)</option>
              <option value="json_envelope">json_envelope (Structured JSON)</option>
            </Select>
          </Field>
          <Field label="Fallback Behavior" required>
            <Select
              value={fallbackBehavior}
              onChange={(e) => patch({ fallback_behavior: e.target.value })}
            >
              <option value="fail_closed">fail_closed (Return 502 / 504)</option>
              <option value="fail_open">fail_open (Fallback to Route Upstream)</option>
            </Select>
          </Field>
        </div>
      </SubSection>

      <SubSection
        title="Hot-Path Guards & Limits"
        description="Hard timeout, bounded body limits, and async shadow queue capacity."
      >
        <ToggleRow
          label="Forward Request Body"
          hint="Buffer bounded request payload into the FaaS invocation (disable to keep zero-copy passthrough on GET/HEAD routes)"
          checked={forwardRequestBody}
          onChange={(v) => patch({ forward_request_body: v })}
        />
        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
          <Field label="Timeout" hint="ms (50–120000)">
            <NumberInput
              value={timeoutMs}
              min={50}
              max={120000}
              onChange={(v) => patch({ timeout_ms: v ?? 5000 })}
            />
          </Field>
          <Field label="Max Request Body" hint="bytes (0–16 MiB)">
            <NumberInput
              value={maxRequestBodyBytes}
              min={0}
              max={16777216}
              onChange={(v) => patch({ max_request_body_bytes: v ?? 1048576 })}
            />
          </Field>
          <Field label="Max Response Body" hint="bytes (1 KiB–16 MiB)">
            <NumberInput
              value={maxResponseBodyBytes}
              min={1024}
              max={16777216}
              onChange={(v) => patch({ max_response_body_bytes: v ?? 4194304 })}
            />
          </Field>
          {invocationMode === 'async' && (
            <Field label="Async Queue Size" hint="bounded jobs (1–65536)">
              <NumberInput
                value={asyncQueueCapacity}
                min={1}
                max={65536}
                onChange={(v) => patch({ async_queue_capacity: v ?? 1024 })}
              />
            </Field>
          )}
        </div>
      </SubSection>

      <SubSection
        title="Header Filtering & Injection"
        description="Control which inbound headers are forwarded or stripped, plus static headers injected per route."
      >
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Field
            label="Forward Headers Allowlist"
            hint="leave empty to forward all safe non-hop-by-hop headers"
          >
            <StringListEditor
              value={forwardHeaders}
              placeholder="x-request-id"
              onChange={(v) => patch({ forward_headers: v })}
            />
          </Field>
          <Field label="Strip Headers" hint="never forwarded to the serverless backend">
            <StringListEditor
              value={stripHeaders}
              placeholder="cookie"
              onChange={(v) => patch({ strip_headers: v })}
            />
          </Field>
        </div>
        <Field label="Extra Static Headers" hint="injected on every FaaS invocation for this route">
          <KvMapEditor
            value={extraHeaders}
            keyPlaceholder="x-velda-env"
            valPlaceholder="prod"
            onChange={(v) => patch({ extra_headers: v })}
          />
        </Field>
      </SubSection>
    </div>
  );
}

export const serverlessInvokePlugin: PluginDefinition = {
  kind: 'serverless_invoke',
  name: 'Serverless Invoke (FaaS)',
  phase: 'custom',
  category: 'Serverless',
  description:
    'Invoke any Cloud FaaS / Serverless ETP (AWS Lambda, GCP Cloud Functions/Run, Azure Functions, Cloudflare Workers, Vercel, Supabase, Deno, Fastly, Netlify, OpenWhisk, OpenFaaS, Knative, Alibaba FC, Tencent SCF, HTTP FaaS) across any phase (pre_route, pre_upstream, post_response, or background).',
  defaultId: 'serverless-invoke',
  allowedEtpKinds: SERVERLESS_ETP_KINDS,
  etpRequired: true,
  defaultConfig: {
    etp_id: '',
    task_weight: 0,
    run_in_background: false,
    function_name: null,
    qualifier: null,
    path_override: null,
    invocation_mode: 'sync',
    payload_format: 'raw_http',
    timeout_ms: 5000,
    max_request_body_bytes: 1048576,
    max_response_body_bytes: 4194304,
    forward_request_body: true,
    forward_headers: [],
    strip_headers: ['cookie'],
    extra_headers: {},
    fallback_behavior: 'fail_closed',
    async_queue_capacity: 1024,
  },
  summarize: (cfg) => {
    const etp = asString(cfg.etp_id) || 'no ETP';
    const mode = asString(cfg.invocation_mode, 'sync');
    const fn = asString(cfg.function_name);
    const fmt = asString(cfg.payload_format, 'raw_http');
    return `${mode} · ${etp}${fn ? `/${fn}` : ''} · ${fmt}`;
  },
  Form: ServerlessInvokeForm,
};
