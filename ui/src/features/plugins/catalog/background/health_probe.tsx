import { Field, Input } from '../../../../components/ui';
import { NumberInput } from '../../editors';
import { asNumber, asString, type PluginDefinition, type PluginFormProps } from '../types';

function HealthProbeForm({ config, onChange }: PluginFormProps) {
  const listen = asString(config.listen, '0.0.0.0:8081');
  const livenessPath = asString(config.liveness_path, '/healthz');
  const readinessPath = asString(config.readiness_path, '/readyz');
  const checkIntervalMs = asNumber(config.check_interval_ms, 5000);
  const timeoutMs = asNumber(config.timeout_ms, 1000);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <Field label="Listen Socket Address" hint="host:port (e.g. 0.0.0.0:8081)" required>
          <Input
            value={listen}
            onChange={(e) => patch({ listen: e.target.value })}
            placeholder="0.0.0.0:8081"
            className="mono"
          />
        </Field>
        <div />
        <Field label="Liveness Path" hint="must start with / and differ from readiness" required>
          <Input
            value={livenessPath}
            onChange={(e) => patch({ liveness_path: e.target.value })}
            placeholder="/healthz"
            className="mono"
          />
        </Field>
        <Field label="Readiness Path" hint="must start with / and differ from liveness" required>
          <Input
            value={readinessPath}
            onChange={(e) => patch({ readiness_path: e.target.value })}
            placeholder="/readyz"
            className="mono"
          />
        </Field>
        <Field label="Check Interval (ms)" hint="100 – 60,000" required>
          <NumberInput
            value={checkIntervalMs}
            min={100}
            max={60000}
            onChange={(v) => patch({ check_interval_ms: v ?? 5000 })}
          />
        </Field>
        <Field label="Probe Timeout (ms)" hint={`100 – ${Math.min(30000, checkIntervalMs)}`} required>
          <NumberInput
            value={timeoutMs}
            min={100}
            max={Math.min(30000, checkIntervalMs)}
            onChange={(v) => patch({ timeout_ms: v ?? 1000 })}
          />
        </Field>
      </div>
    </div>
  );
}

export const healthProbePlugin: PluginDefinition = {
  kind: 'health_probe',
  name: 'Health Probe Server',
  phase: 'background',
  category: 'Observability',
  description: 'Dedicated HTTP /healthz and /readyz liveness endpoint on each Data Plane node',
  defaultId: 'node-health-probe',
  defaultConfig: {
    listen: '0.0.0.0:8081',
    liveness_path: '/healthz',
    readiness_path: '/readyz',
    check_interval_ms: 5000,
    timeout_ms: 1000,
  },
  summarize: (c) =>
    `${asString(c.listen, '0.0.0.0:8081')} · ${asString(c.liveness_path, '/healthz')} / ${asString(c.readiness_path, '/readyz')}`,
  Form: HealthProbeForm,
};
