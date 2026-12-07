import { Field, Select } from '../../../../components/ui';
import { StringListEditor } from '../../editors';
import { arrLen, asString, asStringArray, type PluginDefinition, type PluginFormProps } from '../types';

function IpFilterForm({ config, onChange }: PluginFormProps) {
  const mode = asString(config.mode, 'allow');
  const allowCidrs = asStringArray(config.allow_cidrs);
  const denyCidrs = asStringArray(config.deny_cidrs);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <Field
        label="Filter Mode"
        hint="Evaluated directly against RequestState.client_ip (socket peer IP, zero header parsing)"
        required
      >
        <Select value={mode} onChange={(e) => patch({ mode: e.target.value })}>
          <option value="allow">allow — Allowlisted CIDRs only</option>
          <option value="deny">deny — Block denylisted CIDRs</option>
        </Select>
      </Field>

      <Field
        label="Allow CIDRs"
        hint={mode === 'allow' ? 'required non-empty in allow mode' : 'optional overrides'}
        required={mode === 'allow'}
      >
        <StringListEditor
          value={allowCidrs}
          placeholder="10.0.0.0/8 or 2001:db8::/32"
          onChange={(v) => patch({ allow_cidrs: v })}
        />
      </Field>

      <Field label="Deny CIDRs" hint="IPv4/IPv6 CIDR or bare IP">
        <StringListEditor
          value={denyCidrs}
          placeholder="192.0.2.0/24"
          onChange={(v) => patch({ deny_cidrs: v })}
        />
      </Field>
    </div>
  );
}

export const ipFilterPlugin: PluginDefinition = {
  kind: 'ip_filter',
  name: 'IP Filter',
  phase: 'pre_route',
  category: 'Security',
  description: 'CIDR allow/deny client IP filter evaluated against RequestState.client_ip before route matching',
  defaultId: 'edge-ip-filter',
  defaultConfig: {
    mode: 'allow',
    allow_cidrs: ['10.0.0.0/8'],
    deny_cidrs: [],
  },
  summarize: (c) =>
    `${asString(c.mode, 'allow')} · ${arrLen(c.allow_cidrs)} allow / ${arrLen(c.deny_cidrs)} deny`,
  Form: IpFilterForm,
};
