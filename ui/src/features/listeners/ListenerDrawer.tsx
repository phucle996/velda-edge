import { useMemo, useState } from 'react';
import { Code2, Sliders } from 'lucide-react';
import type { Listener } from '../../api/types';
import { Button, CommitButton, Drawer, Field, Input, Select, Switch, TabBar } from '../../components/ui';
import { ProtocolConfigFields, SectionCard } from './ProtocolConfigFields';
import { buildListenerPayload, type AppProto, type ListenerFormState } from './schema';

export function ListenerDrawer({
  open,
  editing,
  form,
  saving,
  canCommit,
  onChange,
  onClose,
  onSave,
}: {
  open: boolean;
  editing: Listener | null;
  form: ListenerFormState;
  saving: boolean;
  canCommit: boolean;
  onChange: (patch: Partial<ListenerFormState>) => void;
  onClose: () => void;
  onSave: (payload: ReturnType<typeof buildListenerPayload>, message: string) => void;
}) {
  const [tab, setTab] = useState<'form' | 'preview'>('form');
  const payload = useMemo(() => buildListenerPayload(form), [form]);

  return (
    <Drawer
      open={open}
      title={editing ? `Edit Listener: ${editing.id}` : 'New Listener'}
      subtitle="All protocol parameters are explicitly declared and validated fail-fast before committing."
      width="max-w-3xl"
      onClose={onClose}
      footer={
        <div className="flex items-center justify-end gap-2 w-full">
          <Button onClick={onClose} disabled={saving}>
            Cancel
          </Button>
          <CommitButton
            canCommit={canCommit}
            loading={saving}
            defaultMessage={`listeners: ${editing ? 'update' : 'add'} ${form.id.trim() || 'listener'}`}
            onCommit={(msg) => onSave(payload, msg)}
          />
        </div>
      }
    >
      <TabBar
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'form', label: 'Explicit Configuration', icon: Sliders },
          { key: 'preview', label: 'Compiled JSON Preview', icon: Code2 },
        ]}
      />

      {tab === 'preview' ? (
        <pre className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#111217] text-[#CCCCDC] p-3.5 text-[12px] mono overflow-x-auto leading-relaxed">
          {JSON.stringify(payload, null, 2)}
        </pre>
      ) : (
        <div className="space-y-4">
          <SectionCard title="Core Binding" badge="REQUIRED">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <Field label="Listener ID" hint="slug" required>
                <Input
                  value={form.id}
                  onChange={(e) => onChange({ id: e.target.value })}
                  disabled={Boolean(editing)}
                  placeholder="http-edge-8080"
                />
              </Field>
              <Field label="Bind Address" hint="host:port" required>
                <Input
                  value={form.address}
                  onChange={(e) => onChange({ address: e.target.value })}
                  placeholder="0.0.0.0:8080"
                />
              </Field>
              <Field label="Transport Protocol" required>
                <Select
                  value={form.transport}
                  onChange={(e) => {
                    const nextTransport = e.target.value as 'tcp' | 'udp';
                    onChange({
                      transport: nextTransport,
                      ...(nextTransport === 'udp' && form.appProto === 'http' ? { tlsEnabled: true } : {}),
                    });
                  }}
                >
                  <option value="tcp">tcp — TCP (ALPN negotiates HTTP/1.1 &amp; HTTP/2)</option>
                  <option value="udp">udp — UDP / QUIC (HTTP/3 &amp; gRPC over QUIC)</option>
                </Select>
              </Field>
              <Field label="Protocol Family" required>
                <Select
                  value={form.appProto}
                  onChange={(e) => {
                    const next = e.target.value as AppProto;
                    onChange({
                      appProto: next,
                      ...(next === 'http' && form.transport === 'udp' ? { tlsEnabled: true } : {}),
                    });
                  }}
                >
                  <option value="http">http — HTTP (TCP: ALPN h1/h2 · UDP: HTTP/3 QUIC)</option>
                  <option value="grpc">grpc — gRPC (TCP: HTTP/2 · UDP: HTTP/3 QUIC)</option>
                  <option value="raw">raw — Raw L4 (TCP / UDP Direct Forward)</option>
                </Select>
              </Field>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-4 pt-1 border-t border-[#DCE1E7]/60 dark:border-[#2C3235]">
              <div className="flex items-center gap-5">
                <label className="flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC]">
                  <Switch
                    checked={form.tlsEnabled}
                    onChange={(tlsEnabled) => onChange({ tlsEnabled })}
                    label="TLS Enabled"
                  />
                  <span>TLS Termination</span>
                </label>
                <label className="flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC]">
                  <Switch
                    checked={form.enabled}
                    onChange={(enabled) => onChange({ enabled })}
                    label="Listener Enabled"
                  />
                  <span>Enabled</span>
                </label>
              </div>

              {form.appProto !== 'raw' && (
                <div className="flex items-center gap-4">
                  <span className="text-[11.5px] font-medium text-slate-500 dark:text-[#8E95A5]">
                    Streaming:
                  </span>
                  <label className="flex items-center gap-1.5 text-xs">
                    <input
                      type="checkbox"
                      checked={form.streamClient}
                      onChange={(e) => onChange({ streamClient: e.target.checked })}
                    />
                    <span>client</span>
                  </label>
                  <label className="flex items-center gap-1.5 text-xs">
                    <input
                      type="checkbox"
                      checked={form.streamServer}
                      onChange={(e) => onChange({ streamServer: e.target.checked })}
                    />
                    <span>server</span>
                  </label>
                </div>
              )}
            </div>
          </SectionCard>

          {form.appProto !== 'raw' && (
            <SectionCard
              title="Telemetry Sampling"
              badge="REQUIRED"
              description="Explicit per-listener observability sampling ratio (0.0 disables, 1.0 samples 100% of requests)."
            >
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 items-end">
                <Field label="Sampling Rate (rate)" hint="0.0 – 1.0" required>
                  <Input
                    type="number"
                    className="mono"
                    min={0}
                    max={1}
                    step={0.01}
                    value={form.samplingRate}
                    onChange={(e) => onChange({ samplingRate: Number(e.target.value) })}
                  />
                </Field>
                <div className="flex flex-wrap gap-1.5 pb-0.5">
                  {[
                    { label: '100% (1.0)', v: 1.0 },
                    { label: '10% (0.1)', v: 0.1 },
                    { label: '1% (0.01)', v: 0.01 },
                    { label: 'Off (0.0)', v: 0.0 },
                  ].map((preset) => (
                    <Button
                      key={preset.label}
                      type="button"
                      size="sm"
                      variant={form.samplingRate === preset.v ? 'primary' : 'secondary'}
                      onClick={() => onChange({ samplingRate: preset.v })}
                    >
                      {preset.label}
                    </Button>
                  ))}
                </div>
              </div>
            </SectionCard>
          )}

          <ProtocolConfigFields appProto={form.appProto} form={form} onChange={onChange} />
        </div>
      )}
    </Drawer>
  );
}
