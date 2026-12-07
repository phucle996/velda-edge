import { Field, Select } from '../../../../components/ui';
import { NumberInput } from '../../editors';
import { asNumber, type PluginDefinition, type PluginFormProps } from '../types';

function HttpsRedirectForm({ config, onChange }: PluginFormProps) {
  const statusCode = asNumber(config.status_code, 308);
  const httpsPort = asNumber(config.https_port, 443);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
      <Field label="HTTP Status Code">
        <Select
          value={String(statusCode)}
          onChange={(e) => patch({ status_code: Number(e.target.value) })}
        >
          <option value="308">308 Permanent Redirect (preserves method)</option>
          <option value="301">301 Moved Permanently</option>
        </Select>
      </Field>
      <Field label="Target HTTPS Port" hint="1 – 65535">
        <NumberInput
          value={httpsPort}
          min={1}
          max={65535}
          onChange={(v) => patch({ https_port: v ?? 443 })}
        />
      </Field>
    </div>
  );
}

export const httpsRedirectPlugin: PluginDefinition = {
  kind: 'https_redirect',
  name: 'HTTPS Redirect',
  phase: 'pre_route',
  category: 'Traffic',
  description: '301/308 permanent redirect from cleartext HTTP to HTTPS',
  defaultId: 'edge-https-redirect',
  defaultConfig: {
    status_code: 308,
    https_port: 443,
  },
  summarize: (c) => `HTTP ${asNumber(c.status_code, 308)} → :${asNumber(c.https_port, 443)}`,
  Form: HttpsRedirectForm,
};
