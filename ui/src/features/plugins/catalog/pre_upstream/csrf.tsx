import { Field, Input } from '../../../../components/ui';
import { StringListEditor, SubSection, ToggleRow } from '../../editors';
import {
  arrLen,
  asBool,
  asRecord,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

function CsrfForm({ config, onChange }: PluginFormProps) {
  const safeMethods = asStringArray(config.safe_methods);
  const trustedOrigins = asStringArray(config.trusted_origins);
  const allowSameSite = asBool(config.allow_same_site, true);
  const enforceOrigin = asBool(config.enforce_origin, true);
  const hasDoubleSubmit = Boolean(config.double_submit && typeof config.double_submit === 'object');
  const ds = asRecord(config.double_submit);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <ToggleRow
          label="Enforce Origin / Fetch Metadata"
          checked={enforceOrigin}
          onChange={(v) => patch({ enforce_origin: v })}
        />
        <ToggleRow
          label="Allow Same-Site"
          hint="Permit Sec-Fetch-Site: same-origin / same-site"
          checked={allowSameSite}
          onChange={(v) => patch({ allow_same_site: v })}
        />
      </div>

      <Field label="Safe Methods" hint="Subset of GET, HEAD, OPTIONS, TRACE" required>
        <StringListEditor
          value={safeMethods}
          placeholder="GET"
          onChange={(v) => patch({ safe_methods: v.map((m) => m.toUpperCase()) })}
        />
      </Field>

      <Field label="Trusted Origins" hint="https://app.example.com or https://*.example.com">
        <StringListEditor
          value={trustedOrigins}
          placeholder="https://app.example.com"
          onChange={(v) => patch({ trusted_origins: v })}
        />
      </Field>

      <SubSection
        title="Double-Submit Cookie Verification"
        description="Optional second defense verifying a cookie value matches a request header."
      >
        <ToggleRow
          label="Enable Double-Submit Token"
          checked={hasDoubleSubmit}
          onChange={(enabled) =>
            patch({
              double_submit: enabled
                ? { cookie_name: 'csrf_token', header_name: 'x-csrf-token' }
                : null,
            })
          }
        />
        {hasDoubleSubmit && (
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <Field label="Cookie Name" required>
              <Input
                value={asString(ds.cookie_name, 'csrf_token')}
                onChange={(e) =>
                  patch({ double_submit: { ...ds, cookie_name: e.target.value } })
                }
                className="mono"
              />
            </Field>
            <Field label="Header Name" required>
              <Input
                value={asString(ds.header_name, 'x-csrf-token')}
                onChange={(e) =>
                  patch({ double_submit: { ...ds, header_name: e.target.value } })
                }
                className="mono"
              />
            </Field>
          </div>
        )}
      </SubSection>
    </div>
  );
}

export const csrfPlugin: PluginDefinition = {
  kind: 'csrf',
  name: 'CSRF Protection',
  phase: 'pre_upstream',
  category: 'Security',
  description: 'Origin, Fetch Metadata, and optional double-submit cookie CSRF verification',
  defaultId: 'edge-csrf',
  defaultConfig: {
    safe_methods: ['GET', 'HEAD', 'OPTIONS'],
    trusted_origins: ['https://app.velda.io'],
    allow_same_site: true,
    enforce_origin: true,
    double_submit: {
      cookie_name: 'csrf_token',
      header_name: 'x-csrf-token',
    },
  },
  summarize: (c) =>
    `${arrLen(c.trusted_origins)} origins${c.double_submit ? ' · double-submit' : ''}`,
  Form: CsrfForm,
};
