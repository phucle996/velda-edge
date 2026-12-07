import { Field, Input, Select } from '../../../../components/ui';
import { EtpPicker, NumberInput, StringListEditor, SubSection } from '../../editors';
import {
  asNumber,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const ALLOWED_ETP_KINDS = [
  'redis',
  'valkey',
  'dragonfly',
  'aws_elasticache',
  'gcp_memorystore',
  'upstash',
  'memcached',
  'dynamodb',
  'postgres',
  'mysql',
  'nats',
  'clickhouse',
  'elasticsearch',
  's3',
] as const;

const NEEDS_KEY_HEADERS = new Set(['header', 'composite', 'hierarchical']);

function RateLimitForm({ config, onChange, etps }: PluginFormProps) {
  const algorithm = asString(config.algorithm, 'token_bucket');
  const ratePerSecond = asNumber(config.rate_per_second, 1000);
  const burstCapacity = asNumber(config.burst_capacity, 2000);
  const overdraftPercent = asNumber(config.overdraft_percent, 5);
  const keyStrategy = asString(config.key_strategy, 'hierarchical');
  const keyHeaders = asStringArray(config.key_headers);
  const fallbackBehavior = asString(config.fallback_behavior, 'memory');
  const etpId = typeof config.etp_id === 'string' ? config.etp_id : null;
  const keyPrefix = asString(config.key_prefix, 'velda:rl:');
  const syncIntervalMs = asNumber(config.sync_interval_ms, 200);
  const maxEntries = asNumber(config.max_entries, 65536);
  const taskWeight = asNumber(config.task_weight, 20);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <SubSection title="Limiter Budget & Algorithm">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Field label="Algorithm">
            <Select value={algorithm} onChange={(e) => patch({ algorithm: e.target.value })}>
              <option value="token_bucket">token_bucket</option>
              <option value="sliding_window">sliding_window</option>
              <option value="fixed_window">fixed_window</option>
            </Select>
          </Field>
          <Field label="Max Local Entries" hint="64 – 4,194,304">
            <NumberInput
              value={maxEntries}
              min={64}
              max={4194304}
              onChange={(v) => patch({ max_entries: v ?? 65536 })}
            />
          </Field>
          <Field label="Rate (req/sec)" hint=">= 1" required>
            <NumberInput
              value={ratePerSecond}
              min={1}
              onChange={(v) => patch({ rate_per_second: v ?? 1000 })}
            />
          </Field>
          <Field label="Burst Capacity" hint=">= 1" required>
            <NumberInput
              value={burstCapacity}
              min={1}
              onChange={(v) => patch({ burst_capacity: v ?? 1000 })}
            />
          </Field>
          <Field label="Overdraft (%)" hint="0 – 100">
            <NumberInput
              value={overdraftPercent}
              min={0}
              max={100}
              onChange={(v) => patch({ overdraft_percent: v ?? 5 })}
            />
          </Field>
        </div>
      </SubSection>

      <SubSection title="Partition Key Strategy">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Field label="Key Strategy">
            <Select value={keyStrategy} onChange={(e) => patch({ key_strategy: e.target.value })}>
              <option value="client_ip">client_ip — Per client IP</option>
              <option value="header">header — Single header</option>
              <option value="route">route — Per route ID</option>
              <option value="priority">priority — First matching key</option>
              <option value="composite">composite — Concatenated keys</option>
              <option value="hierarchical">hierarchical — Ordered fallback chain</option>
            </Select>
          </Field>
        </div>

        {(NEEDS_KEY_HEADERS.has(keyStrategy) || keyStrategy === 'priority') && (
          <Field
            label="Key Headers / Tokens"
            hint="Header names plus special tokens client_ip and route"
            required={NEEDS_KEY_HEADERS.has(keyStrategy)}
          >
            <StringListEditor
              value={keyHeaders}
              placeholder="x-tenant-id or client_ip"
              onChange={(v) => patch({ key_headers: v })}
            />
          </Field>
        )}
      </SubSection>

      <SubSection
        title="Distributed Sync via ETP (Optional)"
        description="Leave ETP blank for zero-IO local per-core shards, or attach an ETP store for cluster-wide sync."
      >
        <EtpPicker
          label="Distributed SoT ETP Transport"
          value={etpId}
          etps={etps}
          allowedKinds={ALLOWED_ETP_KINDS}
          emptyLabel="— Local per-core memory only —"
          onChange={(id, selected) => {
            if (!id) {
              const next: Record<string, unknown> = { ...config, etp_id: null };
              delete next.etp_kind;
              onChange(next);
            } else if (selected?.kind) {
              patch({ etp_id: id, etp_kind: selected.kind });
            } else {
              const next: Record<string, unknown> = { ...config, etp_id: id };
              delete next.etp_kind;
              onChange(next);
            }
          }}
        />

        {etpId && (
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <Field label="Fallback Behavior">
              <Select
                value={fallbackBehavior}
                onChange={(e) => patch({ fallback_behavior: e.target.value })}
              >
                <option value="memory">memory — Fall back to local shards</option>
                <option value="allow">allow — Fail open</option>
                <option value="deny">deny — Fail closed</option>
              </Select>
            </Field>
            <Field label="Sync Interval (ms)" hint="10 – 60,000">
              <NumberInput
                value={syncIntervalMs}
                min={10}
                max={60000}
                onChange={(v) => patch({ sync_interval_ms: v ?? 200 })}
              />
            </Field>
            <Field label="Key Prefix">
              <Input
                value={keyPrefix}
                onChange={(e) => patch({ key_prefix: e.target.value })}
                placeholder="velda:rl:"
                className="mono"
              />
            </Field>
            <Field label="Background Task Weight" hint="0 – 100">
              <NumberInput
                value={taskWeight}
                min={0}
                max={100}
                onChange={(v) => patch({ task_weight: v ?? 20 })}
              />
            </Field>
          </div>
        )}
      </SubSection>
    </div>
  );
}

export const rateLimitPlugin: PluginDefinition = {
  kind: 'rate_limit',
  name: 'Rate Limit',
  phase: 'pre_upstream',
  category: 'Traffic',
  description: 'Sharded local memory or distributed ETP token-bucket / sliding-window rate limiter',
  defaultId: 'edge-rate-limit',
  allowedEtpKinds: ALLOWED_ETP_KINDS,
  defaultConfig: {
    algorithm: 'token_bucket',
    etp_id: null,
    rate_per_second: 1000,
    burst_capacity: 2000,
    overdraft_percent: 5,
    key_strategy: 'hierarchical',
    key_headers: ['x-tenant-id', 'client_ip'],
    fallback_behavior: 'memory',
    key_prefix: 'velda:rl:',
    sync_interval_ms: 200,
    max_entries: 65536,
    task_weight: 20,
  },
  summarize: (c) =>
    `${asNumber(c.rate_per_second, 1000)} rps · burst ${asNumber(c.burst_capacity, 1000)}${c.etp_id ? ` · ETP ${asString(c.etp_id)}` : ' · local'}`,
  Form: RateLimitForm,
};
