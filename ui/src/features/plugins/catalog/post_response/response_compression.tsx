import { Field, Input } from '../../../../components/ui';
import { NumberInput, StringListEditor, SubSection } from '../../editors';
import {
  asNumber,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

function ResponseCompressionForm({ config, onChange }: PluginFormProps) {
  const algorithms = asStringArray(config.algorithms);
  const minLengthBytes = asNumber(config.min_length_bytes, 1024);
  const gzipLevel = asNumber(config.gzip_level, 4);
  const brotliLevel = asNumber(config.brotli_level, 4);
  const zstdLevel = asNumber(config.zstd_level, 3);
  const zstdDict = typeof config.zstd_dict === 'string' ? config.zstd_dict : '';
  const contentTypes = asStringArray(config.content_types);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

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

      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <Field label="Minimum Length (bytes)" hint="64 – 10,485,760" required>
          <NumberInput
            value={minLengthBytes}
            min={64}
            max={10485760}
            onChange={(v) => patch({ min_length_bytes: v ?? 1024 })}
          />
        </Field>
        <Field
          label="Zstd Dictionary (optional)"
          hint="Use `built-in:common_json_rest` or base64 dictionary"
        >
          <Input
            value={zstdDict}
            onChange={(e) => patch({ zstd_dict: e.target.value.trim() || null })}
            placeholder="built-in:common_json_rest"
            className="mono"
          />
        </Field>
      </div>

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
    return `${algs.length ? algs.join('/') : 'zstd'} · >= ${asNumber(c.min_length_bytes, 1024)}B${asString(c.zstd_dict) ? ' · dict' : ''}`;
  },
  Form: ResponseCompressionForm,
};
