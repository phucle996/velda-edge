import { Field } from '../../../../components/ui';
import { NumberInput, StringListEditor, ToggleRow } from '../../editors';
import { arrLen, asBool, asNumber, asStringArray, type PluginDefinition, type PluginFormProps } from '../types';

function CorsPreflightForm({ config, onChange }: PluginFormProps) {
  const allowedOrigins = asStringArray(config.allowed_origins);
  const allowedMethods = asStringArray(config.allowed_methods);
  const allowedHeaders = asStringArray(config.allowed_headers);
  const allowCredentials = asBool(config.allow_credentials, false);
  const maxAgeSecs = asNumber(config.max_age_secs, 86400);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 items-end">
        <Field label="Max Age (secs)" hint="0–86400 (0 omits header)" required>
          <NumberInput
            value={maxAgeSecs}
            min={0}
            max={86400}
            onChange={(v) => patch({ max_age_secs: v ?? 0 })}
          />
        </Field>
        <ToggleRow
          label="Allow Credentials"
          hint="Cannot use * or null origin when enabled"
          checked={allowCredentials}
          onChange={(v) => patch({ allow_credentials: v })}
        />
      </div>

      <Field label="Allowed Origins" hint="*, null, https://app.example.com, or https://*.example.com" required>
        <StringListEditor
          value={allowedOrigins}
          placeholder="https://app.example.com"
          onChange={(v) => patch({ allowed_origins: v })}
        />
      </Field>

      <Field label="Allowed Methods" required>
        <StringListEditor
          value={allowedMethods}
          placeholder="GET"
          onChange={(v) => patch({ allowed_methods: v })}
        />
      </Field>

      <Field label="Allowed Headers" hint="RFC 9110 header names or *">
        <StringListEditor
          value={allowedHeaders}
          placeholder="authorization"
          onChange={(v) => patch({ allowed_headers: v })}
        />
      </Field>
    </div>
  );
}

export const corsPreflightPlugin: PluginDefinition = {
  kind: 'cors_preflight',
  name: 'CORS Preflight',
  phase: 'pre_route',
  category: 'Traffic',
  description: 'Short-circuit OPTIONS preflight responses directly at the edge',
  defaultId: 'edge-cors-preflight',
  defaultConfig: {
    allowed_origins: ['*'],
    allowed_methods: ['GET', 'POST', 'PUT', 'DELETE', 'OPTIONS'],
    allowed_headers: ['authorization', 'content-type'],
    allow_credentials: false,
    max_age_secs: 86400,
  },
  summarize: (c) =>
    `${arrLen(c.allowed_origins)} origins · max-age ${asNumber(c.max_age_secs, 86400)}s${asBool(c.allow_credentials) ? ' · creds' : ''}`,
  Form: CorsPreflightForm,
};
