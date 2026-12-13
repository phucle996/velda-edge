import { useMemo, useState } from 'react';
import { copyToClipboard } from '../../../../api/client';
import { toast } from 'sonner';
import { Calculator, ChevronDown, ChevronRight, Copy, Plus, X } from 'lucide-react';
import { Badge, Button, Field, Input, Select } from '../../../../components/ui';
import { SubSection } from '../../editors';
import { arrLen, asStringArray, type PluginDefinition, type PluginFormProps } from '../types';

const SHA256_K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

function sha256AsciiHex(ascii: string): string {
  const bytes = new TextEncoder().encode(ascii);
  const bitLen = bytes.length * 8;
  const totalLen = Math.ceil((bytes.length + 9) / 64) * 64;
  const buf = new Uint8Array(totalLen);
  buf.set(bytes);
  buf[bytes.length] = 0x80;
  const view = new DataView(buf.buffer);
  view.setUint32(totalLen - 8, Math.floor(bitLen / 0x100000000), false);
  view.setUint32(totalLen - 4, bitLen >>> 0, false);

  let h0 = 0x6a09e667;
  let h1 = 0xbb67ae85;
  let h2 = 0x3c6ef372;
  let h3 = 0xa54ff53a;
  let h4 = 0x510e527f;
  let h5 = 0x9b05688c;
  let h6 = 0x1f83d9ab;
  let h7 = 0x5be0cd19;

  const w = new Uint32Array(64);
  for (let off = 0; off < totalLen; off += 64) {
    for (let i = 0; i < 16; i++) w[i] = view.getUint32(off + i * 4, false);
    for (let i = 16; i < 64; i++) {
      const s0 = ((w[i - 15] >>> 7) | (w[i - 15] << 25)) ^ ((w[i - 15] >>> 18) | (w[i - 15] << 14)) ^ (w[i - 15] >>> 3);
      const s1 = ((w[i - 2] >>> 17) | (w[i - 2] << 15)) ^ ((w[i - 2] >>> 19) | (w[i - 2] << 13)) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
    }
    let a = h0, b = h1, c = h2, d = h3, e = h4, f = h5, g = h6, h = h7;
    for (let i = 0; i < 64; i++) {
      const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
      const ch = (e & f) ^ (~e & g);
      const t1 = (h + S1 + ch + SHA256_K[i] + w[i]) >>> 0;
      const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const t2 = (S0 + maj) >>> 0;
      h = g; g = f; f = e; e = (d + t1) >>> 0;
      d = c; c = b; b = a; a = (t1 + t2) >>> 0;
    }
    h0 = (h0 + a) >>> 0; h1 = (h1 + b) >>> 0; h2 = (h2 + c) >>> 0; h3 = (h3 + d) >>> 0;
    h4 = (h4 + e) >>> 0; h5 = (h5 + f) >>> 0; h6 = (h6 + g) >>> 0; h7 = (h7 + h) >>> 0;
  }

  return [h0, h1, h2, h3, h4, h5, h6, h7]
    .map((v) => v.toString(16).padStart(8, '0'))
    .join('');
}

function ja4FingerprintIdHex(ja4: string): string {
  const bytes = new TextEncoder().encode(ja4);
  let hash = 0xcbf29ce484222325n;
  const prime = 0x0100000001b3n;
  const mask = 0xffffffffffffffffn;
  for (const b of bytes) {
    hash = ((hash ^ BigInt(b)) * prime) & mask;
  }
  if (hash === 0n) hash = 1n;
  return `0x${hash.toString(16).padStart(16, '0')}`;
}

function isGrease(val: number): boolean {
  return (val & 0x0f0f) === 0x0a0a && (val >> 8) === (val & 0xff);
}

function parseHexU16List(raw: string): { values: number[]; invalid: string[] } {
  const tokens = raw
    .split(/[\s,;]+/)
    .map((t) => t.trim())
    .filter(Boolean);
  const values: number[] = [];
  const invalid: string[] = [];
  for (const tok of tokens) {
    const clean = tok.replace(/^0x/i, '');
    if (!/^[0-9a-fA-F]{1,4}$/.test(clean)) {
      invalid.push(tok);
      continue;
    }
    values.push(parseInt(clean, 16));
  }
  return { values, invalid };
}

function hex4(v: number): string {
  return v.toString(16).padStart(4, '0');
}

function pad2(v: number): string {
  return String(Math.min(v, 99)).padStart(2, '0');
}

