import { Plus, Trash2 } from 'lucide-react';
import { Badge, Button, Field, Input, Select } from '../../../../components/ui';
import { EtpPicker, NumberInput, StringListEditor, SubSection, ToggleRow } from '../../editors';
import {
  asBool,
  asNumber,
  asOptionalNumber,
  asRecord,
  asString,
  asStringArray,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const ALLOWED_ETP_KINDS = ['otlp', 'statsd'] as const;

function makeDefaultPullTarget(): Record<string, unknown> {
  return {
    mode: 'pull',
    listen: '0.0.0.0:9100',
    path: '/metrics',
    protocol: 'http',
    scrape: {
      timeout_ms: 5000,
      max_concurrency: 16,
      max_buffer_size_kb: 512,
    },
    tls: {
      mode: 'none',
      cert_file: null,
      key_file: null,
      client_ca_file: null,
    },
    cors: {
      enabled: false,
      allow_origins: [],
      allow_methods: ['GET'],
      allow_headers: [],
    },
    auth: {
      mode: 'none',
      token: null,
      username: null,
      password: null,
    },
  };
}

function MetricsExporterForm({ config, onChange, etps }: PluginFormProps) {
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

  const addPullTarget = () => {
    setTargets([...targets, makeDefaultPullTarget()]);
  };

  const makePushTarget = (selected?: { id: string; kind: string }): Record<string, unknown> => ({
    mode: 'push',
    etp_id: selected?.id ?? '',
    ...(selected ? { etp_kind: selected.kind } : {}),
    interval_secs: selected?.kind === 'statsd' ? 2 : 15,
  });

  const addPushTarget = () => {
    const firstEtp = etps.find(
      (e) => e.enabled !== false && (ALLOWED_ETP_KINDS as readonly string[]).includes(e.kind),
    );
    setTargets([...targets, makePushTarget(firstEtp)]);
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-xs text-slate-500 dark:text-[#8E95A5]">
          Combine Prometheus pull endpoints and ETP push exporters (OTLP / StatsD).
        </div>
        <div className="flex items-center gap-2">
          <Button type="button" size="sm" variant="secondary" onClick={addPullTarget}>
            <Plus className="w-3.5 h-3.5" /> Add Pull Target
          </Button>
          <Button type="button" size="sm" onClick={addPushTarget}>
            <Plus className="w-3.5 h-3.5" /> Add ETP Push Target
          </Button>
        </div>
      </div>

      <div className="space-y-3">
        {targets.map((target, idx) => {
          const mode = asString(target.mode, 'pull');
          const etpId = typeof target.etp_id === 'string' ? target.etp_id : '';
          const matchedEtp = etps.find((e) => e.id === etpId);
          const resolvedKind = matchedEtp?.kind ?? asString(target.etp_kind);

          const scrape = asRecord(target.scrape);
          const tls = asRecord(target.tls);
          const cors = asRecord(target.cors);
          const auth = asRecord(target.auth);
          const tlsMode = asString(tls.mode, 'none');
          const authMode = asString(auth.mode, 'none');

          return (
            <SubSection
              key={idx}
              title={`Target #${idx + 1} — ${mode === 'push' ? 'ETP Push Exporter' : 'Prometheus Pull Endpoint'}`}
              actions={
                <div className="flex items-center gap-2">
                  {mode === 'push' && resolvedKind && <Badge tone="purple">{resolvedKind}</Badge>}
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
                      if (e.target.value === 'pull') {
                        updateTarget(idx, makeDefaultPullTarget());
                      } else {
                        const firstEtp = etps.find(
                          (x) =>
                            x.enabled !== false &&
                            (ALLOWED_ETP_KINDS as readonly string[]).includes(x.kind),
                        );
                        updateTarget(idx, makePushTarget(firstEtp));
                      }
                    }}
                  >
                    <option value="pull">pull — Prometheus HTTP/HTTPS scrape endpoint</option>
                    <option value="push">push — OTLP or StatsD via ETP</option>
                  </Select>
                </Field>

                {mode === 'push' ? (
                  <EtpPicker
                    label="Metrics ETP Transport"
                    value={etpId || null}
                    etps={etps}
                    allowedKinds={ALLOWED_ETP_KINDS}
                    required
                    onChange={(id, selected) => {
                      if (selected && selected.kind !== resolvedKind) {
                        updateTarget(idx, makePushTarget(selected));
                      } else {
                        patchTarget(idx, {
                          etp_id: id ?? '',
                          etp_kind: selected?.kind ?? undefined,
                        });
                      }
                    }}
                  />
                ) : (
                  <Field label="Protocol" required>
                    <Select
                      value={asString(target.protocol, 'http')}
                      onChange={(e) => patchTarget(idx, { protocol: e.target.value })}
                    >
                      <option value="http">http</option>
                      <option value="https">https (requires tls or mtls)</option>
                    </Select>
                  </Field>
                )}
              </div>

              {mode === 'pull' ? (
                <div className="space-y-4">
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                    <Field label="Listen Address" hint="IP:PORT (e.g. 0.0.0.0:9100)" required>
                      <Input
                        value={asString(target.listen, '0.0.0.0:9100')}
                        onChange={(e) => patchTarget(idx, { listen: e.target.value })}
                        placeholder="0.0.0.0:9100"
                        className="mono"
                      />
                    </Field>
                    <Field label="Metrics Path" required>
                      <Input
                        value={asString(target.path, '/metrics')}
                        onChange={(e) => patchTarget(idx, { path: e.target.value })}
                        placeholder="/metrics"
                        className="mono"
                      />
                    </Field>
                  </div>

                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                    <Field label="Scrape Timeout (ms)" hint="100 – 120,000" required>
                      <NumberInput
                        value={asNumber(scrape.timeout_ms, 5000)}
                        min={100}
                        max={120000}
                        onChange={(v) =>
                          patchTarget(idx, { scrape: { ...scrape, timeout_ms: v ?? 5000 } })
                        }
                      />
                    </Field>
                    <Field label="Max Concurrency" hint="1 – 1,024" required>
                      <NumberInput
                        value={asNumber(scrape.max_concurrency, 16)}
                        min={1}
                        max={1024}
                        onChange={(v) =>
                          patchTarget(idx, { scrape: { ...scrape, max_concurrency: v ?? 16 } })
                        }
                      />
                    </Field>
                    <Field label="Max Buffer (KiB)" hint="8 – 4,096" required>
                      <NumberInput
                        value={asNumber(scrape.max_buffer_size_kb, 512)}
                        min={8}
                        max={4096}
                        onChange={(v) =>
                          patchTarget(idx, { scrape: { ...scrape, max_buffer_size_kb: v ?? 512 } })
                        }
                      />
                    </Field>
                  </div>

                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                    <Field label="TLS Mode" required>
                      <Select
                        value={tlsMode}
                        onChange={(e) => {
                          const nextMode = e.target.value;
                          patchTarget(idx, {
                            tls:
                              nextMode === 'none'
                                ? { mode: 'none', cert_file: null, key_file: null, client_ca_file: null }
                                : nextMode === 'tls'
                                  ? { ...tls, mode: 'tls', client_ca_file: null }
                                  : { ...tls, mode: 'mtls' },
                          });
                        }}
                      >
                        <option value="none">none</option>
                        <option value="tls">tls</option>
                        <option value="mtls">mtls</option>
                      </Select>
                    </Field>
                    <Field label="Endpoint Auth" required>
                      <Select
                        value={authMode}
                        onChange={(e) => {
                          const nextMode = e.target.value;
                          patchTarget(idx, {
                            auth:
                              nextMode === 'none'
                                ? { mode: 'none', token: null, username: null, password: null }
                                : nextMode === 'bearer'
                                  ? { ...auth, mode: 'bearer', username: null, password: null }
                                  : { ...auth, mode: 'basic', token: null },
                          });
                        }}
                      >
                        <option value="none">none</option>
                        <option value="bearer">bearer</option>
                        <option value="basic">basic</option>
                      </Select>
                    </Field>
                  </div>

                  {tlsMode !== 'none' && (
                    <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                      <Field label="Cert File" required>
                        <Input
                          value={asString(tls.cert_file)}
                          onChange={(e) =>
                            patchTarget(idx, { tls: { ...tls, cert_file: e.target.value || null } })
                          }
                          placeholder="/etc/velda/tls.crt"
                          className="mono"
                        />
                      </Field>
                      <Field label="Key File" required>
                        <Input
                          value={asString(tls.key_file)}
                          onChange={(e) =>
                            patchTarget(idx, { tls: { ...tls, key_file: e.target.value || null } })
                          }
                          placeholder="/etc/velda/tls.key"
                          className="mono"
                        />
                      </Field>
                      {tlsMode === 'mtls' && (
                        <Field label="Client CA File" required>
                          <Input
                            value={asString(tls.client_ca_file)}
                            onChange={(e) =>
                              patchTarget(idx, {
                                tls: { ...tls, client_ca_file: e.target.value || null },
                              })
                            }
                            placeholder="/etc/velda/ca.crt"
                            className="mono"
                          />
                        </Field>
                      )}
                    </div>
                  )}

                  {authMode === 'bearer' && (
                    <Field label="Bearer Token" required>
                      <Input
                        type="password"
                        value={asString(auth.token)}
                        onChange={(e) =>
                          patchTarget(idx, { auth: { ...auth, token: e.target.value || null } })
                        }
                        className="mono"
                      />
                    </Field>
                  )}

                  {authMode === 'basic' && (
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                      <Field label="Username" required>
                        <Input
                          value={asString(auth.username)}
                          onChange={(e) =>
                            patchTarget(idx, {
                              auth: { ...auth, username: e.target.value || null },
                            })
                          }
                          className="mono"
                        />
                      </Field>
                      <Field label="Password" required>
                        <Input
                          type="password"
                          value={asString(auth.password)}
                          onChange={(e) =>
                            patchTarget(idx, {
                              auth: { ...auth, password: e.target.value || null },
                            })
                          }
                          className="mono"
                        />
                      </Field>
                    </div>
                  )}

                  <ToggleRow
                    label="Enable CORS on Scrape Endpoint"
                    checked={asBool(cors.enabled, false)}
                    onChange={(v) => patchTarget(idx, { cors: { ...cors, enabled: v } })}
                  />
                  {asBool(cors.enabled, false) && (
                    <div className="space-y-3">
                      <Field label="CORS Allow Origins" required>
                        <StringListEditor
                          value={asStringArray(cors.allow_origins)}
                          placeholder="https://grafana.internal"
                          onChange={(v) => patchTarget(idx, { cors: { ...cors, allow_origins: v } })}
                        />
                      </Field>
                      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                        <Field label="CORS Allow Methods">
                          <StringListEditor
                            value={asStringArray(cors.allow_methods)}
                            placeholder="GET"
                            onChange={(v) => patchTarget(idx, { cors: { ...cors, allow_methods: v } })}
                          />
                        </Field>
                        <Field label="CORS Allow Headers">
                          <StringListEditor
                            value={asStringArray(cors.allow_headers)}
                            placeholder="Authorization"
                            onChange={(v) => patchTarget(idx, { cors: { ...cors, allow_headers: v } })}
                          />
                        </Field>
                      </div>
                    </div>
                  )}
                </div>
              ) : (
                <div className="space-y-4">
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                    <Field label="Push Interval (secs)" hint="1 – 3,600">
                      <NumberInput
                        value={asOptionalNumber(target.interval_secs)}
                        min={1}
                        max={3600}
                        placeholder={resolvedKind === 'statsd' ? '2' : '15'}
                        onChange={(v) => patchTarget(idx, { interval_secs: v })}
                      />
                    </Field>
                    {resolvedKind !== 'statsd' && (
                      <Field label="Request Timeout (ms)" hint="100 – 60,000">
                        <NumberInput
                          value={asOptionalNumber(target.request_timeout_ms)}
                          min={100}
                          max={60000}
                          placeholder="5000"
                          onChange={(v) => patchTarget(idx, { request_timeout_ms: v })}
                        />
                      </Field>
                    )}
                  </div>

                  {resolvedKind === 'statsd' ? (
                    <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                      <Field label="Metric Prefix" hint="without trailing dot">
                        <Input
                          value={asString(target.prefix)}
                          onChange={(e) => patchTarget(idx, { prefix: e.target.value || undefined })}
                          placeholder="velda"
                          className="mono"
                        />
                      </Field>
                      <Field label="StatsD Dialect">
                        <Select
                          value={asString(target.dialect, 'dogstatsd')}
                          onChange={(e) => patchTarget(idx, { dialect: e.target.value })}
                        >
                          <option value="dogstatsd">dogstatsd</option>
                          <option value="standard">standard</option>
                        </Select>
                      </Field>
                      <Field label="Max Packet Size (bytes)" hint="256 – 65,507">
                        <NumberInput
                          value={asOptionalNumber(target.max_packet_size)}
                          min={256}
                          max={65507}
                          placeholder="1432"
                          onChange={(v) => patchTarget(idx, { max_packet_size: v })}
                        />
                      </Field>
                    </div>
                  ) : (
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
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
                      <Field label="Aggregation Temporality">
                        <Select
                          value={asString(target.temporality, 'delta')}
                          onChange={(e) => patchTarget(idx, { temporality: e.target.value })}
                        >
                          <option value="delta">delta</option>
                          <option value="cumulative">cumulative</option>
                        </Select>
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

export const metricsExporterPlugin: PluginDefinition = {
  kind: 'metrics_exporter',
  name: 'Metrics Exporter',
  phase: 'background',
  category: 'Observability',
  description: 'Prometheus HTTP/HTTPS scrape endpoint and OTLP / StatsD ETP push exporter',
  defaultId: 'obs-metrics',
  allowedEtpKinds: ALLOWED_ETP_KINDS,
  defaultConfig: {
    targets: [makeDefaultPullTarget()],
  },
  summarize: (c) => {
    if (!Array.isArray(c.targets) || c.targets.length === 0) return '0 targets';
    const labels = c.targets
      .map((t) => {
        const r = asRecord(t);
        return asString(r.etp_id) || asString(r.listen) || asString(r.mode, 'target');
      })
      .slice(0, 3);
    return `${c.targets.length} target${c.targets.length > 1 ? 's' : ''} → ${labels.join(', ')}`;
  },
  Form: MetricsExporterForm,
};
