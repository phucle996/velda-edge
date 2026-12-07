import { useRef, useState } from 'react';
import { toast } from 'sonner';
import { FileCode2, Trash2, Upload } from 'lucide-react';
import { Badge, Button, Field, Select, Textarea } from '../../../../components/ui';
import { NumberInput, StringListEditor, SubSection } from '../../editors';
import {
  asNumber,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const BUILTIN_NAMES = new Set(['common_json_rest', 'built-in:common_json_rest', 'default']);
const MAX_DICT_BYTES = 512 * 1024;

type DictMode = 'none' | 'builtin' | 'custom';

function detectDictMode(raw: string): DictMode {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.toLowerCase() === 'null') return 'none';
  if (BUILTIN_NAMES.has(trimmed.toLowerCase())) return 'builtin';
  return 'custom';
}

function bytesToBase64(bytes: Uint8Array): string {
  const chunks: string[] = [];
  const step = 0x8000;
  for (let i = 0; i < bytes.length; i += step) {
    chunks.push(String.fromCharCode(...bytes.subarray(i, i + step)));
  }
  return btoa(chunks.join(''));
}

function estimateBase64Bytes(b64: string): number {
  const clean = b64.trim();
  if (!clean) return 0;
  const padding = clean.endsWith('==') ? 2 : clean.endsWith('=') ? 1 : 0;
  return Math.max(0, Math.floor((clean.length * 3) / 4) - padding);
}

function formatByteSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  return `${(bytes / 1024).toFixed(1)} KiB`;
}

