import { Field, Input, Textarea } from '../../../../components/ui';
import { KvMapEditor, NumberInput } from '../../editors';
import {
  asNumber,
  asString,
  asStringMap,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const BODYLESS_STATUSES = new Set([204, 205, 304]);

function RequestTerminationForm({ config, onChange }: PluginFormProps) {
  const statusCode = asNumber(config.status_code, 503);
  const contentType = asString(config.content_type);
  const body = asString(config.body);
  const headers = asStringMap(config.headers);
  const bodyless = BODYLESS_STATUSES.has(statusCode);
  const emptyBody = bodyless || body.trim() === '';

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <Field label="HTTP Status Code" hint="200 – 599" required>
          <NumberInput
            value={statusCode}
            min={200}
            max={599}
            onChange={(v) => {
              const code = v ?? 503;
              if (BODYLESS_STATUSES.has(code)) {
                patch({ status_code: code, body: '', content_type: '' });
              } else {
                patch({ status_code: code });
              }
            }}
          />
        </Field>
        <Field
          label="Content-Type"
          hint={emptyBody ? 'must be empty when body is empty' : 'required when body is non-empty'}
          required={!emptyBody}
        >
          <Input
            value={emptyBody ? '' : contentType}
            disabled={emptyBody}
            onChange={(e) => patch({ content_type: e.target.value })}
            placeholder="text/plain"
            className="mono"
          />
        </Field>
      </div>

      <Field label="Response Body" hint={bodyless ? 'status code forbids a body' : 'static response payload'}>
        <Textarea
          rows={4}
          value={bodyless ? '' : body}
          disabled={bodyless}
          onChange={(e) => {
            const nextBody = e.target.value;
            if (!nextBody.trim()) {
              patch({ body: nextBody, content_type: '' });
            } else {
              patch({ body: nextBody, content_type: contentType || 'text/plain' });
            }
          }}
          placeholder="Service under maintenance"
          className="mono text-xs"
        />
      </Field>

      <Field
        label="Custom Response Headers"
        hint="Managed headers (content-length, content-type, transfer-encoding, connection, x-request-id) are forbidden"
      >
        <KvMapEditor
          value={headers}
          keyPlaceholder="retry-after"
          valPlaceholder="60"
          onChange={(m) => patch({ headers: m })}
        />
      </Field>
    </div>
  );
}

export const requestTerminationPlugin: PluginDefinition = {
  kind: 'request_termination',
  name: 'Request Termination',
  phase: 'pre_upstream',
  category: 'Traffic',
  description: 'Short-circuit matching requests with a static HTTP status, headers, and body',
  defaultId: 'maintenance-503',
  defaultConfig: {
    status_code: 503,
    body: 'Service under maintenance',
    content_type: 'text/plain',
    headers: {},
  },
  summarize: (c) =>
    `HTTP ${asNumber(c.status_code, 503)}${asString(c.content_type) ? ` · ${asString(c.content_type)}` : ''}`,
  Form: RequestTerminationForm,
};
