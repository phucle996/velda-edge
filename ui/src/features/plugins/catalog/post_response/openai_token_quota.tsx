import { Field, Select } from '../../../../components/ui';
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
  'postgres',
  'mysql',
  'dynamodb',
] as const;

function OpenAiTokenQuotaForm({ config, onChange, etps }: PluginFormProps) {
  const mode = asString(config.mode, 'local');
  const consumerIdHeaders = asStringArray(config.consumer_id_headers);
  const ledgerSlots = asNumber(config.ledger_slots, 4096);
  const localDefaultQuota = asNumber(config.local_default_quota, 100000);
  const etpId = typeof config.etp_id === 'string' ? config.etp_id : null;
  const microQuotaBatch = asNumber(config.micro_quota_batch, 5000);
  const batchUsers = asNumber(config.batch_users, 64);
  const refillWatermark = asNumber(config.refill_watermark, 1000);
  const syncIntervalMs = asNumber(config.sync_interval_ms, 500);
  const shadowWeight = asNumber(config.shadow_weight, 25);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const switchMode = (nextMode: string) => {
    if (nextMode === 'distributed') {
      patch({
        mode: 'distributed',
        etp_id: etpId ?? null,
        micro_quota_batch: microQuotaBatch,
        batch_users: batchUsers,
        refill_watermark: refillWatermark,
        sync_interval_ms: syncIntervalMs,
      });
    } else {
      patch({ mode: 'local', etp_id: null });
    }
  };

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <Field label="Ledger Mode" required>
          <Select value={mode} onChange={(e) => switchMode(e.target.value)}>
            <option value="local">local — In-memory per-node token ledger</option>
            <option value="distributed">distributed — Synced via ETP store</option>
          </Select>
        </Field>
        <Field label="Ledger Slots" hint="64 – 1,048,576 (power of 2)">
          <NumberInput
            value={ledgerSlots}
            min={64}
            max={1048576}
            onChange={(v) => patch({ ledger_slots: v ?? 4096 })}
          />
        </Field>
      </div>

      <Field
        label="Consumer ID Headers"
        hint="Ordered headers identifying the LLM tenant/consumer"
        required
      >
        <StringListEditor
          value={consumerIdHeaders}
          placeholder="x-tenant-id"
          onChange={(v) => patch({ consumer_id_headers: v })}
        />
      </Field>

      {mode === 'local' ? (
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Field label="Local Default Quota (tokens)" hint="Initial token budget per consumer">
            <NumberInput
              value={localDefaultQuota}
              onChange={(v) => patch({ local_default_quota: v ?? 0 })}
            />
          </Field>
          <Field label="Shadow Task Weight" hint="1 – 100">
            <NumberInput
              value={shadowWeight}
              min={1}
              max={100}
              onChange={(v) => patch({ shadow_weight: v ?? 25 })}
            />
          </Field>
        </div>
      ) : (
        <SubSection
          title="Distributed Token Ledger (ETP)"
          description="Pull micro-quota leases and flush token usage asynchronously against an ETP store."
        >
          <EtpPicker
            label="Token Ledger ETP Transport"
            value={etpId}
            etps={etps}
            allowedKinds={ALLOWED_ETP_KINDS}
            required
            onChange={(id) => patch({ etp_id: id ?? null })}
          />
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <Field label="Micro-Quota Batch (tokens)" hint=">= 1" required>
              <NumberInput
                value={microQuotaBatch}
                min={1}
                onChange={(v) => patch({ micro_quota_batch: v ?? 5000 })}
              />
            </Field>
            <Field label="Batch Users per Sync" hint="1 – 512" required>
              <NumberInput
                value={batchUsers}
                min={1}
                max={512}
                onChange={(v) => patch({ batch_users: v ?? 64 })}
              />
            </Field>
            <Field label="Refill Watermark (tokens)">
              <NumberInput
                value={refillWatermark}
                onChange={(v) => patch({ refill_watermark: v ?? 1000 })}
              />
            </Field>
            <Field label="Sync Interval (ms)" hint=">= 50" required>
              <NumberInput
                value={syncIntervalMs}
                min={50}
                onChange={(v) => patch({ sync_interval_ms: v ?? 500 })}
              />
            </Field>
            <Field label="Shadow Task Weight" hint="1 – 100">
              <NumberInput
                value={shadowWeight}
                min={1}
                max={100}
                onChange={(v) => patch({ shadow_weight: v ?? 25 })}
              />
            </Field>
          </div>
        </SubSection>
      )}
    </div>
  );
}

export const openaiTokenQuotaPlugin: PluginDefinition = {
  kind: 'openai_token_quota',
  name: 'LLM Token Quota',
  phase: 'post_response',
  category: 'AI',
  description: 'OpenAI-compatible LLM token accounting with local or distributed ETP ledger',
  defaultId: 'ai-token-quota',
  allowedEtpKinds: ALLOWED_ETP_KINDS,
  defaultConfig: {
    mode: 'local',
    consumer_id_headers: ['x-tenant-id'],
    ledger_slots: 4096,
    local_default_quota: 100000,
    etp_id: null,
    micro_quota_batch: 5000,
    batch_users: 64,
    refill_watermark: 1000,
    sync_interval_ms: 500,
    shadow_weight: 25,
  },
  summarize: (c) => {
    const mode = asString(c.mode, 'local');
    if (mode === 'distributed') {
      return `distributed · ETP ${asString(c.etp_id, '—')} · batch ${asNumber(c.micro_quota_batch, 5000)}`;
    }
    return `local · quota ${asNumber(c.local_default_quota, 0)} tokens`;
  },
  Form: OpenAiTokenQuotaForm,
};