function encodeAlpnPair(alpn: string): string {
  const trimmed = alpn.trim();
  if (!trimmed) return '00';
  const bytes = new TextEncoder().encode(trimmed);
  const first = bytes[0];
  const last = bytes[bytes.length - 1];
  const isAlnum = (b: number) =>
    (b >= 48 && b <= 57) || (b >= 65 && b <= 90) || (b >= 97 && b <= 122);
  if (isAlnum(first) && isAlnum(last)) {
    return String.fromCharCode(first, last);
  }
  return (first >> 4).toString(16) + (last & 0xf).toString(16);
}

const VER_LABELS: Record<string, string> = {
  '13': 'TLS 1.3',
  '12': 'TLS 1.2',
  '11': 'TLS 1.1',
  '10': 'TLS 1.0',
  s3: 'SSL 3.0',
  s2: 'SSL 2.0',
  '00': 'Unknown TLS',
};

function inspectJa4Entry(raw: string): { valid: boolean; summary: string; idHex?: string } {
  const s = raw.trim();
  if (/^0x[0-9a-fA-F]{1,16}$/i.test(s)) {
    const n = BigInt(s);
    if (n === 0n) return { valid: false, summary: 'ID cannot be 0' };
    return {
      valid: true,
      summary: '64-bit Velda JA4 ID',
      idHex: `0x${n.toString(16).padStart(16, '0')}`,
    };
  }
  if (s.length === 36 && s[10] === '_' && s[23] === '_' && /^[A-Za-z0-9_]+$/.test(s)) {
    const proto = s[0] === 'q' ? 'QUIC' : s[0] === 't' ? 'TCP' : s[0];
    const ver = VER_LABELS[s.slice(1, 3)] ?? `v${s.slice(1, 3)}`;
    const sni = s[3] === 'd' ? 'SNI' : s[3] === 'i' ? 'IP' : s[3];
    const ciphers = s.slice(4, 6);
    const exts = s.slice(6, 8);
    const alpn = s.slice(8, 10);
    return {
      valid: true,
      summary: `${proto} · ${ver} · ${sni} · ${ciphers}c/${exts}e · ALPN ${alpn}`,
      idHex: ja4FingerprintIdHex(s),
    };
  }
  return { valid: false, summary: 'Invalid format (need 36-char JA4 or 0x<hex>)' };
}

