import { Plus, Trash2 } from 'lucide-react';
import { Button, Field, Input } from '../../../../components/ui';
import { NumberInput, StringListEditor, SubSection, UpstreamPicker } from '../../editors';
import {
  arrLen,
  asNumber,
  asRecord,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

interface CanaryRule {
  name: string;
  value: string;
}

function parseRules(v: unknown): CanaryRule[] {
  if (!Array.isArray(v)) return [];
  return v.map((item) => {
    const r = asRecord(item);
    return { name: asString(r.name), value: asString(r.value) };
  });
}

function CanaryForm({ config, onChange, upstreams }: PluginFormProps) {
  const canaryUpstream = asString(config.canary_upstream);
  const ratio = asNumber(config.ratio, 100);
  const hashHeaders = asStringArray(config.hash_headers);
  const rules = parseRules(config.rules);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const updateRule = (idx: number, nextRule: CanaryRule) => {
    const next = [...rules];
    next[idx] = nextRule;
    patch({ rules: next });
  };

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <UpstreamPicker
          label="Canary Upstream"
          value={canaryUpstream}
          upstreams={upstreams}
          required
          onChange={(u) => patch({ canary_upstream: u })}
        />
        <Field label="Canary Ratio (permille)" hint="1 – 999 (e.g. 100 = 10%)" required>
          <NumberInput
            value={ratio}
            min={1}
            max={999}
            onChange={(v) => patch({ ratio: v ?? 100 })}
          />
        </Field>
      </div>

      <Field
        label="Sticky Hash Headers"
        hint="Deterministic hashing headers for consistent canary assignment"
        required
      >
        <StringListEditor
          value={hashHeaders}
          placeholder="x-user-id"
          onChange={(v) => patch({ hash_headers: v })}
        />
      </Field>

      <SubSection
        title="Forced Header Match Rules (Optional)"
        description="Requests matching any header rule are always routed to the canary upstream."
        actions={
          <Button
            type="button"
            size="sm"
            onClick={() => patch({ rules: [...rules, { name: 'x-canary', value: 'true' }] })}
          >
            <Plus className="w-3.5 h-3.5" /> Add Rule
          </Button>
        }
      >
        {rules.length === 0 ? (
          <div className="text-xs text-slate-500 dark:text-[#8E95A5]">
            No forced header overrides — splitting strictly by ratio.
          </div>
        ) : (
          <div className="space-y-2">
            {rules.map((rule, idx) => (
              <div key={idx} className="grid grid-cols-[1fr_1fr_auto] gap-2 items-end">
                <Field label="Header Name" required>
                  <Input
                    value={rule.name}
                    onChange={(e) => updateRule(idx, { ...rule, name: e.target.value })}
                    placeholder="x-canary"
                    className="mono"
                  />
                </Field>
                <Field label="Exact Value" required>
                  <Input
                    value={rule.value}
                    onChange={(e) => updateRule(idx, { ...rule, value: e.target.value })}
                    placeholder="true"
                    className="mono"
                  />
                </Field>
                <Button
                  type="button"
                  size="sm"
                  variant="danger"
                  onClick={() => patch({ rules: rules.filter((_, i) => i !== idx) })}
                >
                  <Trash2 className="w-3.5 h-3.5" />
                </Button>
              </div>
            ))}
          </div>
        )}
      </SubSection>
    </div>
  );
}

export const canaryPlugin: PluginDefinition = {
  kind: 'canary',
  name: 'Canary Traffic Split',
  phase: 'pre_upstream',
  category: 'Routing',
  description: 'Deterministic hash or header-rule canary traffic splitting (permille 1–999)',
  defaultId: 'canary-rollout',
  defaultConfig: {
    canary_upstream: '',
    ratio: 100,
    rules: [],
    hash_headers: ['x-user-id'],
  },
  summarize: (c) => {
    const ratio = asNumber(c.ratio, 0);
    return `→ ${asString(c.canary_upstream, '—')} (${(ratio / 10).toFixed(1)}%${arrLen(c.rules) ? ` + ${arrLen(c.rules)} rules` : ''})`;
  },
  Form: CanaryForm,
};
