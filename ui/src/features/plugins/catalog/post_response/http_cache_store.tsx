import { Field, Input } from '../../../../components/ui';
import { NumberInput, StringListEditor, ToggleRow } from '../../editors';
import {
  asBool,
  asNumber,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

function HttpCacheStoreForm({ config, onChange }: PluginFormProps) {
  const zone = asString(config.zone, 'default');
  const cacheableMethods = asStringArray(config.cacheable_methods);
  const cacheableStatus = Array.isArray(config.cacheable_status)
    ? config.cacheable_status.map(String)
    : ['200', '301', '404'];
  const maxPayloadBytes = asNumber(config.max_payload_bytes, 1048576);
  const defaultTtlSecs = asNumber(config.default_ttl_secs, 60);
  const maxMemoryMb = asNumber(config.max_memory_mb, 64);
  const respectCacheControl = asBool(config.respect_cache_control, true);
  const bypassAuth = asBool(config.bypass_authenticated_requests, true);
  const asyncPrecompression = asBool(config.async_precompression, true);
  const keyHeaders = asStringArray(config.key_headers);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <Field label="Cache Zone" hint="must match http_cache_lookup zone" required>
          <Input
            value={zone}
            onChange={(e) => patch({ zone: e.target.value })}
            placeholder="default"
            className="mono"
          />
        </Field>
        <Field label="Max Memory (MB)" hint=">= 1 (<= 50% host RAM)" required>
          <NumberInput
            value={maxMemoryMb}
            min={1}
            onChange={(v) => patch({ max_memory_mb: v ?? 64 })}
          />
        </Field>
        <Field label="Max Payload Size (bytes)" hint="1 – 2,097,152 (2 MiB slab limit)" required>
          <NumberInput
            value={maxPayloadBytes}
            min={1}
            max={2097152}
            onChange={(v) => patch({ max_payload_bytes: v ?? 1048576 })}
          />
        </Field>
        <Field label="Default TTL (secs)" hint="1 – 31,536,000" required>
          <NumberInput
            value={defaultTtlSecs}
            min={1}
            max={31536000}
            onChange={(v) => patch({ default_ttl_secs: v ?? 60 })}
          />
        </Field>
      </div>

      <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
        <ToggleRow
          label="Respect Cache-Control"
          checked={respectCacheControl}
          onChange={(v) => patch({ respect_cache_control: v })}
        />
        <ToggleRow
          label="Bypass Authenticated"
          checked={bypassAuth}
          onChange={(v) => patch({ bypass_authenticated_requests: v })}
        />
        <ToggleRow
          label="Async Precompression"
          checked={asyncPrecompression}
          onChange={(v) => patch({ async_precompression: v })}
        />
      </div>

      <Field label="Cacheable Methods" required>
        <StringListEditor
          value={cacheableMethods}
          placeholder="GET"
          onChange={(v) => patch({ cacheable_methods: v.map((m) => m.toUpperCase()) })}
        />
      </Field>

      <Field label="Cacheable HTTP Status Codes" hint="200 – 599" required>
        <StringListEditor
          value={cacheableStatus}
          placeholder="200"
          onChange={(v) => {
            const nums = v
              .map((s) => Number(s))
              .filter((n) => Number.isInteger(n) && n >= 200 && n <= 599);
            patch({ cacheable_status: nums });
          }}
        />
      </Field>

      <Field
        label="Cache Key Vary Headers"
        hint="Must match http_cache_lookup key_headers for the same zone"
      >
        <StringListEditor
          value={keyHeaders}
          placeholder="accept-language"
          onChange={(v) => patch({ key_headers: v })}
        />
      </Field>
    </div>
  );
}

export const httpCacheStorePlugin: PluginDefinition = {
  kind: 'http_cache_store',
  name: 'HTTP Cache Store',
  phase: 'post_response',
  category: 'Caching',
  description: 'Store cacheable upstream responses in in-memory slab cache with async precompression',
  defaultId: 'edge-cache-store',
  defaultConfig: {
    zone: 'default',
    cacheable_methods: ['GET', 'HEAD'],
    cacheable_status: [200, 301, 404],
    max_payload_bytes: 1048576,
    default_ttl_secs: 60,
    respect_cache_control: true,
    bypass_authenticated_requests: true,
    key_headers: [],
    async_precompression: true,
    max_memory_mb: 64,
  },
  summarize: (c) =>
    `zone:${asString(c.zone, 'default')} · max ${Math.round(asNumber(c.max_payload_bytes, 0) / 1024)} KiB · TTL ${asNumber(c.default_ttl_secs, 60)}s`,
  Form: HttpCacheStoreForm,
};
