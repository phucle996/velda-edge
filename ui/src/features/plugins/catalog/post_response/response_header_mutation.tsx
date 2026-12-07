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

function ResponseHeaderMutationForm({ config, onChange }: PluginFormProps) {
  const setHeaders = asStringMap(config.set_headers);
  const appendHeaders = asStringMap(config.append_headers);
  const setIfMissing = asStringMap(config.set_if_missing);
  const removeHeaders = asStringArray(config.remove_headers);

  const patch = (next: Partial<Record<string, unknown>>) =>
    onChange({
      remove_headers: removeHeaders,
      set_headers: setHeaders,
      append_headers: appendHeaders,
      set_if_missing: setIfMissing,
      ...next,
    });

  return (
    <div className="space-y-4">
      <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#141619] px-3 py-2 text-[11px] text-slate-600 dark:text-[#9DA5B4]">
        Dynamic value variables supported:{' '}
        <span className="mono">$request_id</span>, <span className="mono">$status</span>,{' '}
        <span className="mono">$timestamp_epoch</span> (use <span className="mono">$$</span> for
        literal <span className="mono">$</span>).
      </div>

      <Field label="Set Headers" hint="Overwrite or add response header">
        <KvMapEditor
          value={setHeaders}
          keyPlaceholder="x-request-id"
          valPlaceholder="$request_id"
          onChange={(m) => patch({ set_headers: m })}
        />
      </Field>

      <Field label="Append Headers" hint="Append header value without replacing existing">
        <KvMapEditor
          value={appendHeaders}
          keyPlaceholder="vary"
          valPlaceholder="Accept-Encoding"
          onChange={(m) => patch({ append_headers: m })}
        />
      </Field>

      <Field label="Set If Missing" hint="Only inject when upstream omitted this header">
        <KvMapEditor
          value={setIfMissing}
          keyPlaceholder="cache-control"
          valPlaceholder="no-store"
          onChange={(m) => patch({ set_if_missing: m })}
        />
      </Field>

      <Field label="Remove Headers" hint="Strip headers from client response">
        <StringListEditor
          value={removeHeaders}
          placeholder="server"
          onChange={(v) => patch({ remove_headers: v })}
        />
      </Field>
    </div>
  );
}

export const responseHeaderMutationPlugin: PluginDefinition = {
  kind: 'response_header_mutation',
  name: 'Response Header Mutation',
  phase: 'post_response',
  category: 'Transform',
  description: 'Set, append, set-if-missing, or strip HTTP response headers with dynamic vars',
  defaultId: 'resp-header-mutation',
  defaultConfig: {
    remove_headers: ['server', 'x-powered-by'],
    set_headers: {},
    append_headers: {},
    set_if_missing: {},
  },
  summarize: (c) =>
    `+${objLen(c.set_headers) + objLen(c.append_headers) + objLen(c.set_if_missing)} set/append · -${arrLen(c.remove_headers)} remove`,
  Form: ResponseHeaderMutationForm,
};
