import { Plus, Trash2 } from 'lucide-react';
import { Button, Field, Input, Select } from '../../../../components/ui';
import { NumberInput, StringListEditor, SubSection, ToggleRow } from '../../editors';
import {
  arrLen,
  asBool,
  asNumber,
  asRecord,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

interface HmacCredential {
  access_key_id: string;
  secret_key: string;
  consumer_id: string | null;
}

function parseCreds(v: unknown): HmacCredential[] {
  if (!Array.isArray(v)) return [];
  return v.map((item) => {
    const r = asRecord(item);
    return {
      access_key_id: asString(r.access_key_id),
      secret_key: asString(r.secret_key),
      consumer_id: typeof r.consumer_id === 'string' ? r.consumer_id : null,
    };
  });
}

function HmacAuthForm({ config, onChange }: PluginFormProps) {
  const accessKeyHeader = asString(config.access_key_header, 'x-access-key');
  const signatureHeader = asString(config.signature_header, 'x-signature');
  const signatureAlgorithm = asString(config.signature_algorithm, 'hmac-sha256');
  const signatureEncoding = asString(config.signature_encoding, 'hex');
  const timestampHeader = asString(config.timestamp_header, 'x-timestamp');
  const clockSkewSeconds = asNumber(config.clock_skew_seconds, 300);
  const signedHeaders = asStringArray(config.signed_headers);
  const validateRequestBody = asBool(config.validate_request_body, false);
  const contentSha256Header = asString(config.content_sha256_header, 'x-content-sha256');
  const nonceHeader = asString(config.nonce_header, 'x-nonce');
  const enforceNonce = asBool(config.enforce_nonce, false);
  const credentials = parseCreds(config.credentials);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const updateCred = (idx: number, nextCred: HmacCredential) => {
    const next = [...credentials];
    next[idx] = nextCred;
    patch({ credentials: next });
  };

  const removeCred = (idx: number) => {
    patch({ credentials: credentials.filter((_, i) => i !== idx) });
  };

  const addCred = () => {
    patch({
      credentials: [...credentials, { access_key_id: '', secret_key: '', consumer_id: null }],
    });
  };

  return (
    <div className="space-y-4">
      <SubSection title="Signature Scheme & Headers">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Field label="Signature Algorithm" required>
            <Select
              value={signatureAlgorithm}
              onChange={(e) => patch({ signature_algorithm: e.target.value })}
            >
              <option value="hmac-sha256">hmac-sha256</option>
              <option value="hmac-sha512">hmac-sha512</option>
            </Select>
          </Field>
          <Field label="Signature Encoding" required>
            <Select
              value={signatureEncoding}
              onChange={(e) => patch({ signature_encoding: e.target.value })}
            >
              <option value="hex">hex</option>
              <option value="base64">base64</option>
            </Select>
          </Field>
          <Field label="Access Key Header" required>
            <Input
              value={accessKeyHeader}
              onChange={(e) => patch({ access_key_header: e.target.value })}
              className="mono"
            />
          </Field>
          <Field label="Signature Header" required>
            <Input
              value={signatureHeader}
              onChange={(e) => patch({ signature_header: e.target.value })}
              className="mono"
            />
          </Field>
          <Field label="Timestamp Header" required>
            <Input
              value={timestampHeader}
              onChange={(e) => patch({ timestamp_header: e.target.value })}
              className="mono"
            />
          </Field>
          <Field label="Clock Skew (seconds)" hint="1 – 86,400" required>
            <NumberInput
              value={clockSkewSeconds}
              min={1}
              max={86400}
              onChange={(v) => patch({ clock_skew_seconds: v ?? 300 })}
            />
          </Field>
        </div>

        <Field
          label="Signed Headers"
          hint="Must include timestamp_header (and nonce_header when enforce_nonce is enabled)"
          required
        >
          <StringListEditor
            value={signedHeaders}
            placeholder="host"
            onChange={(v) => patch({ signed_headers: v })}
          />
        </Field>
      </SubSection>

      <SubSection title="Body Digest & Replay Protection">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <ToggleRow
            label="Validate Request Body"
            hint="Verify SHA-256 digest header against body"
            checked={validateRequestBody}
            onChange={(v) => patch({ validate_request_body: v })}
          />
          <Field label="Content SHA-256 Header" required>
            <Input
              value={contentSha256Header}
              onChange={(e) => patch({ content_sha256_header: e.target.value })}
              className="mono"
            />
          </Field>
          <ToggleRow
            label="Enforce Nonce"
            hint="Reject replayed nonces within clock skew window"
            checked={enforceNonce}
            onChange={(v) => patch({ enforce_nonce: v })}
          />
          <Field label="Nonce Header" required>
            <Input
              value={nonceHeader}
              onChange={(e) => patch({ nonce_header: e.target.value })}
              className="mono"
            />
          </Field>
        </div>
      </SubSection>

      <SubSection
        title="HMAC Credentials"
        description="At least one credential required; secret_key must be >= 16 characters."
        actions={
          <Button type="button" size="sm" onClick={addCred}>
            <Plus className="w-3.5 h-3.5" /> Add Credential
          </Button>
        }
      >
        <div className="space-y-2.5">
          {credentials.map((cred, idx) => (
            <div
              key={idx}
              className="grid grid-cols-1 sm:grid-cols-[1fr_1fr_1fr_auto] gap-2.5 items-end rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-2.5"
            >
              <Field label="Access Key ID" required>
                <Input
                  value={cred.access_key_id}
                  onChange={(e) => updateCred(idx, { ...cred, access_key_id: e.target.value })}
                  placeholder="ak_partner_1"
                  className="mono"
                />
              </Field>
              <Field label="Secret Key" hint="min 16 chars" required>
                <Input
                  type="password"
                  value={cred.secret_key}
                  onChange={(e) => updateCred(idx, { ...cred, secret_key: e.target.value })}
                  placeholder="min-16-char-secret"
                  className="mono"
                />
              </Field>
              <Field label="Consumer ID" hint="optional">
                <Input
                  value={cred.consumer_id ?? ''}
                  onChange={(e) =>
                    updateCred(idx, { ...cred, consumer_id: e.target.value.trim() || null })
                  }
                  placeholder="partner-a"
                  className="mono"
                />
              </Field>
              <Button type="button" size="sm" variant="danger" onClick={() => removeCred(idx)}>
                <Trash2 className="w-3.5 h-3.5" />
              </Button>
            </div>
          ))}
        </div>
      </SubSection>
    </div>
  );
}

export const hmacAuthPlugin: PluginDefinition = {
  kind: 'hmac_auth',
  name: 'HMAC Auth',
  phase: 'pre_upstream',
  category: 'Auth',
  description: 'Cryptographic HMAC-SHA256/512 request signature & replay window validation',
  defaultId: 'api-hmac-auth',
  defaultConfig: {
    access_key_header: 'x-access-key',
    signature_header: 'x-signature',
    signature_algorithm: 'hmac-sha256',
    signature_encoding: 'hex',
    timestamp_header: 'x-timestamp',
    clock_skew_seconds: 300,
    signed_headers: ['host', 'x-timestamp'],
    validate_request_body: false,
    content_sha256_header: 'x-content-sha256',
    nonce_header: 'x-nonce',
    enforce_nonce: false,
    credentials: [
      {
        access_key_id: 'ak_default',
        secret_key: 'replace-with-strong-hmac-secret-key',
        consumer_id: null,
      },
    ],
  },
  summarize: (c) =>
    `${asString(c.signature_algorithm, 'hmac-sha256')} · ${arrLen(c.credentials)} creds · skew ${asNumber(c.clock_skew_seconds, 300)}s`,
  Form: HmacAuthForm,
};
