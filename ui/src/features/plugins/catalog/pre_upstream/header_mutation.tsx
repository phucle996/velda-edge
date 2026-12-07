import { Field } from '../../../../components/ui';
import { KvMapEditor, StringListEditor } from '../../editors';
import {
  arrLen,
  asStringArray,
  asStringMap,
  objLen,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

function HeaderMutationForm({ config, onChange }: PluginFormProps) {
  const setHeaders = asStringMap(config.set_headers);
  const appendHeaders = asStringMap(config.append_headers);
  const removeHeaders = asStringArray(config.remove_headers);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <Field label="Set Headers" hint="Overwrite or add header before forwarding upstream">
        <KvMapEditor
          value={setHeaders}
          keyPlaceholder="x-gateway-proxy"
          valPlaceholder="velda-edge"
          onChange={(m) => patch({ set_headers: m })}
        />
      </Field>
      <Field label="Append Headers" hint="Append additional header value without overwriting existing">
        <KvMapEditor
          value={appendHeaders}
          keyPlaceholder="x-trace-hop"
          valPlaceholder="edge-01"
          onChange={(m) => patch({ append_headers: m })}
        />
      </Field>
      <Field label="Remove Headers" hint="Header names stripped before forwarding upstream">
        <StringListEditor
          value={removeHeaders}
          placeholder="x-powered-by"
          onChange={(v) => patch({ remove_headers: v })}
        />
      </Field>
    </div>
  );
}

export const headerMutationPlugin: PluginDefinition = {
  kind: 'header_mutation',
  name: 'Request Header Mutation',
  phase: 'pre_upstream',
  category: 'Transform',
  description: 'Set, append, or strip HTTP request headers before proxying upstream',
  defaultId: 'req-header-mutation',
  defaultConfig: {
    set_headers: { 'x-gateway-proxy': 'velda-edge' },
    append_headers: {},
    remove_headers: ['x-powered-by'],
  },
  summarize: (c) =>
    `+${objLen(c.set_headers)} set · +${objLen(c.append_headers)} append · -${arrLen(c.remove_headers)} remove`,
  Form: HeaderMutationForm,
};