function Ja4FilterForm({ config, onChange }: PluginFormProps) {
  const deny = asStringArray(config.deny);
  const [draft, setDraft] = useState('');
  const [calcOpen, setCalcOpen] = useState(false);

  const [proto, setProto] = useState<'t' | 'q'>('t');
  const [tlsVer, setTlsVer] = useState('13');
  const [sniMode, setSniMode] = useState<'d' | 'i'>('d');
  const [alpn, setAlpn] = useState('h2');
  const [ciphersRaw, setCiphersRaw] = useState(
    '1301, 1302, 1303, c02b, c02f, c02c, c030, cca9, cca8, c013, c014, 009c, 009d, 002f, 0035',
  );
  const [extsRaw, setExtsRaw] = useState(
    '0000, 0017, ff01, 000a, 000b, 0023, 0010, 0005, 000d, 0012, 0033, 002d, 002b, 001b, 0015, 4469',
  );
  const [sigAlgsRaw, setSigAlgsRaw] = useState(
    '0403, 0804, 0401, 0503, 0805, 0501, 0806, 0601',
  );

  const addEntry = (rawValue: string) => {
    const clean = rawValue.trim();
    if (!clean) return;
    if (!deny.includes(clean)) {
      onChange({ ...config, deny: [...deny, clean] });
    }
  };

  const calculated = useMemo(() => {
    const cParsed = parseHexU16List(ciphersRaw);
    const eParsed = parseHexU16List(extsRaw);
    const sParsed = parseHexU16List(sigAlgsRaw);
    const invalid = [...cParsed.invalid, ...eParsed.invalid, ...sParsed.invalid];

    const ciphers = cParsed.values.filter((v) => !isGrease(v));
    const extsAll = eParsed.values.filter((v) => !isGrease(v));
    const greaseSkipped =
      cParsed.values.length - ciphers.length + (eParsed.values.length - extsAll.length);

    const alpnPair = encodeAlpnPair(alpn);
    const ja4a = `${proto}${tlsVer}${sniMode}${pad2(ciphers.length)}${pad2(extsAll.length)}${alpnPair}`;

    let ja4b = '000000000000';
    if (ciphers.length > 0) {
      const sorted = [...ciphers].sort((a, b) => a - b);
      ja4b = sha256AsciiHex(sorted.map(hex4).join(',')).slice(0, 12);
    }

    const ja4cExts = extsAll.filter((v) => v !== 0x0000 && v !== 0x0010).sort((a, b) => a - b);
    let ja4c = '000000000000';
    if (ja4cExts.length > 0 || sParsed.values.length > 0) {
      const extStr = ja4cExts.map(hex4).join(',');
      const sigStr = sParsed.values.length > 0 ? `_${sParsed.values.map(hex4).join(',')}` : '';
      ja4c = sha256AsciiHex(`${extStr}${sigStr}`).slice(0, 12);
    }

    const ja4 = `${ja4a}_${ja4b}_${ja4c}`;
    return {
      ja4,
      idHex: ja4FingerprintIdHex(ja4),
      cipherCount: ciphers.length,
      extCount: extsAll.length,
      greaseSkipped,
      invalid,
    };
  }, [proto, tlsVer, sniMode, alpn, ciphersRaw, extsRaw, sigAlgsRaw]);

  return (
    <div className="space-y-4">
      <Field
        label="Denied JA4 Fingerprints"
        hint="36-char JA4 string (e.g. t13d1516h2_8daaf6152771_e5627efa2ab1) or 0x<hex> ID"
        required
      >
        <div className="space-y-2.5">
          {deny.length > 0 && (
            <div className="space-y-1.5">
              {deny.map((entry) => {
                const info = inspectJa4Entry(entry);
                return (
                  <div
                    key={entry}
                    className="flex flex-wrap items-center justify-between gap-2 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/80 dark:bg-[#141619] px-3 py-2"
                  >
                    <div className="min-w-0 space-y-0.5">
                      <div className="mono text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] break-all">
                        {entry}
                      </div>
                      <div className="flex flex-wrap items-center gap-2 text-[11px]">
                        <span
                          className={
                            info.valid
                              ? 'text-slate-500 dark:text-[#8E95A5]'
                              : 'text-rose-600 dark:text-[#FF7383]'
                          }
                        >
                          {info.summary}
                        </span>
                        {info.idHex && (
                          <span className="mono text-[10.5px] text-slate-400 dark:text-[#6E7687]">
                            ID {info.idHex}
                          </span>
                        )}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={() => onChange({ ...config, deny: deny.filter((x) => x !== entry) })}
                      className="text-slate-400 hover:text-rose-500 p-1 cursor-pointer shrink-0"
                    >
                      <X className="w-3.5 h-3.5" />
                    </button>
                  </div>
                );
              })}
            </div>
          )}

          <div className="grid grid-cols-[minmax(0,1fr)_76px] gap-2 items-center">
            <Input
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  addEntry(draft);
                  setDraft('');
                }
              }}
              placeholder="t13d1516h2_8daaf6152771_e5627efa2ab1"
              className="mono"
            />
            <Button
              type="button"
              size="sm"
              className="w-full justify-center h-[34px]"
              onClick={() => {
                addEntry(draft);
                setDraft('');
              }}
            >
              <Plus className="w-3.5 h-3.5" /> Add
            </Button>
          </div>
        </div>
      </Field>

      <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619]/70 overflow-hidden">
        <button
          type="button"
          onClick={() => setCalcOpen((o) => !o)}
          className="w-full flex items-center justify-between gap-2 px-3.5 py-2.5 text-left hover:bg-slate-100/70 dark:hover:bg-[#1C2026] transition-colors cursor-pointer"
        >
          <div className="flex items-center gap-2 min-w-0">
            <Calculator className="w-4 h-4 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] shrink-0" />
            <div className="min-w-0">
              <div className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                JA4 Fingerprint Calculator
              </div>
              <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] truncate">
                Helper tool — compute a 36-char FoxIO JA4 string from TLS ClientHello parameters
              </div>
            </div>
          </div>
          {calcOpen ? (
            <ChevronDown className="w-4 h-4 text-slate-400 shrink-0" />
          ) : (
            <ChevronRight className="w-4 h-4 text-slate-400 shrink-0" />
          )}
        </button>

        {calcOpen && (
          <div className="p-3.5 pt-3 border-t border-[#DCE1E7] dark:border-[#2C3235] space-y-3.5">
            <div className="grid grid-cols-1 sm:grid-cols-4 gap-3">
              <Field label="Protocol">
                <Select value={proto} onChange={(e) => setProto(e.target.value as 't' | 'q')}>
                  <option value="t">t — TCP (TLS)</option>
                  <option value="q">q — QUIC (HTTP/3)</option>
                </Select>
              </Field>
              <Field label="TLS Version">
                <Select value={tlsVer} onChange={(e) => setTlsVer(e.target.value)}>
                  <option value="13">13 — TLS 1.3</option>
                  <option value="12">12 — TLS 1.2</option>
                  <option value="11">11 — TLS 1.1</option>
                  <option value="10">10 — TLS 1.0</option>
                  <option value="s3">s3 — SSL 3.0</option>
                  <option value="s2">s2 — SSL 2.0</option>
                  <option value="00">00 — Unknown</option>
                </Select>
              </Field>
              <Field label="SNI Type">
                <Select value={sniMode} onChange={(e) => setSniMode(e.target.value as 'd' | 'i')}>
                  <option value="d">d — Domain SNI</option>
                  <option value="i">i — IP / No SNI</option>
                </Select>
              </Field>
              <Field label="First ALPN" hint="blank = 00">
                <Input
                  value={alpn}
                  onChange={(e) => setAlpn(e.target.value)}
                  placeholder="h2 or http/1.1"
                  className="mono"
                />
              </Field>
            </div>

            <Field
              label="Cipher Suites (4-digit hex)"
              hint="Comma or space separated; GREASE auto-ignored & sorted ascending"
            >
              <Input
                value={ciphersRaw}
                onChange={(e) => setCiphersRaw(e.target.value)}
                placeholder="1301, 1302, 1303, c02b, c02f"
                className="mono text-xs"
              />
            </Field>

            <Field
              label="TLS Extensions (4-digit hex)"
              hint="GREASE ignored; SNI (0000) & ALPN (0010) counted in JA4_a, excluded from JA4_c"
            >
              <Input
                value={extsRaw}
                onChange={(e) => setExtsRaw(e.target.value)}
                placeholder="0000, 0017, ff01, 000a, 000b, 0010, 000d, 002b"
                className="mono text-xs"
              />
            </Field>

            <Field
              label="Signature Algorithms (4-digit hex, optional)"
              hint="Kept in wire order (not sorted) per FoxIO JA4 spec"
            >
              <Input
                value={sigAlgsRaw}
                onChange={(e) => setSigAlgsRaw(e.target.value)}
                placeholder="0403, 0804, 0401, 0503"
                className="mono text-xs"
              />
            </Field>

            {calculated.invalid.length > 0 && (
              <div className="text-[11px] text-rose-600 dark:text-[#FF7383] mono">
                Invalid hex tokens ignored: {calculated.invalid.join(', ')}
              </div>
            )}

            <SubSection
              title="Computed JA4 Result"
              actions={
                <div className="flex items-center gap-1.5">
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    onClick={() => {
                      void copyToClipboard(calculated.ja4);
                      toast.success('Copied JA4 string');
                    }}
                  >
                    <Copy className="w-3 h-3" /> Copy
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="primary"
                    onClick={() => {
                      addEntry(calculated.ja4);
                      toast.success('Added JA4 to deny list');
                    }}
                  >
                    <Plus className="w-3.5 h-3.5" /> Add to Deny List
                  </Button>
                </div>
              }
            >
              <div className="space-y-1.5">
                <div className="mono text-sm font-semibold text-[#24292E] dark:text-[#F0F2F5] break-all">
                  {calculated.ja4}
                </div>
                <div className="flex flex-wrap items-center gap-2 text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  <Badge tone="neutral" className="mono">
                    Velda ID {calculated.idHex}
                  </Badge>
                  <span>
                    {calculated.cipherCount} ciphers · {calculated.extCount} extensions
                    {calculated.greaseSkipped > 0 ? ` (${calculated.greaseSkipped} GREASE stripped)` : ''}
                  </span>
                </div>
              </div>
            </SubSection>
          </div>
        )}
      </div>
    </div>
  );
}

export const ja4FilterPlugin: PluginDefinition = {
  kind: 'ja4_filter',
  name: 'JA4 Fingerprint Filter',
  phase: 'pre_upstream',
  category: 'Security',
  description: 'Block automated clients matching TLS JA4 ClientHello fingerprints',
  defaultId: 'edge-ja4-filter',
  defaultConfig: {
    deny: ['t13d1516h2_8daaf6152771_e5627efa2ab1'],
  },
  summarize: (c) => `${arrLen(c.deny)} denied JA4 fingerprints`,
  Form: Ja4FilterForm,
};
