import { Plus, Trash2 } from 'lucide-react';
import { Button, Field, Input, Select, Textarea } from '../../../../components/ui';
import { EtpPicker, KvMapEditor, NumberInput, SubSection, ToggleRow } from '../../editors';
import {
  asBool,
  asNumber,
  asRecord,
  asString,
  asStringMap,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const ALLOWED_ETP_KINDS = [
  'vault',
  'aws_secrets_manager',
  's3',
  'keycloak',
  'hydra',
  'authelia',
  'okta',
  'auth0',
  'entra_id',
  'cognito',
  'oidc',
] as const;

const ALGORITHMS = ['HS256', 'HS384', 'HS512', 'RS256', 'RS384', 'RS512', 'ES256', 'ES384', 'EdDSA'] as const;

type TokenSource =
  | { type: 'header'; name: string; prefix?: string | null }
  | { type: 'cookie'; name: string }
  | { type: 'query'; param: string };

function parseTokenSources(v: unknown): TokenSource[] {
  if (!Array.isArray(v)) return [];
  return v.map((item) => {
    const r = asRecord(item);
    const t = asString(r.type, 'header');
    if (t === 'cookie') return { type: 'cookie', name: asString(r.name, 'access_token') };
    if (t === 'query') return { type: 'query', param: asString(r.param, 'token') };
    return {
      type: 'header',
      name: asString(r.name, 'authorization'),
      prefix: typeof r.prefix === 'string' ? r.prefix : null,
    };
  });
}

function JwtAuthForm({ config, onChange, etps }: PluginFormProps) {
  const mode = asString(config.mode, 'internal');
  const algorithm = asString(config.algorithm);
  const secretKey = asString(config.secret_key);
  const publicKeyPem = asString(config.public_key_pem);
  const etpId = typeof config.etp_id === 'string' ? config.etp_id : null;
  const path = asString(config.path);
  const refreshInterval = asNumber(config.refresh_interval_secs, 300);
  const requestTimeout = asNumber(config.request_timeout_secs, 10);
  const preserveStaticKey = asBool(config.preserve_static_key, true);
  const taskWeight = asNumber(config.task_weight, 20);
  const tokenSources = parseTokenSources(config.token_sources);
  const validateExp = asBool(config.validate_exp, true);
  const clockSkew = asNumber(config.clock_skew_secs, 60);
  const issuer = asString(config.issuer);
  const audience = asString(config.audience);
  const claimsToHeaders = asStringMap(config.claims_to_headers);
  const assertClaims = asStringMap(config.assert_claims);
  const cacheTtl = asNumber(config.cache_ttl_secs, 300);

  const isSymmetric = algorithm.startsWith('HS');
  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const switchMode = (nextMode: string) => {
    if (nextMode === 'external') {
      const next: Record<string, unknown> = {
        ...config,
        mode: 'external',
        etp_id: etpId ?? '',
        refresh_interval_secs: refreshInterval,
        request_timeout_secs: requestTimeout,
        preserve_static_key: preserveStaticKey,
        task_weight: taskWeight || 20,
      };
      if (!algorithm) {
        delete next.secret_key;
        delete next.public_key_pem;
      }
      onChange(next);
    } else {
      const next: Record<string, unknown> = {
        ...config,
        mode: 'internal',
        algorithm: algorithm || 'HS256',
      };
      delete next.etp_id;
      delete next.path;
      onChange(next);
    }
  };

  const handleAlgorithmChange = (nextAlg: string) => {
    const next: Record<string, unknown> = { ...config, algorithm: nextAlg || null };
    if (!nextAlg) {
      delete next.secret_key;
      delete next.public_key_pem;
    } else if (nextAlg.startsWith('HS')) {
      delete next.public_key_pem;
    } else {
      delete next.secret_key;
    }
    onChange(next);
  };

  const updateSource = (idx: number, src: TokenSource) => {
    const next = [...tokenSources];
    next[idx] = src;
    patch({ token_sources: next });
  };

  const removeSource = (idx: number) => {
    patch({ token_sources: tokenSources.filter((_, i) => i !== idx) });
  };

  const addSource = () => {
    patch({
      token_sources: [...tokenSources, { type: 'header', name: 'authorization', prefix: 'Bearer ' }],
    });
  };

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <Field label="Key Mode" required>
          <Select value={mode} onChange={(e) => switchMode(e.target.value)}>
            <option value="internal">internal — Static secret or public PEM key</option>
            <option value="external">external — Dynamic JWKS / Secrets via ETP</option>
          </Select>
        </Field>
        <Field label="Algorithm" required={mode === 'internal'}>
          <Select value={algorithm} onChange={(e) => handleAlgorithmChange(e.target.value)}>
            {mode === 'external' && <option value="">Auto-detect from JWKS</option>}
            {ALGORITHMS.map((alg) => (
              <option key={alg} value={alg}>
                {alg}
              </option>
            ))}
          </Select>
        </Field>
      </div>

      {mode === 'external' && (
        <SubSection
          title="External JWKS / Key ETP"
          description="Fetch rotating JWKS or static keys from OIDC IdP, Vault, AWS Secrets Manager, or S3."
        >
          <EtpPicker
            label="Identity / Secrets ETP Transport"
            value={etpId}
            etps={etps}
            allowedKinds={ALLOWED_ETP_KINDS}
            required
            onChange={(id) => patch({ etp_id: id })}
          />
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <Field label="Override Path" hint="optional JWKS / secret path">
              <Input
                value={path}
                onChange={(e) => patch({ path: e.target.value || null })}
                placeholder="/.well-known/jwks.json"
                className="mono"
              />
            </Field>
            <Field label="Refresh Interval (secs)" hint=">= 10">
              <NumberInput
                value={refreshInterval}
                min={10}
                onChange={(v) => patch({ refresh_interval_secs: v ?? 300 })}
              />
            </Field>
            <Field label="Request Timeout (secs)" hint=">= 1">
              <NumberInput
                value={requestTimeout}
                min={1}
                onChange={(v) => patch({ request_timeout_secs: v ?? 10 })}
              />
            </Field>
            <Field label="Background Task Weight" hint="1 – 100">
              <NumberInput
                value={taskWeight}
                min={1}
                max={100}
                onChange={(v) => patch({ task_weight: v ?? 20 })}
              />
            </Field>
          </div>
          <ToggleRow
            label="Preserve Static Key"
            hint="Keep configured static key active alongside ETP-fetched keys"
            checked={preserveStaticKey}
            onChange={(v) => patch({ preserve_static_key: v })}
          />
        </SubSection>
      )}

      {algorithm && (
        isSymmetric ? (
          <Field label="HMAC Secret Key" hint="required for HS256/HS384/HS512" required={mode === 'internal'}>
            <Input
              type="password"
              value={secretKey}
              onChange={(e) => patch({ secret_key: e.target.value || null, public_key_pem: null })}
              placeholder="min 32 chars secret key"
              className="mono"
            />
          </Field>
        ) : (
          <Field label="Public Key (PEM)" hint="RSA (>=2048-bit), P-256/P-384, or Ed25519 SPKI PEM" required={mode === 'internal'}>
            <Textarea
              rows={4}
              value={publicKeyPem}
              onChange={(e) => patch({ public_key_pem: e.target.value || null, secret_key: null })}
              placeholder="-----BEGIN PUBLIC KEY-----"
              className="mono text-xs"
            />
          </Field>
        )
      )}

      <SubSection
        title="Token Sources"
        description="Ordered locations checked to extract the JWT from incoming requests."
        actions={
          <Button type="button" size="sm" onClick={addSource}>
            <Plus className="w-3.5 h-3.5" /> Add Source
          </Button>
        }
      >
        <div className="space-y-2.5">
          {tokenSources.map((src, idx) => (
            <div
              key={idx}
              className="grid grid-cols-1 sm:grid-cols-[130px_1fr_1fr_auto] gap-2.5 items-end rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-2.5"
            >
              <Field label="Type">
                <Select
                  value={src.type}
                  onChange={(e) => {
                    const t = e.target.value;
                    if (t === 'cookie') updateSource(idx, { type: 'cookie', name: 'access_token' });
                    else if (t === 'query') updateSource(idx, { type: 'query', param: 'token' });
                    else updateSource(idx, { type: 'header', name: 'authorization', prefix: 'Bearer ' });
                  }}
                >
                  <option value="header">header</option>
                  <option value="cookie">cookie</option>
                  <option value="query">query</option>
                </Select>
              </Field>
              {src.type === 'query' ? (
                <Field label="Query Param" required>
                  <Input
                    value={src.param}
                    onChange={(e) => updateSource(idx, { type: 'query', param: e.target.value })}
                    placeholder="token"
                    className="mono"
                  />
                </Field>
              ) : (
                <Field label={src.type === 'header' ? 'Header Name' : 'Cookie Name'} required>
                  <Input
                    value={src.name}
                    onChange={(e) => updateSource(idx, { ...src, name: e.target.value })}
                    placeholder={src.type === 'header' ? 'authorization' : 'access_token'}
                    className="mono"
                  />
                </Field>
              )}
              {src.type === 'header' ? (
                <Field label="Prefix" hint="e.g. Bearer ">
                  <Input
                    value={src.prefix ?? ''}
                    onChange={(e) =>
                      updateSource(idx, { ...src, prefix: e.target.value === '' ? null : e.target.value })
                    }
                    placeholder="Bearer "
                    className="mono"
                  />
                </Field>
              ) : (
                <div />
              )}
              <Button type="button" size="sm" variant="danger" onClick={() => removeSource(idx)}>
                <Trash2 className="w-3.5 h-3.5" />
              </Button>
            </div>
          ))}
        </div>
      </SubSection>

      <SubSection title="Claims Validation & Cache">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <ToggleRow
            label="Validate Expiration (exp)"
            checked={validateExp}
            onChange={(v) => patch({ validate_exp: v })}
          />
          <Field label="Clock Skew (secs)" hint="0 – 3,600" required>
            <NumberInput
              value={clockSkew}
              min={0}
              max={3600}
              onChange={(v) => patch({ clock_skew_secs: v ?? 60 })}
            />
          </Field>
          <Field label="Expected Issuer (iss)" hint="optional">
            <Input
              value={issuer}
              onChange={(e) => patch({ issuer: e.target.value || null })}
              placeholder="https://auth.example.com"
              className="mono"
            />
          </Field>
          <Field label="Expected Audience (aud)" hint="optional">
            <Input
              value={audience}
              onChange={(e) => patch({ audience: e.target.value || null })}
              placeholder="velda-api"
              className="mono"
            />
          </Field>
          <Field label="Verification Cache TTL (secs)" hint="0 disables cache, max 86,400" required>
            <NumberInput
              value={cacheTtl}
              min={0}
              max={86400}
              onChange={(v) => patch({ cache_ttl_secs: v ?? 300 })}
            />
          </Field>
        </div>

        <Field label="Claims → Upstream Headers" hint="Dot-separated claim path → header name">
          <KvMapEditor
            value={claimsToHeaders}
            keyPlaceholder="sub or org.id"
            valPlaceholder="x-user-id"
            onChange={(m) => patch({ claims_to_headers: m })}
          />
        </Field>

        <Field label="Assert Claims" hint="Claim path → required exact value">
          <KvMapEditor
            value={assertClaims}
            keyPlaceholder="tenant.tier"
            valPlaceholder="enterprise"
            onChange={(m) => patch({ assert_claims: m })}
          />
        </Field>
      </SubSection>
    </div>
  );
}

export const jwtAuthPlugin: PluginDefinition = {
  kind: 'jwt_auth',
  name: 'JWT Auth',
  phase: 'pre_upstream',
  category: 'Auth',
  description: 'HS/RS/ES/EdDSA JWT signature validation with local keys or ETP JWKS rotation',
  defaultId: 'api-jwt-auth',
  allowedEtpKinds: ALLOWED_ETP_KINDS,
  defaultConfig: {
    mode: 'internal',
    algorithm: 'HS256',
    secret_key: 'change-me-secret-key-min-32-chars',
    token_sources: [{ type: 'header', name: 'authorization', prefix: 'Bearer ' }],
    validate_exp: true,
    clock_skew_secs: 60,
    claims_to_headers: {},
    assert_claims: {},
    cache_ttl_secs: 300,
  },
  summarize: (c) => {
    const mode = asString(c.mode, 'internal');
    if (mode === 'external') {
      return `external · ETP ${asString(c.etp_id, '—')} · cache ${asNumber(c.cache_ttl_secs, 300)}s`;
    }
    return `${asString(c.algorithm, 'HS256')} · cache ${asNumber(c.cache_ttl_secs, 300)}s`;
  },
  Form: JwtAuthForm,
};
