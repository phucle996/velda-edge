import { Field } from '../../../../components/ui';
import { StringListEditor, ToggleRow } from '../../editors';
import {
  arrLen,
  asBool,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

function CorsForm({ config, onChange }: PluginFormProps) {
  const allowOrigins = asStringArray(config.allow_origins);
  const exposeHeaders = asStringArray(config.expose_headers);
  const allowCredentials = asBool(config.allow_credentials, true);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <ToggleRow
        label="Allow Credentials"
        hint="When enabled, allow_origins cannot contain * or null and expose_headers cannot contain *"
        checked={allowCredentials}
        onChange={(v) => patch({ allow_credentials: v })}
      />

      <Field
        label="Allow Origins"
        hint="*, null, https://app.velda.io, or https://*.velda.io"
        required
      >
        <StringListEditor
          value={allowOrigins}
          placeholder="https://app.velda.io"
          onChange={(v) => patch({ allow_origins: v })}
        />
      </Field>

      <Field label="Expose Headers" hint="Response headers readable by browser JS">
        <StringListEditor
          value={exposeHeaders}
          placeholder="x-request-id"
          onChange={(v) => patch({ expose_headers: v })}
        />
      </Field>
    </div>
  );
}

export const corsPlugin: PluginDefinition = {
  kind: 'cors',
  name: 'CORS Response',
  phase: 'post_response',
  category: 'Traffic',
  description: 'Append Access-Control-* response headers for allowed browser origins',
  defaultId: 'edge-cors',
  defaultConfig: {
    allow_origins: ['https://app.velda.io'],
    expose_headers: ['x-request-id'],
    allow_credentials: true,
  },
  summarize: (c) =>
    `${arrLen(c.allow_origins)} origins${asBool(c.allow_credentials) ? ' · credentials' : ''}`,
  Form: CorsForm,
};
