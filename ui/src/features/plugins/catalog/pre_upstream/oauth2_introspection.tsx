import { Plus, Trash2 } from 'lucide-react';
import { Button, Field, Input, Select } from '../../../../components/ui';
import { EtpPicker, NumberInput, StringListEditor, SubSection, ToggleRow } from '../../editors';
import {
  asBool,
  asNumber,
  asRecord,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const ALLOWED_ETP_KINDS = [
  'vault',
  'keycloak',
  'hydra',
  'authelia',
  'okta',
  'auth0',
  'entra_id',
  'cognito',
  'oidc',
] as const;

interface ClaimToHeader {
  claim: string;
  header: string;
}

function parseClaimsToHeaders(v: unknown): ClaimToHeader[] {
  if (!Array.isArray(v)) return [];
  return v.map((item) => {
    const r = asRecord(item);
    return { claim: asString(r.claim), header: asString(r.header) };
  });
}

function Oauth2IntrospectionForm({ config, onChange, etps }: PluginFormProps) {
  const etpId = typeof config.etp_id === 'string' ? config.etp_id : null;
  const path = asString(config.path);
  const clientId = asString(config.client_id);
  const clientSecret = asString(config.client_secret);
  const authMethod = asString(config.auth_method, 'client_secret_basic');
  const tokenHeaders = asStringArray(config.token_headers);
  const tokenCookies = asStringArray(config.token_cookies);
  const tokenQueryParams = asStringArray(config.token_query_params);
  const tokenTypeHint = asString(config.token_type_hint, 'access_token');
  const cacheTtlSeconds = asNumber(config.cache_ttl_seconds, 60);
  const negativeCacheTtlSeconds = asNumber(config.negative_cache_ttl_seconds, 10);
  const requestTimeoutMs = asNumber(config.request_timeout_ms, 2000);
  const requiredScopes = asStringArray(config.required_scopes);
  const claimsToHeaders = parseClaimsToHeaders(config.claims_to_headers);
  const hideCredentials = asBool(config.hide_credentials, false);
  const fallbackBehavior = asString(config.fallback_behavior, 'reject');

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const updateMapping = (idx: number, nextItem: ClaimToHeader) => {
    const next = [...claimsToHeaders];
    next[idx] = nextItem;
    patch({ claims_to_headers: next });
  };

  return (
    <div className="space-y-4">
      <SubSection
        title="Identity Provider ETP"
        description="Select the Identity / Vault ETP transport that serves RFC 7662 token introspection."
      >
        <EtpPicker
          label="Identity ETP Transport"
          value={etpId}
          etps={etps}
          allowedKinds={ALLOWED_ETP_KINDS}
          required
          onChange={(id) => patch({ etp_id: id ?? '' })}
        />
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Field label="Introspection Path Override" hint="optional relative path, e.g. /oauth2/introspect">
            <Input
              value={path}
              onChange={(e) => patch({ path: e.target.value || null })}
              placeholder="derived from ETP if blank"
              className="mono"
            />
          </Field>
          <Field label="Client Auth Method">
            <Select value={authMethod} onChange={(e) => patch({ auth_method: e.target.value })}>
              <option value="client_secret_basic">client_secret_basic</option>
              <option value="client_secret_post">client_secret_post</option>
              <option value="none">none</option>
            </Select>
          </Field>
          <Field label="Client ID Override" hint="optional if set on ETP">
            <Input
              value={clientId}
              onChange={(e) => patch({ client_id: e.target.value || null })}
              className="mono"
            />
          </Field>
          <Field label="Client Secret Override" hint="optional if set on ETP">
            <Input
              type="password"
              value={clientSecret}
              onChange={(e) => patch({ client_secret: e.target.value || null })}
              className="mono"
            />
          </Field>
        </div>
      </SubSection>

      <SubSection
        title="Token Extraction"
        description="At least one of headers, cookies, or query params must be configured."
      >
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Field label="Token Type Hint" required>
            <Select value={tokenTypeHint} onChange={(e) => patch({ token_type_hint: e.target.value })}>
              <option value="access_token">access_token</option>
              <option value="refresh_token">refresh_token</option>
              <option value="none">none</option>
            </Select>
          </Field>
          <ToggleRow
            label="Hide Credentials"
            hint="Strip token before forwarding upstream"
            checked={hideCredentials}
            onChange={(v) => patch({ hide_credentials: v })}
          />
        </div>
        <Field label="Token Headers">
          <StringListEditor
            value={tokenHeaders}
            placeholder="authorization"
            onChange={(v) => patch({ token_headers: v })}
          />
        </Field>
        <Field label="Token Cookies">
          <StringListEditor
            value={tokenCookies}
            placeholder="access_token"
            onChange={(v) => patch({ token_cookies: v })}
          />
        </Field>
        <Field label="Token Query Params">
          <StringListEditor
            value={tokenQueryParams}
            placeholder="access_token"
            onChange={(v) => patch({ token_query_params: v })}
          />
        </Field>
      </SubSection>

      <SubSection title="Scopes, Caching & Failure Policy">
        <Field label="Required Scopes" hint="All listed scopes must be present in active token">
          <StringListEditor
            value={requiredScopes}
            placeholder="read:orders"
            onChange={(v) => patch({ required_scopes: v })}
          />
        </Field>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Field label="Cache TTL (seconds)" hint="0 – 86,400" required>
            <NumberInput
              value={cacheTtlSeconds}
              min={0}
              max={86400}
              onChange={(v) => patch({ cache_ttl_seconds: v ?? 60 })}
            />
          </Field>
          <Field label="Negative Cache TTL (seconds)" hint="0 – 86,400" required>
            <NumberInput
              value={negativeCacheTtlSeconds}
              min={0}
              max={86400}
              onChange={(v) => patch({ negative_cache_ttl_seconds: v ?? 10 })}
            />
          </Field>
          <Field label="Request Timeout (ms)" hint="1 – 60,000" required>
            <NumberInput
              value={requestTimeoutMs}
              min={1}
              max={60000}
              onChange={(v) => patch({ request_timeout_ms: v ?? 2000 })}
            />
          </Field>
          <Field label="Fallback Behavior" required>
            <Select
              value={fallbackBehavior}
              onChange={(e) => patch({ fallback_behavior: e.target.value })}
            >
              <option value="reject">reject — Fail closed on IdP error</option>
              <option value="allow">allow — Fail open on IdP error</option>
            </Select>
          </Field>
        </div>
      </SubSection>

      <SubSection
        title="Claims → Upstream Headers"
        actions={
          <Button
            type="button"
            size="sm"
            onClick={() => patch({ claims_to_headers: [...claimsToHeaders, { claim: '', header: '' }] })}
          >
            <Plus className="w-3.5 h-3.5" /> Add Mapping
          </Button>
        }
      >
        <div className="space-y-2">
          {claimsToHeaders.map((item, idx) => (
            <div key={idx} className="grid grid-cols-[1fr_1fr_auto] gap-2 items-center">
              <Input
                value={item.claim}
                onChange={(e) => updateMapping(idx, { ...item, claim: e.target.value })}
                placeholder="sub or org.id"
                className="mono text-xs"
              />
              <Input
                value={item.header}
                onChange={(e) => updateMapping(idx, { ...item, header: e.target.value })}
                placeholder="x-user-id"
                className="mono text-xs"
              />
              <Button
                type="button"
                size="sm"
                variant="danger"
                onClick={() =>
                  patch({ claims_to_headers: claimsToHeaders.filter((_, i) => i !== idx) })
                }
              >
                <Trash2 className="w-3 h-3" />
              </Button>
            </div>
          ))}
        </div>
      </SubSection>
    </div>
  );
}

export const oauth2IntrospectionPlugin: PluginDefinition = {
  kind: 'oauth2_introspection',
  name: 'OAuth2 Introspection',
  phase: 'pre_upstream',
  category: 'Auth',
  description: 'RFC 7662 opaque token introspection backed by an Identity ETP Transport',
  defaultId: 'oauth2-introspect',
  allowedEtpKinds: ALLOWED_ETP_KINDS,
  etpRequired: true,
  defaultConfig: {
    etp_id: 'keycloak-main',
    auth_method: 'client_secret_basic',
    token_headers: ['authorization'],
    token_cookies: [],
    token_query_params: [],
    token_type_hint: 'access_token',
    cache_ttl_seconds: 60,
    negative_cache_ttl_seconds: 10,
    request_timeout_ms: 2000,
    required_scopes: [],
    claims_to_headers: [],
    hide_credentials: false,
    fallback_behavior: 'reject',
  },
  summarize: (c) => `ETP ${asString(c.etp_id, '—')} · TTL ${asNumber(c.cache_ttl_seconds, 60)}s`,
  Form: Oauth2IntrospectionForm,
};
