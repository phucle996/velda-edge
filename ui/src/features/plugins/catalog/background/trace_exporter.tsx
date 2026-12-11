import { Plus, Trash2 } from 'lucide-react';
import { Button, Field, Input } from '../../../../components/ui';
import { EtpPicker, NumberInput, SubSection } from '../../editors';
import {
  asNumber,
  asRecord,
  asString,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const ALLOWED_ETP_KINDS = ['otlp'] as const;

function makeDefaultTraceTarget(etpId = ''): Record<string, unknown> {
  return {
    etp_id: etpId,
    etp_kind: 'otlp',
    service_name: 'velda-edge',
    flush_interval_ms: 1000,
    max_batch_size: 1000,
    request_timeout_ms: 5000,
  };
}

function TraceExporterForm({ config, onChange, etps }: PluginFormProps) {
  const targets = Array.isArray(config.targets)
    ? config.targets.map((t) => asRecord(t))
    : [];

  const setTargets = (next: Record<string, unknown>[]) => onChange({ ...config, targets: next });

  const patchTarget = (idx: number, delta: Partial<Record<string, unknown>>) => {
    const next = [...targets];
    next[idx] = { ...next[idx], ...delta };
    setTargets(next);
  };

  const addTarget = () => {
    const firstOtlp = etps.find((e) => e.enabled !== false && e.kind === 'otlp');
    setTargets([...targets, makeDefaultTraceTarget(firstOtlp?.id ?? '')]);
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-xs text-slate-500 dark:text-[#8E95A5]">
          Export W3C TraceContext spans in batches to one or more OTLP ETP transports (Tempo, Jaeger, OTel Collector).
        </div>
        <Button type="button" size="sm" onClick={addTarget}>
          <Plus className="w-3.5 h-3.5" /> Add OTLP Target
        </Button>
      </div>

      <div className="space-y-3">
        {targets.map((target, idx) => (
          <SubSection
            key={idx}
            title={`OTLP Target #${idx + 1}`}
            actions={
              targets.length > 1 ? (
                <Button
                  type="button"
                  size="sm"
                  variant="danger"
                  onClick={() => setTargets(targets.filter((_, i) => i !== idx))}
                >
                  <Trash2 className="w-3 h-3" /> Remove
                </Button>
              ) : undefined
            }
          >
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <EtpPicker
                label="OTLP ETP Transport"
                value={typeof target.etp_id === 'string' ? target.etp_id : null}
                etps={etps}
                allowedKinds={ALLOWED_ETP_KINDS}
                required
                onChange={(id, selected) =>
                  patchTarget(idx, {
                    etp_id: id ?? '',
                    etp_kind: selected?.kind ?? 'otlp',
                  })
                }
              />
              <Field label="Service Name" required>
                <Input
                  value={asString(target.service_name, 'velda-edge')}
                  onChange={(e) => patchTarget(idx, { service_name: e.target.value })}
                  placeholder="velda-edge"
                  className="mono"
                />
              </Field>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
              <Field label="Flush Interval (ms)" hint="10 – 60,000">
                <NumberInput
                  value={asNumber(target.flush_interval_ms, 1000)}
                  min={10}
                  max={60000}
                  onChange={(v) => patchTarget(idx, { flush_interval_ms: v ?? 1000 })}
                />
              </Field>
              <Field label="Max Batch Size" hint="1 – 10,000">
                <NumberInput
                  value={asNumber(target.max_batch_size, 1000)}
                  min={1}
                  max={10000}
                  onChange={(v) => patchTarget(idx, { max_batch_size: v ?? 1000 })}
                />
              </Field>
              <Field label="Request Timeout (ms)" hint="100 – 60,000">
                <NumberInput
                  value={asNumber(target.request_timeout_ms, 5000)}
                  min={100}
                  max={60000}
                  onChange={(v) => patchTarget(idx, { request_timeout_ms: v ?? 5000 })}
                />
              </Field>
            </div>
          </SubSection>
        ))}
      </div>
    </div>
  );
}

export const traceExporterPlugin: PluginDefinition = {
  kind: 'trace_exporter',
  name: 'Trace Exporter',
  phase: 'background',
  category: 'Observability',
  description: 'Distributed OTLP trace span batch exporter to Tempo / Jaeger via OTLP ETP',
  defaultId: 'obs-traces',
  allowedEtpKinds: ALLOWED_ETP_KINDS,
  etpRequired: true,
  defaultConfig: {
    targets: [makeDefaultTraceTarget('')],
  },
  summarize: (c) => {
    if (!Array.isArray(c.targets) || c.targets.length === 0) return '0 targets';
    const labels = c.targets
      .map((t) => {
        const r = asRecord(t);
        return asString(r.etp_id, 'otlp');
      })
      .slice(0, 3);
    return `${c.targets.length} target${c.targets.length > 1 ? 's' : ''} → ${labels.join(', ')}`;
  },
  Form: TraceExporterForm,
};
