import { useMemo, useState } from 'react';
import { Code2, GitCommitHorizontal, Sliders } from 'lucide-react';
import type { Listener } from '../../api/types';
import { Button, Drawer, Field, Input, Select, Switch, TabBar } from '../../components/ui';
import { ProtocolConfigFields, SectionCard } from './ProtocolConfigFields';
import { buildListenerPayload, type AppProto, type ListenerFormState } from './schema';

export function ListenerDrawer({
  open,
  editing,
  form,
  saving,
  canCommit,
  commitMessage,
  onCommitMessageChange,
  onChange,
  onClose,
  onSave,
}: {
  open: boolean;
  editing: Listener | null;
  form: ListenerFormState;
  saving: boolean;
  canCommit: boolean;
  commitMessage: string;
  onCommitMessageChange: (v: string) => void;
  onChange: (patch: Partial<ListenerFormState>) => void;
  onClose: () => void;
  onSave: (payload: ReturnType<typeof buildListenerPayload>) => void;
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
        <div className="flex flex-wrap items-center justify-between gap-2 w-full">
          {canCommit ? (
            <Input
              className="flex-1 min-w-[200px] text-xs"
              value={commitMessage}
              onChange={(e) => onCommitMessageChange(e.target.value)}
              placeholder={`listeners: ${editing ? 'update' : 'add'} ${form.id.trim() || 'listener'}`}
            />
          ) : (
            <div />
          )}
          <div className="flex items-center gap-2 shrink-0">
            <Button onClick={onClose} disabled={saving}>
              Cancel
            </Button>
            <Button variant="primary" onClick={() => onSave(payload)} disabled={saving}>
              <GitCommitHorizontal className="w-3.5 h-3.5" />
              {saving ? 'Committing…' : 'Commit'}
            </Button>
          </div>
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
                  onChange={(e) => onChange({ transport: e.target.value as 'tcp' | 'udp' })}
                >
                  <option value="tcp">tcp</option>
                  <option value="udp">udp</option>
                </Select>
              </Field>
              <Field label="Application Protocol" required>
                <Select
                  value={form.appProto}
                  onChange={(e) => {
                    const next = e.target.value as AppProto;
                    const nextTransport =
                      next === 'http3' ? 'udp' : next !== 'raw' ? 'tcp' : form.transport;
                    onChange({ appProto: next, transport: nextTransport });
                  }}
                >
                  <option value="http">http (HTTP/1.1 + HTTP/2)</option>
                  <option value="http1">http1</option>
                  <option value="http2">http2</option>
                  <option value="http3">http3 (QUIC/UDP)</option>
                  <option value="grpc">grpc</option>
                  <option value="raw">raw (L4)</option>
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
                      variant={form.samplingRate === preset.v ? 'amber' : 'secondary'}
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
