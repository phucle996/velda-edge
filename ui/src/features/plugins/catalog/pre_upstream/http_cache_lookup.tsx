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

function HttpCacheLookupForm({ config, onChange }: PluginFormProps) {
  const zone = asString(config.zone, 'default');
  const cacheableMethods = asStringArray(config.cacheable_methods);
  const bypassAuth = asBool(config.bypass_authenticated_requests, true);
  const keyHeaders = asStringArray(config.key_headers);
  const preferredEncodings = asStringArray(config.preferred_encodings);
  const maxMemoryMb = asNumber(config.max_memory_mb, 64);
  const defaultTtlSecs = asNumber(config.default_ttl_secs, 60);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
        <Field label="Cache Zone" hint="must match http_cache_store zone" required>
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
        <Field label="Default TTL (secs)" hint="1 – 31,536,000" required>
          <NumberInput
            value={defaultTtlSecs}
            min={1}
            max={31536000}
            onChange={(v) => patch({ default_ttl_secs: v ?? 60 })}
          />
        </Field>
      </div>

      <ToggleRow
        label="Bypass Authenticated Requests"
        hint="Skip cache lookup when Authorization or Cookie header is present"
        checked={bypassAuth}
        onChange={(v) => patch({ bypass_authenticated_requests: v })}
      />

      <Field label="Cacheable Methods" hint="GET, HEAD, POST, etc." required>
        <StringListEditor
          value={cacheableMethods}
          placeholder="GET"
          onChange={(v) => patch({ cacheable_methods: v.map((m) => m.toUpperCase()) })}
        />
      </Field>

      <Field label="Preferred Encodings" hint="Priority order: zstd, br, gzip (no deflate)" required>
        <StringListEditor
          value={preferredEncodings}
          placeholder="zstd"
          onChange={(v) => patch({ preferred_encodings: v.map((e) => e.toLowerCase()) })}
        />
      </Field>

      <Field
        label="Cache Key Vary Headers"
        hint="Must match http_cache_store key_headers for the same zone"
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

export const httpCacheLookupPlugin: PluginDefinition = {
  kind: 'http_cache_lookup',
  name: 'HTTP Cache Lookup',
  phase: 'pre_upstream',
  category: 'Caching',
  description: 'In-memory slab edge cache lookup (pairs with http_cache_store on shared zone)',
  defaultId: 'edge-cache-lookup',
  defaultConfig: {
    zone: 'default',
    cacheable_methods: ['GET', 'HEAD'],
    bypass_authenticated_requests: true,
    key_headers: [],
    preferred_encodings: ['zstd', 'br', 'gzip'],
    max_memory_mb: 64,
    default_ttl_secs: 60,
  },
  summarize: (c) =>
    `zone:${asString(c.zone, 'default')} · ${asNumber(c.max_memory_mb, 64)} MB · TTL ${asNumber(c.default_ttl_secs, 60)}s`,
  Form: HttpCacheLookupForm,
};
