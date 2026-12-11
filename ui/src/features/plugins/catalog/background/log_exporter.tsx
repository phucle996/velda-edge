import { Plus, Trash2 } from 'lucide-react';
import { Badge, Button, Field, Input, Select } from '../../../../components/ui';
import { EtpPicker, KvMapEditor, NumberInput, SubSection } from '../../editors';
import {
  asNumber,
  asOptionalNumber,
  asRecord,
  asString,
  asStringMap,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const ALLOWED_ETP_KINDS = [
  'clickhouse',
  'elasticsearch',
  'loki',
  's3',
  'kafka',
  'otlp',
] as const;

function LogExporterForm({ config, onChange, etps }: PluginFormProps) {
  const targets = Array.isArray(config.targets)
    ? config.targets.map((t) => asRecord(t))
    : [];

  const setTargets = (next: Record<string, unknown>[]) => onChange({ ...config, targets: next });

  const updateTarget = (idx: number, nextTarget: Record<string, unknown>) => {
    const next = [...targets];
    next[idx] = nextTarget;
    setTargets(next);
  };

  const patchTarget = (idx: number, delta: Partial<Record<string, unknown>>) => {
    const cur = { ...targets[idx], ...delta };
    for (const [k, v] of Object.entries(cur)) {
      if (v === undefined) delete cur[k];
    }
    updateTarget(idx, cur);
  };

  const addLocalTarget = () => {
    setTargets([
      ...targets,
      {
        mode: 'local',
        target: 'stdout',
        format: 'json',
        flush_interval_ms: 1000,
        max_batch_size: 1000,
      },
    ]);
  };

  const makeEtpTarget = (selected?: { id: string; kind: string }): Record<string, unknown> => ({
    mode: 'etp',
    etp_id: selected?.id ?? '',
    ...(selected ? { etp_kind: selected.kind } : {}),
    flush_interval_ms: selected?.kind === 's3' ? 10000 : 1000,
    ...(selected?.kind === 'kafka' ? { topic: 'velda-access-logs' } : {}),
  });

  const addEtpTarget = () => {
    const firstEtp = etps.find(
      (e) => e.enabled !== false && (ALLOWED_ETP_KINDS as readonly string[]).includes(e.kind),
    );
    setTargets([...targets, makeEtpTarget(firstEtp)]);
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-xs text-slate-500 dark:text-[#8E95A5]">
          At least one export target is required. Fan-out simultaneously to local files/stdout and ETP sinks.
        </div>
        <div className="flex items-center gap-2">
          <Button type="button" size="sm" variant="secondary" onClick={addLocalTarget}>
            <Plus className="w-3.5 h-3.5" /> Add Local Target
          </Button>
          <Button type="button" size="sm" onClick={addEtpTarget}>
            <Plus className="w-3.5 h-3.5" /> Add ETP Target
          </Button>
        </div>
      </div>

      <div className="space-y-3">
        {targets.map((target, idx) => {
          const mode = asString(target.mode, 'local');
          const etpId = typeof target.etp_id === 'string' ? target.etp_id : '';
          const matchedEtp = etps.find((e) => e.id === etpId);
          const resolvedKind = matchedEtp?.kind ?? asString(target.etp_kind);

          return (
            <SubSection
              key={idx}
              title={`Target #${idx + 1} — ${mode === 'etp' ? 'ETP Sink' : 'Local Sink'}`}
              actions={
                <div className="flex items-center gap-2">
                  {mode === 'etp' && resolvedKind && <Badge tone="purple">{resolvedKind}</Badge>}
                  {targets.length > 1 && (
                    <Button
                      type="button"
                      size="sm"
                      variant="danger"
                      onClick={() => setTargets(targets.filter((_, i) => i !== idx))}
                    >
                      <Trash2 className="w-3 h-3" /> Remove
                    </Button>
                  )}
                </div>
              }
            >
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                <Field label="Target Mode" required>
                  <Select
                    value={mode}
                    onChange={(e) => {
                      const nextMode = e.target.value;
                      if (nextMode === 'local') {
                        updateTarget(idx, {
                          mode: 'local',
                          target: 'stdout',
                          format: 'json',
                          flush_interval_ms: 1000,
                          max_batch_size: 1000,
                        });
                      } else {
                        const firstEtp = etps.find(
                          (x) =>
                            x.enabled !== false &&
                            (ALLOWED_ETP_KINDS as readonly string[]).includes(x.kind),
                        );
                        updateTarget(idx, makeEtpTarget(firstEtp));
                      }
                    }}
                  >
                    <option value="local">local — stdout / stderr / file path</option>
                    <option value="etp">etp — Remote ETP Transport</option>
                  </Select>
                </Field>

                {mode === 'local' ? (
                  <Field label="Format" required>
                    <Select
                      value={asString(target.format, 'json')}
                      onChange={(e) => patchTarget(idx, { format: e.target.value })}
                    >
                      <option value="json">json</option>
                      <option value="text">text</option>
                      <option value="clf">clf (Common Log Format)</option>
                    </Select>
                  </Field>
                ) : (
                  <EtpPicker
                    label="Log Sink ETP Transport"
                    value={etpId || null}
                    etps={etps}
                    allowedKinds={ALLOWED_ETP_KINDS}
                    required
                    onChange={(id, selected) => {
                      if (selected && selected.kind !== resolvedKind) {
                        updateTarget(idx, makeEtpTarget(selected));
                      } else {
                        patchTarget(idx, {
                          etp_id: id ?? '',
                          etp_kind: selected?.kind ?? undefined,
                        });
                      }
                    }}
                  />
                )}
              </div>

              {mode === 'local' ? (
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                  <Field label="Output Target" hint="stdout, stderr, or /abs/path.log" required>
                    <Input
                      value={asString(target.target, 'stdout')}
                      onChange={(e) => patchTarget(idx, { target: e.target.value })}
                      placeholder="stdout"
                      className="mono"
                    />
                  </Field>
                  <Field label="Flush Interval (ms)" hint="50 – 60,000" required>
                    <NumberInput
                      value={asNumber(target.flush_interval_ms, 1000)}
                      min={50}
                      max={60000}
                      onChange={(v) => patchTarget(idx, { flush_interval_ms: v ?? 1000 })}
                    />
                  </Field>
                  <Field label="Max Batch Size" hint="1 – 10,000" required>
                    <NumberInput
                      value={asNumber(target.max_batch_size, 1000)}
                      min={1}
                      max={10000}
                      onChange={(v) => patchTarget(idx, { max_batch_size: v ?? 1000 })}
                    />
                  </Field>
                </div>
              ) : (
                <div className="space-y-4">
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                    <Field
                      label="Flush Interval (ms)"
                      hint={
                        resolvedKind === 'elasticsearch'
                          ? '10 – 60,000'
                          : resolvedKind === 's3'
                            ? '100 – 600,000'
                            : '100 – 60,000'
                      }
                    >
                      <NumberInput
                        value={asOptionalNumber(target.flush_interval_ms)}
                        min={resolvedKind === 'elasticsearch' ? 10 : 100}
                        max={resolvedKind === 's3' ? 600000 : 60000}
                        placeholder={resolvedKind === 's3' ? '10000' : '1000'}
                        onChange={(v) => patchTarget(idx, { flush_interval_ms: v })}
                      />
                    </Field>
                    <Field
                      label="Request Timeout (ms)"
                      hint={
                        resolvedKind === 'elasticsearch' || resolvedKind === 's3'
                          ? '100 – 120,000'
                          : '100 – 60,000'
                      }
                    >
                      <NumberInput
                        value={asOptionalNumber(target.request_timeout_ms)}
                        min={100}
                        max={resolvedKind === 'elasticsearch' || resolvedKind === 's3' ? 120000 : 60000}
                        placeholder={resolvedKind === 's3' ? '10000' : '5000'}
                        onChange={(v) => patchTarget(idx, { request_timeout_ms: v })}
                      />
                    </Field>
                    {resolvedKind === 'elasticsearch' || resolvedKind === 's3' ? (
                      <Field label="Max Drain Batches" hint="1 – 4,096">
                        <NumberInput
                          value={asOptionalNumber(target.max_drain_batches)}
                          min={1}
                          max={4096}
                          placeholder={resolvedKind === 's3' ? '256' : '64'}
                          onChange={(v) => patchTarget(idx, { max_drain_batches: v })}
                        />
                      </Field>
                    ) : (
                      <Field
                        label="Max Batch Size"
                        hint={
                          resolvedKind === 'clickhouse' || resolvedKind === 'kafka'
                            ? '1 – 50,000'
                            : '1 – 10,000'
                        }
                      >
                        <NumberInput
                          value={asOptionalNumber(target.max_batch_size)}
                          min={1}
                          max={resolvedKind === 'clickhouse' || resolvedKind === 'kafka' ? 50000 : 10000}
                          placeholder={resolvedKind === 'clickhouse' || resolvedKind === 'kafka' ? '8000' : '1000'}
                          onChange={(v) => patchTarget(idx, { max_batch_size: v })}
                        />
                      </Field>
                    )}
                  </div>

                  {resolvedKind === 'clickhouse' && (
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                      <Field label="Database" hint="optional ClickHouse database">
                        <Input
                          value={asString(target.database)}
                          onChange={(e) => patchTarget(idx, { database: e.target.value || undefined })}
                          placeholder="default"
                          className="mono"
                        />
                      </Field>
                      <Field label="Wire Format">
                        <Select
                          value={asString(target.format, 'row_binary')}
                          onChange={(e) => patchTarget(idx, { format: e.target.value })}
                        >
                          <option value="row_binary">row_binary (fastest)</option>
                          <option value="json_each_row">json_each_row</option>
                        </Select>
                      </Field>
                    </div>
                  )}

                  {resolvedKind === 'elasticsearch' && (
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                      <Field label="Index Name">
                        <Input
                          value={asString(target.index)}
                          onChange={(e) => patchTarget(idx, { index: e.target.value || undefined })}
                          placeholder="velda-access-logs"
                          className="mono"
                        />
                      </Field>
                      <Field label="Bulk Op Type">
                        <Select
                          value={asString(target.op_type, 'create')}
                          onChange={(e) => patchTarget(idx, { op_type: e.target.value })}
                        >
                          <option value="create">create (append-only data stream)</option>
                          <option value="index">index</option>
                        </Select>
                      </Field>
                      <Field label="Ingest Pipeline (optional)">
                        <Input
                          value={asString(target.pipeline)}
                          onChange={(e) => patchTarget(idx, { pipeline: e.target.value || undefined })}
                          placeholder="velda-enrich"
                          className="mono"
                        />
                      </Field>
                      <Field label="Compression">
                        <Select
                          value={asString(target.compression, 'gzip')}
                          onChange={(e) => patchTarget(idx, { compression: e.target.value })}
                        >
                          <option value="gzip">gzip</option>
                          <option value="none">none</option>
                        </Select>
                      </Field>
                    </div>
                  )}

                  {resolvedKind === 'loki' && (
                    <div className="space-y-4">
                      <Field label="Service Name">
                        <Input
                          value={asString(target.service_name, 'velda-edge')}
                          onChange={(e) =>
                            patchTarget(idx, { service_name: e.target.value || undefined })
                          }
                          placeholder="velda-edge"
                          className="mono"
                        />
                      </Field>
                      <Field label="Static Stream Labels" hint="Loki label keys [A-Za-z_][A-Za-z0-9_]* with non-empty values">
                        <KvMapEditor
                          value={asStringMap(target.labels)}
                          keyPlaceholder="env"
                          valPlaceholder="prod (required)"
                          requireValue
                          onChange={(m) => patchTarget(idx, { labels: m })}
                        />
                      </Field>
                    </div>
                  )}

                  {resolvedKind === 'otlp' && (
                    <Field label="OTLP Service Name">
                      <Input
                        value={asString(target.service_name, 'velda-edge')}
                        onChange={(e) =>
                          patchTarget(idx, { service_name: e.target.value || undefined })
                        }
                        placeholder="velda-edge"
                        className="mono"
                      />
                    </Field>
                  )}

                  {resolvedKind === 's3' && (
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                      <Field label="Object Key Prefix">
                        <Input
                          value={asString(target.prefix, 'velda-logs')}
                          onChange={(e) => patchTarget(idx, { prefix: e.target.value || undefined })}
                          placeholder="velda-logs"
                          className="mono"
                        />
                      </Field>
                      <Field label="Compression">
                        <Select
                          value={asString(target.compression, 'zstd')}
                          onChange={(e) => patchTarget(idx, { compression: e.target.value })}
                        >
                          <option value="zstd">zstd</option>
                          <option value="gzip">gzip</option>
                          <option value="none">none</option>
                        </Select>
                      </Field>
                    </div>
                  )}

                  {resolvedKind === 'kafka' && (
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                      <Field label="Kafka Topic" required>
                        <Input
                          value={asString(target.topic)}
                          onChange={(e) => patchTarget(idx, { topic: e.target.value })}
                          placeholder="velda.access.logs"
                          className="mono"
                        />
                      </Field>
                      <Field label="Message Format">
                        <Select
                          value={asString(target.format, 'json')}
                          onChange={(e) => patchTarget(idx, { format: e.target.value })}
                        >
                          <option value="json">json</option>
                          <option value="text">text</option>
                          <option value="binary">binary</option>
                        </Select>
                      </Field>
                      <Field label="Compression">
                        <Select
                          value={asString(target.compression, 'zstd')}
                          onChange={(e) => patchTarget(idx, { compression: e.target.value })}
                        >
                          <option value="zstd">zstd</option>
                          <option value="gzip">gzip</option>
                          <option value="none">none</option>
                        </Select>
                      </Field>
                      <Field label="Required Acks">
                        <Select
                          value={asString(target.acks, 'leader')}
                          onChange={(e) => patchTarget(idx, { acks: e.target.value })}
                        >
                          <option value="leader">leader (1)</option>
                          <option value="all">all (-1)</option>
                          <option value="none">none (0)</option>
                        </Select>
                      </Field>
                      <Field label="Partitioner">
                        <Select
                          value={asString(target.partitioner, 'round_robin')}
                          onChange={(e) => patchTarget(idx, { partitioner: e.target.value })}
                        >
                          <option value="round_robin">round_robin</option>
                          <option value="route_id">route_id</option>
                          <option value="peer_ip">peer_ip</option>
                        </Select>
                      </Field>
                      <Field label="Metadata Refresh (ms)" hint="1,000 – 3,600,000">
                        <NumberInput
                          value={asOptionalNumber(target.metadata_refresh_ms)}
                          min={1000}
                          max={3600000}
                          placeholder="300000"
                          onChange={(v) => patchTarget(idx, { metadata_refresh_ms: v })}
                        />
                      </Field>
                    </div>
                  )}
                </div>
              )}
            </SubSection>
          );
        })}
      </div>
    </div>
  );
}

export const logExporterPlugin: PluginDefinition = {
  kind: 'log_exporter',
  name: 'Log Exporter',
  phase: 'background',
  category: 'Observability',
  description: 'Zero-alloc background access log shipper (Local stdout/file + ClickHouse, ES, Loki, S3, Kafka, OTLP via ETP)',
  defaultId: 'obs-logs',
  allowedEtpKinds: ALLOWED_ETP_KINDS,
  defaultConfig: {
    targets: [
      {
        mode: 'local',
        target: 'stdout',
        format: 'json',
        flush_interval_ms: 1000,
        max_batch_size: 1000,
      },
    ],
  },
  summarize: (c) => {
    if (!Array.isArray(c.targets) || c.targets.length === 0) return '0 targets';
    const labels = c.targets
      .map((t) => {
        const r = asRecord(t);
        return asString(r.etp_id) || asString(r.target) || asString(r.mode, 'target');
      })
      .slice(0, 3);
    return `${c.targets.length} target${c.targets.length > 1 ? 's' : ''} → ${labels.join(', ')}`;
  },
  Form: LogExporterForm,
};
