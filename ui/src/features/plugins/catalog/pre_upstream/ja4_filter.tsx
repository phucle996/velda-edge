import { Field } from '../../../../components/ui';
import { StringListEditor } from '../../editors';
import { arrLen, asStringArray, type PluginDefinition, type PluginFormProps } from '../types';

function Ja4FilterForm({ config, onChange }: PluginFormProps) {
  const deny = asStringArray(config.deny);

  return (
    <Field
      label="Denied JA4 Fingerprints"
      hint="36-char JA4 string (e.g. t13d1516h2_8daaf6152771_e5627efa2ab1) or 0x<hex> hash"
      required
    >
      <StringListEditor
        value={deny}
        placeholder="t13d1516h2_8daaf6152771_e5627efa2ab1"
        onChange={(v) => onChange({ ...config, deny: v })}
      />
    </Field>
  );
}

export const ja4FilterPlugin: PluginDefinition = {
  kind: 'ja4_filter',
  name: 'JA4 Fingerprint Filter',
  phase: 'pre_upstream',
  category: 'Security',
  description: 'Block automated clients matching TLS JA4 ClientHello fingerprints',
  defaultId: 'edge-ja4-filter',
  defaultConfig: {
    deny: ['t13d1516h2_8daaf6152771_e5627efa2ab1'],
  },
  summarize: (c) => `${arrLen(c.deny)} denied JA4 fingerprints`,
  Form: Ja4FilterForm,
};