function ResponseCompressionForm({ config, onChange }: PluginFormProps) {
  const algorithms = asStringArray(config.algorithms);
  const minLengthBytes = asNumber(config.min_length_bytes, 1024);
  const gzipLevel = asNumber(config.gzip_level, 4);
  const brotliLevel = asNumber(config.brotli_level, 4);
  const zstdLevel = asNumber(config.zstd_level, 3);
  const zstdDict = typeof config.zstd_dict === 'string' ? config.zstd_dict : '';
  const contentTypes = asStringArray(config.content_types);

  const [dictMode, setDictMode] = useState<DictMode>(() => detectDictMode(zstdDict));
  const [uploadedName, setUploadedName] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const effectiveMode: DictMode =
    zstdDict.trim() !== '' ? detectDictMode(zstdDict) : dictMode;

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const handleDictModeChange = (nextMode: DictMode) => {
    setDictMode(nextMode);
    if (nextMode === 'none') {
      setUploadedName(null);
      patch({ zstd_dict: null });
    } else if (nextMode === 'builtin') {
      setUploadedName(null);
      patch({ zstd_dict: 'built-in:common_json_rest' });
    } else {
      if (detectDictMode(zstdDict) !== 'custom') {
        patch({ zstd_dict: null });
      }
    }
  };

  const handleFileUpload = async (file: File | undefined) => {
    if (!file) return;
    if (file.size === 0) {
      toast.error('Dictionary file is empty');
      return;
    }
    if (file.size > MAX_DICT_BYTES) {
      toast.error(`Dictionary file exceeds ${MAX_DICT_BYTES / 1024} KiB limit`);
      return;
    }
    try {
      const buf = await file.arrayBuffer();
      const encoded = bytesToBase64(new Uint8Array(buf));
      setUploadedName(file.name);
      setDictMode('custom');
      patch({ zstd_dict: encoded });
      toast.success(`Loaded ${file.name} (${formatByteSize(file.size)})`);
    } catch {
      toast.error('Failed to read dictionary file');
    }
  };

  const customBytes = effectiveMode === 'custom' ? estimateBase64Bytes(zstdDict) : 0;

  return (
    <div className="space-y-4">
      <Field
        label="Algorithms (priority order)"
        hint="Allowed: zstd, br (brotli), gzip, deflate"
        required
      >
        <StringListEditor
          value={algorithms}
          placeholder="zstd"
          onChange={(v) => patch({ algorithms: v.map((a) => a.toLowerCase()) })}
        />
      </Field>

      <Field label="Minimum Length (bytes)" hint="64 – 10,485,760" required>
        <NumberInput
          value={minLengthBytes}
          min={64}
          max={10485760}
          onChange={(v) => patch({ min_length_bytes: v ?? 1024 })}
        />
      </Field>

      <SubSection title="Per-Codec Compression Levels">
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
          <Field label="Gzip Level" hint="1 – 9" required>
            <NumberInput
              value={gzipLevel}
              min={1}
              max={9}
              onChange={(v) => patch({ gzip_level: v ?? 4 })}
            />
          </Field>
          <Field label="Brotli Level" hint="0 – 11" required>
            <NumberInput
              value={brotliLevel}
              min={0}
              max={11}
              onChange={(v) => patch({ brotli_level: v ?? 4 })}
            />
          </Field>
          <Field label="Zstd Level" hint="1 – 22" required>
            <NumberInput
              value={zstdLevel}
              min={1}
              max={22}
              onChange={(v) => patch({ zstd_level: v ?? 3 })}
            />
          </Field>
        </div>
      </SubSection>

      <SubSection
        title="Zstd Dictionary (Optional)"
        description="Pre-trained Zstd dictionary for higher compression ratios on small JSON/REST payloads."
      >
        <Field label="Dictionary Source">
          <Select
            value={effectiveMode}
            onChange={(e) => handleDictModeChange(e.target.value as DictMode)}
          >
            <option value="none">None — Standard dictionary-less Zstd</option>
            <option value="builtin">Built-in — common_json_rest (16 KiB REST/JSON)</option>
            <option value="custom">Custom — Upload .dict / .zdict file or paste Base64</option>
          </Select>
        </Field>

        {effectiveMode === 'custom' && (
          <div className="space-y-3">
            <input
              ref={fileInputRef}
              type="file"
              accept=".dict,.zdict,.bin,*/*"
              className="hidden"
              onChange={(e) => {
                void handleFileUpload(e.target.files?.[0]);
                e.target.value = '';
              }}
            />

            <div className="flex flex-wrap items-center justify-between gap-2 rounded border border-dashed border-[#CBD2DC] dark:border-[#353B45] bg-white dark:bg-[#181B1F] px-3 py-2.5">
              <div className="flex items-center gap-2 min-w-0">
                <FileCode2 className="w-4 h-4 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] shrink-0" />
                {zstdDict ? (
                  <div className="flex flex-wrap items-center gap-2 min-w-0">
                    <span className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                      {uploadedName ?? 'Custom Zstd dictionary'}
                    </span>
                    <Badge tone="emerald">{formatByteSize(customBytes)}</Badge>
                  </div>
                ) : (
                  <span className="text-xs text-slate-500 dark:text-[#8E95A5]">
                    Upload a binary dictionary trained with zstd --train (max 512 KiB)
                  </span>
                )}
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                <Button
                  type="button"
                  size="sm"
                  variant="secondary"
                  onClick={() => fileInputRef.current?.click()}
                >
                  <Upload className="w-3.5 h-3.5" /> {zstdDict ? 'Replace File' : 'Upload .dict'}
                </Button>
                {zstdDict && (
                  <Button
                    type="button"
                    size="sm"
                    variant="danger"
                    onClick={() => {
                      setUploadedName(null);
                      patch({ zstd_dict: null });
                    }}
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </Button>
                )}
              </div>
            </div>

            <Field label="Base64 Dictionary Payload" hint="Auto-filled on file upload or paste directly">
              <Textarea
                rows={3}
                value={zstdDict}
                onChange={(e) => {
                  setUploadedName(null);
                  patch({ zstd_dict: e.target.value.trim() || null });
                }}
                placeholder="Paste standard base64-encoded dictionary bytes…"
                className="mono text-xs"
              />
            </Field>
          </div>
        )}
      </SubSection>

      <Field label="Compressible Content-Type Prefixes" required>
        <StringListEditor
          value={contentTypes}
          placeholder="application/json"
          onChange={(v) => patch({ content_types: v })}
        />
      </Field>
    </div>
  );
}

export const responseCompressionPlugin: PluginDefinition = {
  kind: 'response_compression',
  name: 'Response Compression',
  phase: 'post_response',
  category: 'Transform',
  description: 'On-the-fly zstd, brotli, gzip, and deflate response payload compression',
  defaultId: 'edge-compression',
  defaultConfig: {
    algorithms: ['zstd', 'br', 'gzip'],
    min_length_bytes: 1024,
    gzip_level: 4,
    brotli_level: 4,
    zstd_level: 3,
    zstd_dict: null,
    content_types: ['text/', 'application/json', 'application/javascript', 'image/svg+xml'],
  },
  summarize: (c) => {
    const algs = asStringArray(c.algorithms);
    const dictRaw = asString(c.zstd_dict);
    const dictTag = dictRaw
      ? detectDictMode(dictRaw) === 'builtin'
        ? ' · dict:builtin'
        : ' · dict:custom'
      : '';
    return `${algs.length ? algs.join('/') : 'zstd'} · >= ${asNumber(c.min_length_bytes, 1024)}B${dictTag}`;
  },
  Form: ResponseCompressionForm,
};
