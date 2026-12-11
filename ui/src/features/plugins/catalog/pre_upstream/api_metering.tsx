import { useState } from 'react';
import { Plus, Trash2 } from 'lucide-react';
import { Button, Field, Input, Select } from '../../../../components/ui';
import { EtpPicker, NumberInput, StringListEditor, SubSection, ToggleRow } from '../../editors';
import {
  asBool,
  asNumber,
  asOptionalNumber,
  asRecord,
  asString,
  asStringArray,
  objLen,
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

interface TierWindow {
  name: string;
  window_seconds: number;
  limit: number;
  algorithm: string;
}

interface TierSpec {
  cost_per_req_micro_credits: number;
  exhausted_action: string;
  grace_enabled: boolean;
  grace_requests: number | null;
  windows: TierWindow[];
}

function parseTiers(v: unknown): Record<string, TierSpec> {
  const raw = asRecord(v);
  const out: Record<string, TierSpec> = {};
  for (const [tierName, specVal] of Object.entries(raw)) {
    const r = asRecord(specVal);
    const wins = Array.isArray(r.windows)
      ? r.windows.map((w, idx) => {
          const wr = asRecord(w);
          return {
            name: asString(wr.name, `window_${idx}`),
            window_seconds: asNumber(wr.window_seconds, 2592000),
            limit: asNumber(wr.limit, 10000),
            algorithm: asString(wr.algorithm, 'fixed_window'),
          };
        })
      : [];
    out[tierName] = {
      cost_per_req_micro_credits: asNumber(r.cost_per_req_micro_credits, 0),
      exhausted_action: asString(r.exhausted_action, 'reject_402'),
      grace_enabled: asBool(r.grace_enabled, false),
      grace_requests: asOptionalNumber(r.grace_requests) ?? null,
      windows: wins,
    };
  }
  return out;
}

function ApiMeteringForm({ config, onChange, etps }: PluginFormProps) {
  const accountHeaders = asStringArray(config.account_headers);
  const tierHeader = asString(config.tier_header, 'x-plan-tier');
  const defaultTier = asString(config.default_tier, 'free');
  const initialBalance = asNumber(config.initial_balance_micro_credits, 0);
  const etpId = typeof config.etp_id === 'string' ? config.etp_id : null;
  const syncIntervalMs = asNumber(config.sync_interval_ms, 1000);
  const keyPrefix = asString(config.key_prefix, 'velda');
  const taskWeight = asNumber(config.task_weight, 35);
  const tiers = parseTiers(config.tiers);

  const [newTierName, setNewTierName] = useState('');

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const updateTier = (name: string, nextSpec: TierSpec) => {
    patch({ tiers: { ...tiers, [name]: nextSpec } });
  };

  const removeTier = (name: string) => {
    const next = { ...tiers };
    delete next[name];
    patch({ tiers: next });
  };

  const addTier = () => {
    const clean = newTierName.trim().toLowerCase();
    if (!clean || tiers[clean]) return;
    updateTier(clean, {
      cost_per_req_micro_credits: 0,
      exhausted_action: 'reject_429',
      grace_enabled: false,
      grace_requests: null,
      windows: [{ name: 'monthly', window_seconds: 2592000, limit: 100000, algorithm: 'sliding_window' }],
    });
    setNewTierName('');
  };

  return (
    <div className="space-y-4">
      <SubSection title="Account & Plan Identification">
        <Field label="Account Headers (ordered fallback)" hint="Defaults to x-tenant-id, x-org-id, x-account-id">
          <StringListEditor
            value={accountHeaders}
            placeholder="x-tenant-id"
            onChange={(v) => patch({ account_headers: v })}
          />
        </Field>
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
          <Field label="Tier Header">
            <Input
              value={tierHeader}
              onChange={(e) => patch({ tier_header: e.target.value })}
              placeholder="x-plan-tier"
              className="mono"
            />
          </Field>
          <Field label="Default Tier">
            <Input
              value={defaultTier}
              onChange={(e) => patch({ default_tier: e.target.value })}
              placeholder="free"
              className="mono"
            />
          </Field>
          <Field label="Initial Balance (micro-credits)">
            <NumberInput
              value={initialBalance}
              onChange={(v) => patch({ initial_balance_micro_credits: v ?? 0 })}
            />
          </Field>
        </div>
      </SubSection>

      <SubSection
        title="Distributed Ledger ETP (Optional)"
        description="Sync tenant quota counters & credit balances via Redis/Valkey, SQL, or DynamoDB."
      >
        <EtpPicker
          label="Metering ETP Transport"
          value={etpId}
          etps={etps}
          allowedKinds={ALLOWED_ETP_KINDS}
          emptyLabel="— Local in-memory ledger only —"
          onChange={(id) => patch({ etp_id: id })}
        />
        {etpId && (
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
            <Field label="Sync Interval (ms)">
              <NumberInput
                value={syncIntervalMs}
                min={50}
                onChange={(v) => patch({ sync_interval_ms: v ?? 1000 })}
              />
            </Field>
            <Field label="Key Prefix">
              <Input
                value={keyPrefix}
                onChange={(e) => patch({ key_prefix: e.target.value })}
                placeholder="velda"
                className="mono"
              />
            </Field>
            <Field label="Task Weight" hint="1 – 100">
              <NumberInput
                value={taskWeight}
                min={1}
                max={100}
                onChange={(v) => patch({ task_weight: v ?? 35 })}
              />
            </Field>
          </div>
        )}
      </SubSection>

      <SubSection
        title="Quota Tiers"
        description="Leave empty to use built-in defaults (free / pro / enterprise), or customize tiers (max 4 windows per tier)."
      >
        <div className="space-y-3">
          {Object.entries(tiers).map(([tierName, spec]) => (
            <div
              key={tierName}
              className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-3 space-y-3"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="mono text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                  tier: {tierName}
                </span>
                <Button type="button" size="sm" variant="danger" onClick={() => removeTier(tierName)}>
                  <Trash2 className="w-3 h-3" /> Remove
                </Button>
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <Field label="Cost / Request (micro-credits)">
                  <NumberInput
                    value={spec.cost_per_req_micro_credits}
                    min={0}
                    onChange={(v) =>
                      updateTier(tierName, { ...spec, cost_per_req_micro_credits: v ?? 0 })
                    }
                  />
                </Field>
                <Field label="Exhausted Action">
                  <Select
                    value={spec.exhausted_action}
                    onChange={(e) =>
                      updateTier(tierName, { ...spec, exhausted_action: e.target.value })
                    }
                  >
                    <option value="reject_402">reject_402 — HTTP 402 Payment Required</option>
                    <option value="reject_429">reject_429 — HTTP 429 Too Many Requests</option>
                    <option value="passthrough">passthrough — Allow overage</option>
                  </Select>
                </Field>
                <ToggleRow
                  label="Grace Allowance"
                  checked={spec.grace_enabled}
                  onChange={(v) =>
                    updateTier(tierName, {
                      ...spec,
                      grace_enabled: v,
                      grace_requests: v ? spec.grace_requests : null,
                    })
                  }
                />
                {spec.grace_enabled && (
                  <Field label="Grace Requests">
                    <NumberInput
                      value={spec.grace_requests}
                      min={0}
                      onChange={(v) =>
                        updateTier(tierName, { ...spec, grace_requests: v ?? null })
                      }
                    />
                  </Field>
                )}
              </div>

              <div className="space-y-2 pt-2 border-t border-slate-100 dark:border-[#242830]">
                <div className="flex items-center justify-between">
                  <span className="text-[11px] font-medium text-slate-500 dark:text-[#8E95A5]">
                    Quota Windows ({spec.windows.length}/4)
                  </span>
                  {spec.windows.length < 4 && (
                    <Button
                      type="button"
                      size="sm"
                      onClick={() =>
                        updateTier(tierName, {
                          ...spec,
                          windows: [
                            ...spec.windows,
                            {
                              name: `window_${spec.windows.length}`,
                              window_seconds: 86400,
                              limit: 10000,
                              algorithm: 'fixed_window',
                            },
                          ],
                        })
                      }
                    >
                      <Plus className="w-3 h-3" /> Add Window
                    </Button>
                  )}
                </div>
                {spec.windows.map((win, wIdx) => (
                  <div
                    key={wIdx}
                    className="grid grid-cols-1 sm:grid-cols-[1fr_110px_110px_130px_auto] gap-2 items-end"
                  >
                    <Field label="Name">
                      <Input
                        value={win.name}
                        onChange={(e) => {
                          const nextWins = [...spec.windows];
                          nextWins[wIdx] = { ...win, name: e.target.value };
                          updateTier(tierName, { ...spec, windows: nextWins });
                        }}
                        className="mono text-xs"
                      />
                    </Field>
                    <Field label="Seconds">
                      <NumberInput
                        value={win.window_seconds}
                        min={1}
                        onChange={(v) => {
                          const nextWins = [...spec.windows];
                          nextWins[wIdx] = { ...win, window_seconds: v ?? 86400 };
                          updateTier(tierName, { ...spec, windows: nextWins });
                        }}
                      />
                    </Field>
                    <Field label="Limit">
                      <NumberInput
                        value={win.limit}
                        min={1}
                        onChange={(v) => {
                          const nextWins = [...spec.windows];
                          nextWins[wIdx] = { ...win, limit: v ?? 10000 };
                          updateTier(tierName, { ...spec, windows: nextWins });
                        }}
                      />
                    </Field>
                    <Field label="Algorithm">
                      <Select
                        value={win.algorithm}
                        onChange={(e) => {
                          const nextWins = [...spec.windows];
                          nextWins[wIdx] = { ...win, algorithm: e.target.value };
                          updateTier(tierName, { ...spec, windows: nextWins });
                        }}
                      >
                        <option value="fixed_window">fixed_window</option>
                        <option value="sliding_window">sliding_window</option>
                        <option value="token_bucket">token_bucket</option>
                      </Select>
                    </Field>
                    <Button
                      type="button"
                      size="sm"
                      variant="danger"
                      onClick={() =>
                        updateTier(tierName, {
                          ...spec,
                          windows: spec.windows.filter((_, i) => i !== wIdx),
                        })
                      }
                    >
                      <Trash2 className="w-3 h-3" />
                    </Button>
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>

        <div className="flex items-center gap-2 pt-1">
          <Input
            value={newTierName}
            onChange={(e) => setNewTierName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault();
                addTier();
              }
            }}
            placeholder="Add tier name (e.g. free, pro, enterprise)…"
            className="mono"
          />
          <Button type="button" size="sm" onClick={addTier}>
            <Plus className="w-3.5 h-3.5" /> Add Tier
          </Button>
        </div>
      </SubSection>
    </div>
  );
}

export const apiMeteringPlugin: PluginDefinition = {
  kind: 'api_metering',
  name: 'API Metering',
  phase: 'pre_upstream',
  category: 'Traffic',
  description: 'Multi-window tiered request quota & micro-credit usage metering with optional ETP ledger',
  defaultId: 'api-metering',
  allowedEtpKinds: ALLOWED_ETP_KINDS,
  defaultConfig: {
    account_headers: ['x-tenant-id', 'x-org-id', 'x-account-id'],
    tier_header: 'x-plan-tier',
    default_tier: 'free',
    initial_balance_micro_credits: 0,
    etp_id: null,
    sync_interval_ms: 1000,
    key_prefix: 'velda',
    tiers: {},
  },
  summarize: (c) => {
    const tierCount = objLen(c.tiers);
    return `${tierCount > 0 ? `${tierCount} tiers` : 'default tiers'}${c.etp_id ? ` · ETP ${asString(c.etp_id)}` : ' · local'}`;
  },
  Form: ApiMeteringForm,
};
