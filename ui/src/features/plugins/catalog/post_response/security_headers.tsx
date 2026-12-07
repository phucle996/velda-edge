import { Field, Input, Select } from '../../../../components/ui';
import { NumberInput, SubSection, ToggleRow } from '../../editors';
import {
  asBool,
  asNumber,
  asRecord,
  asString,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

function SecurityHeadersForm({ config, onChange }: PluginFormProps) {
  const hsts = asRecord(config.hsts);
  const hstsEnable = asBool(hsts.enable, true);
  const hstsMaxAge = asNumber(hsts.max_age_secs, 31536000);
  const hstsSubdomains = asBool(hsts.include_subdomains, true);
  const hstsPreload = asBool(hsts.preload, false);

  const frameOptions = asString(config.frame_options, 'DENY');
  const nosniff = asBool(config.content_type_nosniff, true);
  const referrerPolicy = asString(config.referrer_policy, 'strict-origin-when-cross-origin');
  const csp = typeof config.content_security_policy === 'string' ? config.content_security_policy : '';
  const permissionsPolicy =
    typeof config.permissions_policy === 'string' ? config.permissions_policy : '';
  const coop = typeof config.cross_origin_opener_policy === 'string' ? config.cross_origin_opener_policy : '';
  const coep =
    typeof config.cross_origin_embedder_policy === 'string' ? config.cross_origin_embedder_policy : '';
  const corp =
    typeof config.cross_origin_resource_policy === 'string' ? config.cross_origin_resource_policy : '';
  const crossDomain =
    typeof config.cross_domain_policies === 'string' ? config.cross_domain_policies : '';
  const xss = typeof config.xss_protection === 'string' ? config.xss_protection : '';

  const baseObject = () => ({
    hsts: {
      enable: hstsEnable,
      max_age_secs: hstsMaxAge,
      include_subdomains: hstsSubdomains,
      preload: hstsPreload,
    },
    frame_options: frameOptions,
    content_type_nosniff: nosniff,
    referrer_policy: referrerPolicy,
    content_security_policy: csp || null,
    permissions_policy: permissionsPolicy || null,
    cross_origin_opener_policy: coop || null,
    cross_origin_embedder_policy: coep || null,
    cross_origin_resource_policy: corp || null,
    cross_domain_policies: crossDomain || null,
    xss_protection: xss || null,
  });

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...baseObject(), ...next });
  const patchHsts = (next: Partial<Record<string, unknown>>) =>
    patch({
      hsts: {
        enable: hstsEnable,
        max_age_secs: hstsMaxAge,
        include_subdomains: hstsSubdomains,
        preload: hstsPreload,
        ...next,
      },
    });

  return (
    <div className="space-y-4">
      <SubSection title="Strict-Transport-Security (HSTS)">
        <ToggleRow
          label="Enable HSTS"
          checked={hstsEnable}
          onChange={(v) => patchHsts({ enable: v })}
        />
        {hstsEnable && (
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-4 items-end">
            <Field label="Max Age (secs)" hint=">= 1" required>
              <NumberInput
                value={hstsMaxAge}
                min={1}
                onChange={(v) => patchHsts({ max_age_secs: v ?? 31536000 })}
              />
            </Field>
            <ToggleRow
              label="Include Subdomains"
              checked={hstsSubdomains}
              onChange={(v) => patchHsts({ include_subdomains: v })}
            />
            <ToggleRow
              label="Preload"
              checked={hstsPreload}
              onChange={(v) => patchHsts({ preload: v })}
            />
          </div>
        )}
      </SubSection>

      <SubSection title="Browser Isolation & Framing">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Field label="X-Frame-Options" required>
            <Select value={frameOptions} onChange={(e) => patch({ frame_options: e.target.value })}>
              <option value="DENY">DENY</option>
              <option value="SAMEORIGIN">SAMEORIGIN</option>
              <option value="ALLOW-FROM">ALLOW-FROM</option>
              <option value="none">none (omit header)</option>
            </Select>
          </Field>
          <ToggleRow
            label="X-Content-Type-Options: nosniff"
            checked={nosniff}
            onChange={(v) => patch({ content_type_nosniff: v })}
          />
          <Field label="Referrer-Policy" required>
            <Select
              value={referrerPolicy}
              onChange={(e) => patch({ referrer_policy: e.target.value })}
            >
              <option value="strict-origin-when-cross-origin">strict-origin-when-cross-origin</option>
              <option value="no-referrer">no-referrer</option>
              <option value="no-referrer-when-downgrade">no-referrer-when-downgrade</option>
              <option value="origin">origin</option>
              <option value="origin-when-cross-origin">origin-when-cross-origin</option>
              <option value="same-origin">same-origin</option>
              <option value="strict-origin">strict-origin</option>
              <option value="unsafe-url">unsafe-url</option>
              <option value="none">none (omit header)</option>
            </Select>
          </Field>
          <Field label="Cross-Origin-Opener-Policy (COOP)">
            <Select
              value={coop}
              onChange={(e) => patch({ cross_origin_opener_policy: e.target.value || null })}
            >
              <option value="">Omit (null)</option>
              <option value="same-origin">same-origin</option>
              <option value="same-origin-allow-popups">same-origin-allow-popups</option>
              <option value="unsafe-none">unsafe-none</option>
            </Select>
          </Field>
          <Field label="Cross-Origin-Embedder-Policy (COEP)">
            <Select
              value={coep}
              onChange={(e) => patch({ cross_origin_embedder_policy: e.target.value || null })}
            >
              <option value="">Omit (null)</option>
              <option value="require-corp">require-corp</option>
              <option value="credentialless">credentialless</option>
              <option value="unsafe-none">unsafe-none</option>
            </Select>
          </Field>
          <Field label="Cross-Origin-Resource-Policy (CORP)">
            <Select
              value={corp}
              onChange={(e) => patch({ cross_origin_resource_policy: e.target.value || null })}
            >
              <option value="">Omit (null)</option>
              <option value="same-origin">same-origin</option>
              <option value="same-site">same-site</option>
              <option value="cross-origin">cross-origin</option>
            </Select>
          </Field>
          <Field label="X-Permitted-Cross-Domain-Policies">
            <Select
              value={crossDomain}
              onChange={(e) => patch({ cross_domain_policies: e.target.value || null })}
            >
              <option value="">Omit (null)</option>
              <option value="none">none</option>
              <option value="master-only">master-only</option>
              <option value="by-content-type">by-content-type</option>
              <option value="by-ftp-filename">by-ftp-filename</option>
              <option value="all">all</option>
            </Select>
          </Field>
          <Field label="X-XSS-Protection">
            <Select
              value={xss}
              onChange={(e) => patch({ xss_protection: e.target.value || null })}
            >
              <option value="">Omit (null)</option>
              <option value="0">0 (recommended modern default)</option>
              <option value="1">1</option>
              <option value="1; mode=block">1; mode=block</option>
            </Select>
          </Field>
        </div>
      </SubSection>

      <SubSection title="Content Security & Permissions Policies">
        <Field label="Content-Security-Policy" hint="leave blank to omit">
          <Input
            value={csp}
            onChange={(e) => patch({ content_security_policy: e.target.value || null })}
            placeholder="default-src 'self'"
            className="mono"
          />
        </Field>
        <Field label="Permissions-Policy" hint="leave blank to omit">
          <Input
            value={permissionsPolicy}
            onChange={(e) => patch({ permissions_policy: e.target.value || null })}
            placeholder="geolocation=(), microphone=()"
            className="mono"
          />
        </Field>
      </SubSection>
    </div>
  );
}

export const securityHeadersPlugin: PluginDefinition = {
  kind: 'security_headers',
  name: 'Security Headers',
  phase: 'post_response',
  category: 'Security',
  description: 'Inject HSTS, CSP, Frame-Options, COOP/COEP/CORP hardening headers',
  defaultId: 'edge-security-headers',
  defaultConfig: {
    hsts: { enable: true, max_age_secs: 31536000, include_subdomains: true, preload: false },
    frame_options: 'DENY',
    content_type_nosniff: true,
    referrer_policy: 'strict-origin-when-cross-origin',
    content_security_policy: null,
    permissions_policy: null,
    cross_origin_opener_policy: 'same-origin',
    cross_origin_embedder_policy: 'require-corp',
    cross_origin_resource_policy: 'same-origin',
    cross_domain_policies: 'none',
    xss_protection: '0',
  },
  summarize: (c) =>
    `frame=${asString(c.frame_options, 'DENY')}${asBool(c.content_type_nosniff) ? ' · nosniff' : ''}`,
  Form: SecurityHeadersForm,
};
