import { Field } from '../../../../components/ui';
import { StringListEditor } from '../../editors';
import { arrLen, asStringArray, type PluginDefinition, type PluginFormProps } from '../types';

function WafLiteForm({ config, onChange }: PluginFormProps) {
  const patterns = asStringArray(config.patterns);

  return (
    <Field
      label="Blocked Signature Patterns"
      hint="Case-insensitive substrings matched against URI path, query, and first 32 KiB of body"
    >
      <StringListEditor
        value={patterns}
        placeholder="../ or union select or <script"
        onChange={(v) => onChange({ ...config, patterns: v })}
      />
    </Field>
  );
}

export const wafLitePlugin: PluginDefinition = {
  kind: 'waf_lite',
  name: 'WAF Lite',
  phase: 'pre_route',
  category: 'Security',
  description: 'Zero-alloc Aho-Corasick signature pattern blocker for path/query/body',
  defaultId: 'edge-waf-lite',
  defaultConfig: {
    patterns: ['../', '/etc/passwd', 'union select', '<script', '${jndi:'],
  },
  summarize: (c) => `${arrLen(c.patterns)} signature patterns`,
  Form: WafLiteForm,
};
