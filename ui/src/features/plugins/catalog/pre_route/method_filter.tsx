import { Field } from '../../../../components/ui';
import { StringListEditor } from '../../editors';
import { asStringArray, type PluginDefinition, type PluginFormProps } from '../types';

function MethodFilterForm({ config, onChange }: PluginFormProps) {
  const allowedMethods = asStringArray(config.allowed_methods);

  return (
    <Field
      label="Allowed HTTP Methods"
      hint="RFC 9110 method tokens (normalized uppercase; supports custom methods e.g. PROPFIND)"
      required
    >
      <StringListEditor
        value={allowedMethods}
        placeholder="GET"
        onChange={(v) => onChange({ ...config, allowed_methods: v.map((m) => m.toUpperCase()) })}
      />
    </Field>
  );
}

export const methodFilterPlugin: PluginDefinition = {
  kind: 'method_filter',
  name: 'Method Filter',
  phase: 'pre_route',
  category: 'Traffic',
  description: 'Allow only explicitly permitted HTTP methods on matching traffic',
  defaultId: 'edge-method-filter',
  defaultConfig: {
    allowed_methods: ['GET', 'POST', 'PUT', 'DELETE', 'HEAD', 'OPTIONS'],
  },
  summarize: (c) => {
    const methods = asStringArray(c.allowed_methods);
    return methods.length > 0 ? methods.join(', ') : '—';
  },
  Form: MethodFilterForm,
};
