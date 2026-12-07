import { Plus, Trash2 } from 'lucide-react';
import { Button, Field, Input, Select } from '../../../../components/ui';
import { StringListEditor, SubSection } from '../../editors';
import {
  arrLen,
  asRecord,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

interface PathRule {
  find: string;
  replace: string;
}

function parsePathRules(v: unknown): PathRule[] {
  if (!Array.isArray(v)) return [];
  return v.map((item) => {
    const r = asRecord(item);
    return { find: asString(r.find), replace: asString(r.replace) };
  });
}

function UrlRewriteForm({ config, onChange }: PluginFormProps) {
  const pathRules = parsePathRules(config.path_rules);
  const queryMode = asString(config.query_mode, 'keep');
  const queryReplace = asString(config.query_replace);
  const removeParams = asStringArray(config.remove_params);
  const queryAppend = asString(config.query_append);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const switchQueryMode = (nextMode: string) => {
    if (nextMode === 'drop') {
      patch({ query_mode: 'drop', query_replace: null, remove_params: [], query_append: null });
    } else if (nextMode === 'replace') {
      patch({
        query_mode: 'replace',
        query_replace: queryReplace || 'version=2',
        remove_params: [],
        query_append: null,
      });
    } else {
      patch({ query_mode: 'keep', query_replace: null });
    }
  };

  const updateRule = (idx: number, nextRule: PathRule) => {
    const next = [...pathRules];
    next[idx] = nextRule;
    patch({ path_rules: next });
  };

  return (
    <div className="space-y-4">
      <SubSection
        title="Path Rewrite Rules"
        description="Ordered prefix/segment find → replace rules applied to the request URI path."
        actions={
          <Button
            type="button"
            size="sm"
            onClick={() => patch({ path_rules: [...pathRules, { find: '/api/v1', replace: '/v1' }] })}
          >
            <Plus className="w-3.5 h-3.5" /> Add Rule
          </Button>
        }
      >
        {pathRules.length === 0 ? (
          <div className="text-xs text-slate-500 dark:text-[#8E95A5]">No path rewrite rules.</div>
        ) : (
          <div className="space-y-2">
            {pathRules.map((rule, idx) => (
              <div key={idx} className="grid grid-cols-[1fr_1fr_auto] gap-2 items-end">
                <Field label="Find" required>
                  <Input
                    value={rule.find}
                    onChange={(e) => updateRule(idx, { ...rule, find: e.target.value })}
                    placeholder="/api/v1"
                    className="mono"
                  />
                </Field>
                <Field label="Replace">
                  <Input
                    value={rule.replace}
                    onChange={(e) => updateRule(idx, { ...rule, replace: e.target.value })}
                    placeholder="/v1"
                    className="mono"
                  />
                </Field>
                <Button
                  type="button"
                  size="sm"
                  variant="danger"
                  onClick={() => patch({ path_rules: pathRules.filter((_, i) => i !== idx) })}
                >
                  <Trash2 className="w-3.5 h-3.5" />
                </Button>
              </div>
            ))}
          </div>
        )}
      </SubSection>

      <SubSection title="Query String Transformation">
        <Field label="Query Mode" required>
          <Select value={queryMode} onChange={(e) => switchQueryMode(e.target.value)}>
            <option value="keep">keep — Preserve query (optionally strip/append params)</option>
            <option value="drop">drop — Strip entire query string</option>
            <option value="replace">replace — Replace entire query string</option>
          </Select>
        </Field>

        {queryMode === 'replace' && (
          <Field label="Replacement Query String" hint="without leading ?" required>
            <Input
              value={queryReplace}
              onChange={(e) => patch({ query_replace: e.target.value })}
              placeholder="source=edge&v=2"
              className="mono"
            />
          </Field>
        )}

        {queryMode === 'keep' && (
          <>
            <Field label="Remove Query Params" hint="Parameter keys stripped from query string">
              <StringListEditor
                value={removeParams}
                placeholder="utm_source"
                onChange={(v) => patch({ remove_params: v })}
              />
            </Field>
            <Field label="Append Query String" hint="optional, without leading ? or &">
              <Input
                value={queryAppend}
                onChange={(e) => patch({ query_append: e.target.value || null })}
                placeholder="via=velda"
                className="mono"
              />
            </Field>
          </>
        )}
      </SubSection>
    </div>
  );
}

export const urlRewritePlugin: PluginDefinition = {
  kind: 'url_rewrite',
  name: 'URL Rewrite',
  phase: 'pre_upstream',
  category: 'Transform',
  description: 'Zero-alloc HTTP path rewrite rules and query string transformation',
  defaultId: 'api-url-rewrite',
  defaultConfig: {
    path_rules: [{ find: '/api/v1', replace: '/v1' }],
    query_mode: 'keep',
    query_replace: null,
    remove_params: [],
    query_append: null,
  },
  summarize: (c) => `${arrLen(c.path_rules)} path rules · query:${asString(c.query_mode, 'keep')}`,
  Form: UrlRewriteForm,
};
