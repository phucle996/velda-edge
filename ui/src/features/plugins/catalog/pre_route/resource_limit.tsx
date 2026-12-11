import { Field } from '../../../../components/ui';
import { NumberInput } from '../../editors';
import { asNumber, type PluginDefinition, type PluginFormProps } from '../types';

function ResourceLimitForm({ config, onChange }: PluginFormProps) {
  const maxUriLength = asNumber(config.max_uri_length, 8192);
  const maxHeadersCount = asNumber(config.max_headers_count, 128);
  const maxHeaderBytes = asNumber(config.max_header_bytes, 32768);
  const maxSingleHeaderBytes = asNumber(config.max_single_header_bytes, 8192);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
      <Field label="Max URI Length" hint="64 – 65,536 bytes" required>
        <NumberInput
          value={maxUriLength}
          min={64}
          max={65536}
          onChange={(v) => patch({ max_uri_length: v ?? 8192 })}
        />
      </Field>
      <Field label="Max Headers Count" hint="8 – 1,024" required>
        <NumberInput
          value={maxHeadersCount}
          min={8}
          max={1024}
          onChange={(v) => patch({ max_headers_count: v ?? 128 })}
        />
      </Field>
      <Field label="Max Total Header Bytes" hint="512 – 1,048,576 bytes" required>
        <NumberInput
          value={maxHeaderBytes}
          min={512}
          max={1048576}
          onChange={(v) => patch({ max_header_bytes: v ?? 32768 })}
        />
      </Field>
      <Field label="Max Single Header Bytes" hint={`64 – ${maxHeaderBytes} bytes`} required>
        <NumberInput
          value={maxSingleHeaderBytes}
          min={64}
          max={maxHeaderBytes}
          onChange={(v) => patch({ max_single_header_bytes: v ?? 8192 })}
        />
      </Field>
    </div>
  );
}

export const resourceLimitPlugin: PluginDefinition = {
  kind: 'resource_limit',
  name: 'Resource Limit',
  phase: 'pre_route',
  category: 'Security',
  description: 'Enforce URI length, header count, and header byte budgets early',
  defaultId: 'edge-resource-limit',
  defaultConfig: {
    max_uri_length: 8192,
    max_headers_count: 128,
    max_header_bytes: 32768,
    max_single_header_bytes: 8192,
  },
  summarize: (c) => `uri <= ${asNumber(c.max_uri_length, 8192)}B · headers <= ${asNumber(c.max_headers_count, 128)}`,
  Form: ResourceLimitForm,
};
