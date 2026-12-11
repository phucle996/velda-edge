import { Field } from '../../../../components/ui';
import { NumberInput, StringListEditor, UpstreamPicker } from '../../editors';
import {
  asNumber,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

function RequestMirrorForm({ config, onChange, upstreams }: PluginFormProps) {
  const mirrorUpstream = asString(config.mirror_upstream);
  const samplePercent = asNumber(config.sample_percent, 10);
  const ignoreMethods = asStringArray(config.ignore_methods);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <UpstreamPicker
          label="Mirror Upstream"
          value={mirrorUpstream}
          upstreams={upstreams}
          required
          onChange={(u) => patch({ mirror_upstream: u })}
        />
        <Field label="Sample Percent (%)" hint="0.0 – 100.0" required>
          <NumberInput
            value={samplePercent}
            min={0}
            max={100}
            step={0.5}
            onChange={(v) => patch({ sample_percent: v ?? 0 })}
          />
        </Field>
      </div>

      <Field label="Ignore Methods" hint="HTTP methods skipped by shadow mirroring">
        <StringListEditor
          value={ignoreMethods}
          placeholder="OPTIONS"
          onChange={(v) => patch({ ignore_methods: v.map((m) => m.toUpperCase()) })}
        />
      </Field>
    </div>
  );
}

export const requestMirrorPlugin: PluginDefinition = {
  kind: 'request_mirror',
  name: 'Request Mirror',
  phase: 'pre_upstream',
  category: 'Routing',
  description: 'Asynchronous shadow traffic mirroring to a secondary upstream',
  defaultId: 'shadow-mirror',
  defaultConfig: {
    mirror_upstream: '',
    sample_percent: 10.0,
    ignore_methods: ['OPTIONS', 'HEAD'],
  },
  summarize: (c) => `→ ${asString(c.mirror_upstream, '—')} (${asNumber(c.sample_percent, 0)}%)`,
  Form: RequestMirrorForm,
};
