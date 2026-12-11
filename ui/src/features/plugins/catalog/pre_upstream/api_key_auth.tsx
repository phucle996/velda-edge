import { Plus, Trash2 } from 'lucide-react';
import { Button, Field, Input, Select } from '../../../../components/ui';
import { EtpPicker, KvMapEditor, NumberInput, SubSection, ToggleRow } from '../../editors';
import {
  arrLen,
  asBool,
  asNumber,
  asRecord,
  asString,
  asStringMap,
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
  'dynamodb',
  'postgres',
  'mysql',
  'vault',
  'aws_secrets_manager',
  's3',
] as const;

interface ApiKeyEntry {
  key: string;
  expires_at: number;
  inject_headers: Record<string, string>;
}

function parseKeys(v: unknown): ApiKeyEntry[] {
  if (!Array.isArray(v)) return [];
  return v.map((item) => {
    const r = asRecord(item);
    return {
      key: asString(r.key),
      expires_at: asNumber(r.expires_at, 0),
      inject_headers: asStringMap(r.inject_headers),
    };
  });
}

function ApiKeyAuthForm({ config, onChange, etps }: PluginFormProps) {
  const mode = asString(config.mode, 'local');
  const headerName = asString(config.header_name, 'x-api-key');
  const stripPrefix = asString(config.strip_prefix);
  const queryParam = asString(config.query_param);
  const hideCredentials = asBool(config.hide_credentials, false);
  const cacheTtl = asNumber(config.cache_ttl_secs, 300);
  const negativeTtl = asNumber(config.negative_ttl_secs, 30);
  const cacheSlots = asNumber(config.cache_slots_per_core, 256);
  const keys = parseKeys(config.keys);
  const etpId = typeof config.etp_id === 'string' ? config.etp_id : null;
  const keyPrefix = asString(config.key_prefix, 'velda:api_keys');
  const tableName = asString(config.table_name, 'velda_api_keys');
  const requestTimeout = asNumber(config.request_timeout_ms, 2000);
  const fallbackBehavior = asString(config.fallback_behavior, 'reject');

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const switchMode = (nextMode: string) => {
    if (nextMode === 'external') {
      const next: Record<string, unknown> = {
        ...config,
        mode: 'external',
        keys: [],
        etp_id: etpId ?? '',
        key_prefix: keyPrefix,
        table_name: tableName,
        request_timeout_ms: requestTimeout,
        fallback_behavior: fallbackBehavior,
      };
      onChange(next);
    } else {
      const next: Record<string, unknown> = {
        ...config,
        mode: 'local',
        keys: keys.length > 0 ? keys : [{ key: 'sk_live_change_me', expires_at: 0, inject_headers: {} }],
      };
      delete next.etp_id;
      onChange(next);
    }
  };

  const updateKey = (idx: number, entry: ApiKeyEntry) => {
    const next = [...keys];
    next[idx] = entry;
    patch({ keys: next });
  };

  const removeKey = (idx: number) => {
    patch({ keys: keys.filter((_, i) => i !== idx) });
  };

  const addKey = () => {
    patch({ keys: [...keys, { key: '', expires_at: 0, inject_headers: {} }] });
  };

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <Field label="Verification Mode" required>
          <Select value={mode} onChange={(e) => switchMode(e.target.value)}>
            <option value="local">local — Inline static keys</option>
            <option value="external">external — Lookup via ETP store</option>
          </Select>
        </Field>
        <Field label="Header Name" hint="RFC 9110 header name" required>
          <Input
            value={headerName}
            onChange={(e) => patch({ header_name: e.target.value })}
            placeholder="x-api-key"
            className="mono"
          />
        </Field>
        <Field label="Strip Prefix" hint="optional, e.g. ApiKey ">
          <Input
            value={stripPrefix}
            onChange={(e) => patch({ strip_prefix: e.target.value || null })}
            placeholder="optional"
            className="mono"
          />
        </Field>
        <Field label="Query Parameter" hint="optional fallback query param">
          <Input
            value={queryParam}
            onChange={(e) => patch({ query_param: e.target.value || null })}
            placeholder="api_key"
            className="mono"
          />
        </Field>
      </div>

      <ToggleRow
        label="Hide Credentials"
        hint="Strip the API key header/query param before forwarding upstream"
        checked={hideCredentials}
        onChange={(v) => patch({ hide_credentials: v })}
      />

      {mode === 'external' ? (
        <SubSection
          title="External ETP Store"
          description="Verify keys against Redis/Valkey, SQL, DynamoDB, Vault, AWS Secrets Manager, or S3."
        >
          <EtpPicker
            label="API Key ETP Transport"
            value={etpId}
            etps={etps}
            allowedKinds={ALLOWED_ETP_KINDS}
            required
            onChange={(id) => patch({ etp_id: id })}
          />
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <Field label="Key Prefix" hint="KV / Vault / S3 prefix">
              <Input
                value={keyPrefix}
                onChange={(e) => patch({ key_prefix: e.target.value })}
                placeholder="velda:api_keys"
                className="mono"
              />
            </Field>
            <Field label="Table Name" hint="Postgres / MySQL / DynamoDB table">
              <Input
                value={tableName}
                onChange={(e) => patch({ table_name: e.target.value })}
                placeholder="velda_api_keys"
                className="mono"
              />
            </Field>
            <Field label="Request Timeout (ms)" hint="100 – 30,000">
              <NumberInput
                value={requestTimeout}
                min={100}
                max={30000}
                onChange={(v) => patch({ request_timeout_ms: v ?? 2000 })}
              />
            </Field>
            <Field label="Fallback Behavior">
              <Select
                value={fallbackBehavior}
                onChange={(e) => patch({ fallback_behavior: e.target.value })}
              >
                <option value="reject">reject — Fail closed on ETP error</option>
                <option value="allow">allow — Fail open on ETP error</option>
              </Select>
            </Field>
          </div>
        </SubSection>
      ) : (
        <SubSection
          title="Static API Keys"
          description="In-memory key table (required non-empty in local mode)."
          actions={
            <Button type="button" size="sm" onClick={addKey}>
              <Plus className="w-3.5 h-3.5" /> Add Key
            </Button>
          }
        >
          {keys.length === 0 ? (
            <div className="text-xs text-slate-500 dark:text-[#8E95A5]">
              Add at least one API key for local verification.
            </div>
          ) : (
            <div className="space-y-3">
              {keys.map((entry, idx) => (
                <div
                  key={idx}
                  className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-3 space-y-3"
                >
                  <div className="grid grid-cols-1 sm:grid-cols-[1fr_160px_auto] gap-3 items-end">
                    <Field label="API Key" required>
                      <Input
                        value={entry.key}
                        onChange={(e) => updateKey(idx, { ...entry, key: e.target.value })}
                        placeholder="sk_live_…"
                        className="mono"
                      />
                    </Field>
                    <Field label="Expires At (epoch)" hint="0 = never">
                      <NumberInput
                        value={entry.expires_at}
                        min={0}
                        onChange={(v) => updateKey(idx, { ...entry, expires_at: v ?? 0 })}
                      />
                    </Field>
                    <Button type="button" size="sm" variant="danger" onClick={() => removeKey(idx)}>
                      <Trash2 className="w-3.5 h-3.5" />
                    </Button>
                  </div>
                  <Field label="Inject Headers" hint="Upstream headers injected when this key matches">
                    <KvMapEditor
                      value={entry.inject_headers}
                      keyPlaceholder="x-tenant-id"
                      valPlaceholder="acme"
                      onChange={(m) => updateKey(idx, { ...entry, inject_headers: m })}
                    />
                  </Field>
                </div>
              ))}
            </div>
          )}
        </SubSection>
      )}

      <SubSection title="Per-Core Verification Cache">
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
          <Field label="Cache TTL (secs)" hint="1 – 86,400">
            <NumberInput
              value={cacheTtl}
              min={1}
              max={86400}
              onChange={(v) => patch({ cache_ttl_secs: v ?? 300 })}
            />
          </Field>
          <Field label="Negative TTL (secs)" hint="0 – 3,600">
            <NumberInput
              value={negativeTtl}
              min={0}
              max={3600}
              onChange={(v) => patch({ negative_ttl_secs: v ?? 30 })}
            />
          </Field>
          <Field label="Cache Slots / Core" hint="256 – 65,536">
            <NumberInput
              value={cacheSlots}
              min={256}
              max={65536}
              onChange={(v) => patch({ cache_slots_per_core: v ?? 256 })}
            />
          </Field>
        </div>
      </SubSection>
    </div>
  );
}

export const apiKeyAuthPlugin: PluginDefinition = {
  kind: 'api_key_auth',
  name: 'API Key Auth',
  phase: 'pre_upstream',
  category: 'Auth',
  description: 'High-speed API key authentication via local table or external ETP store',
  defaultId: 'api-key-auth',
  allowedEtpKinds: ALLOWED_ETP_KINDS,
  defaultConfig: {
    mode: 'local',
    header_name: 'x-api-key',
    hide_credentials: false,
    cache_ttl_secs: 300,
    negative_ttl_secs: 30,
    cache_slots_per_core: 256,
    keys: [{ key: 'sk_live_change_me', expires_at: 0, inject_headers: {} }],
  },
  summarize: (c) => {
    const mode = asString(c.mode, 'local');
    const hdr = asString(c.header_name, 'x-api-key');
    if (mode === 'external') {
      return `external · ETP ${asString(c.etp_id, '—')} · ${hdr}`;
    }
    return `local · ${hdr} · ${arrLen(c.keys)} keys`;
  },
  Form: ApiKeyAuthForm,
};
