import { Field, Input, Select } from '../../../../components/ui';
import { NumberInput, StringListEditor, SubSection, ToggleRow } from '../../editors';
import {
  asBool,
  asNumber,
  asRecord,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const ABORT_REASONS = [
  'service_unavailable',
  'internal_error',
  'bad_request',
  'unauthorized',
  'forbidden',
  'method_not_allowed',
  'conflict',
  'payload_too_large',
  'uri_too_long',
  'unsupported_media_type',
  'header_fields_too_large',
  'rate_limited',
  'request_timeout',
  'route_not_found',
  'upstream_error',
  'upstream_timeout',
  'upstream_connect_failed',
  'upstream_connect_timeout',
  'upstream_dns_failed',
  'upstream_refused',
  'upstream_tls_failed',
  'upstream_io',
  'upstream_protocol_error',
  'upstream_stale',
  'no_endpoints_available',
  'pool_exhausted',
  'pool_acquisition_timeout',
  'waf_blocked',
  'ip_blocked',
  'bot_blocked',
  'client_canceled',
  'downstream_io',
  'downstream_tls',
  'smuggling_detected',
  'streaming_violation',
  'flood_detected',
  'invalid_runtime_config',
  'pool_keep',
  'pool_stream_canceled',
  'pool_evict',
] as const;

function FaultInjectionForm({ config, onChange }: PluginFormProps) {
  const scope = asRecord(config.scope);
  const clientIps = asStringArray(scope.client_ips);
  const hasHeaderMatch = Boolean(scope.header_match && typeof scope.header_match === 'object');
  const headerMatch = asRecord(scope.header_match);
  const allowHeaderOverride = asBool(scope.allow_header_override, false);
  const maxOverrideDelayMs = asNumber(scope.max_override_delay_ms, 5000);

  const delay = asRecord(config.delay);
  const delayEnabled = asBool(delay.enabled, false);
  const fixedDelayMs = asNumber(delay.fixed_delay_ms, 250);
  const delayPercentage = asNumber(delay.percentage, 10);

  const abort = asRecord(config.abort);
  const abortEnabled = asBool(abort.enabled, false);
  const abortReason = asString(abort.reason, 'service_unavailable');
  const abortPercentage = asNumber(abort.percentage, 10);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });
  const patchScope = (next: Partial<Record<string, unknown>>) =>
    patch({
      scope: {
        client_ips: clientIps,
        header_match: hasHeaderMatch ? headerMatch : null,
        allow_header_override: allowHeaderOverride,
        max_override_delay_ms: maxOverrideDelayMs,
        ...next,
      },
    });
  const patchDelay = (next: Partial<Record<string, unknown>>) =>
    patch({
      delay: {
        enabled: delayEnabled,
        fixed_delay_ms: fixedDelayMs,
        percentage: delayPercentage,
        ...next,
      },
    });
  const patchAbort = (next: Partial<Record<string, unknown>>) =>
    patch({
      abort: {
        enabled: abortEnabled,
        reason: abortReason,
        percentage: abortPercentage,
        ...next,
      },
    });

  return (
    <div className="space-y-4">
      <SubSection
        title="Fault Scope & Safety Guardrails"
        description="Restrict chaos injection to specific CIDRs or canary headers; required when header override is enabled."
      >
        <Field label="Target Client IPs / CIDRs" hint="empty = all clients">
          <StringListEditor
            value={clientIps}
            placeholder="10.0.0.0/8"
            onChange={(v) => patchScope({ client_ips: v })}
          />
        </Field>

        <ToggleRow
          label="Filter by Header Match"
          hint="Only inject faults on requests carrying a specific header"
          checked={hasHeaderMatch}
          onChange={(on) =>
            patchScope({ header_match: on ? { name: 'x-chaos-test', exact_match: null } : null })
          }
        />

        {hasHeaderMatch && (
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <Field label="Header Name" required>
              <Input
                value={asString(headerMatch.name)}
                onChange={(e) =>
                  patchScope({ header_match: { ...headerMatch, name: e.target.value } })
                }
                placeholder="x-chaos-test"
                className="mono"
              />
            </Field>
            <Field label="Exact Value" hint="leave blank for presence-only check">
              <Input
                value={asString(headerMatch.exact_match)}
                onChange={(e) =>
                  patchScope({
                    header_match: { ...headerMatch, exact_match: e.target.value || null },
                  })
                }
                placeholder="optional"
                className="mono"
              />
            </Field>
          </div>
        )}

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 items-end">
          <ToggleRow
            label="Allow Request Header Override"
            hint="Requires non-empty client_ips or header_match"
            checked={allowHeaderOverride}
            onChange={(v) => patchScope({ allow_header_override: v })}
          />
          {allowHeaderOverride && (
            <Field label="Max Override Delay (ms)" hint="1 – 60,000">
              <NumberInput
                value={maxOverrideDelayMs}
                min={1}
                max={60000}
                onChange={(v) => patchScope({ max_override_delay_ms: v ?? 5000 })}
              />
            </Field>
          )}
        </div>
      </SubSection>

      <SubSection title="Latency Delay Fault">
        <ToggleRow
          label="Enable Fixed Delay"
          checked={delayEnabled}
          onChange={(v) =>
            patchDelay({
              enabled: v,
              ...(v && delayPercentage === 0 && !allowHeaderOverride ? { percentage: 10 } : {}),
            })
          }
        />
        {delayEnabled && (
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <Field label="Fixed Delay (ms)" hint="1 – 60,000" required>
              <NumberInput
                value={fixedDelayMs}
                min={1}
                max={60000}
                onChange={(v) => patchDelay({ fixed_delay_ms: v ?? 250 })}
              />
            </Field>
            <Field label="Percentage (%)" hint="0 – 100" required>
              <NumberInput
                value={delayPercentage}
                min={0}
                max={100}
                onChange={(v) => patchDelay({ percentage: v ?? 10 })}
              />
            </Field>
          </div>
        )}
      </SubSection>

      <SubSection title="Abort Fault">
        <ToggleRow
          label="Enable Request Abort"
          checked={abortEnabled}
          onChange={(v) =>
            patchAbort({
              enabled: v,
              ...(v && abortPercentage === 0 && !allowHeaderOverride ? { percentage: 10 } : {}),
            })
          }
        />
        {abortEnabled && (
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <Field label="Abort Reason" required>
              <Select
                value={abortReason}
                onChange={(e) => patchAbort({ reason: e.target.value })}
              >
                {ABORT_REASONS.map((r) => (
                  <option key={r} value={r}>
                    {r}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label="Percentage (%)" hint="0 – 100" required>
              <NumberInput
                value={abortPercentage}
                min={0}
                max={100}
                onChange={(v) => patchAbort({ percentage: v ?? 10 })}
              />
            </Field>
          </div>
        )}
      </SubSection>
    </div>
  );
}

export const faultInjectionPlugin: PluginDefinition = {
  kind: 'fault_injection',
  name: 'Fault Injection',
  phase: 'pre_upstream',
  category: 'Chaos',
  description: 'Scoped deterministic latency delay and abort fault injection for chaos engineering',
  defaultId: 'chaos-fault',
  defaultConfig: {
    scope: {
      client_ips: [],
      header_match: { name: 'x-chaos-test', exact_match: null },
      allow_header_override: false,
      max_override_delay_ms: 5000,
    },
    delay: {
      enabled: true,
      fixed_delay_ms: 250,
      percentage: 10,
    },
    abort: {
      enabled: false,
      reason: 'service_unavailable',
      percentage: 0,
    },
  },
  summarize: (c) => {
    const d = asRecord(c.delay);
    const a = asRecord(c.abort);
    const parts: string[] = [];
    if (asBool(d.enabled)) parts.push(`delay ${asNumber(d.fixed_delay_ms, 0)}ms (${asNumber(d.percentage, 0)}%)`);
    if (asBool(a.enabled)) parts.push(`abort ${asString(a.reason, 'error')} (${asNumber(a.percentage, 0)}%)`);
    return parts.join(' + ') || 'header override only';
  },
  Form: FaultInjectionForm,
};
