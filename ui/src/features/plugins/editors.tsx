import { useState, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { Cable, Plus, Trash2, X } from 'lucide-react';
import type { ETP, Upstream } from '../../api/types';
import { Button, Field, Input, Select, Switch } from '../../components/ui';

export function StringListEditor({
  value,
  placeholder,
  onChange,
}: {
  value: string[];
  placeholder?: string;
  onChange: (next: string[]) => void;
}) {
  const [draft, setDraft] = useState('');

  const addItem = () => {
    const clean = draft.trim();
    if (!clean) return;
    if (!value.includes(clean)) {
      onChange([...value, clean]);
    }
    setDraft('');
  };

  return (
    <div className="space-y-2">
      {value.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {value.map((item) => (
            <span
              key={item}
              className="inline-flex items-center gap-1 rounded border border-[#DCE1E7] dark:border-[#30363D] bg-slate-50 dark:bg-[#141619] px-2 py-0.5 text-xs mono text-[#24292E] dark:text-[#E6E9F0]"
            >
              <span>{item}</span>
              <button
                type="button"
                onClick={() => onChange(value.filter((v) => v !== item))}
                className="text-slate-400 hover:text-rose-500 cursor-pointer"
              >
                <X className="w-3 h-3" />
              </button>
            </span>
          ))}
        </div>
      )}
      <div className="grid grid-cols-[minmax(0,1fr)_76px] gap-2 items-center">
        <Input
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              addItem();
            }
          }}
          placeholder={placeholder ?? 'Add value and press Enter…'}
          className="mono"
        />
        <Button type="button" size="sm" onClick={addItem} className="w-full justify-center h-[34px]">
          <Plus className="w-3.5 h-3.5" /> Add
        </Button>
      </div>
    </div>
  );
}

export function KvMapEditor({
  value,
  keyPlaceholder = 'key',
  valPlaceholder = 'value',
  requireValue = false,
  onChange,
}: {
  value: Record<string, string>;
  keyPlaceholder?: string;
  valPlaceholder?: string;
  requireValue?: boolean;
  onChange: (next: Record<string, string>) => void;
}) {
  const entries = Object.entries(value);
  const [newKey, setNewKey] = useState('');
  const [newVal, setNewVal] = useState('');

  const addEntry = () => {
    const k = newKey.trim();
    if (!k) return;
    if (requireValue && !newVal.trim()) return;
    onChange({ ...value, [k]: newVal });
    setNewKey('');
    setNewVal('');
  };

  const updateVal = (key: string, val: string) => {
    onChange({ ...value, [key]: val });
  };

  const removeKey = (key: string) => {
    const copy = { ...value };
    delete copy[key];
    onChange(copy);
  };

  return (
    <div className="space-y-2">
      {entries.map(([k, v]) => (
        <div key={k} className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_76px] gap-2 items-center">
          <Input value={k} disabled className="mono text-xs" />
          <Input
            value={v}
            onChange={(e) => updateVal(k, e.target.value)}
            className="mono text-xs"
          />
          <Button
            type="button"
            size="sm"
            variant="danger"
            onClick={() => removeKey(k)}
            className="w-full justify-center h-[34px]"
          >
            <Trash2 className="w-3.5 h-3.5" />
          </Button>
        </div>
      ))}
      <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_76px] gap-2 items-center">
        <Input
          value={newKey}
          onChange={(e) => setNewKey(e.target.value)}
          placeholder={keyPlaceholder}
          className="mono text-xs"
        />
        <Input
          value={newVal}
          onChange={(e) => setNewVal(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              addEntry();
            }
          }}
          placeholder={valPlaceholder}
          className="mono text-xs"
        />
        <Button type="button" size="sm" onClick={addEntry} className="w-full justify-center h-[34px]">
          <Plus className="w-3.5 h-3.5" /> Add
        </Button>
      </div>
    </div>
  );
}

export function NumberInput({
  value,
  onChange,
  min,
  max,
  step = 1,
  placeholder,
}: {
  value: number | undefined | null;
  onChange: (next: number | undefined) => void;
  min?: number;
  max?: number;
  step?: number;
  placeholder?: string;
}) {
  return (
    <Input
      type="number"
      className="mono"
      min={min}
      max={max}
      step={step}
      value={typeof value === 'number' && Number.isFinite(value) ? value : ''}
      onChange={(e) => {
        const v = e.target.value;
        onChange(v === '' ? undefined : Number(v));
      }}
      placeholder={placeholder}
    />
  );
}

export function ToggleRow({
  label,
  hint,
  checked,
  onChange,
}: {
  label: string;
  hint?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <div className="flex items-center justify-between gap-3 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#141619] px-3 py-2">
      <div className="min-w-0">
        <div className="text-xs font-medium text-[#24292E] dark:text-[#CCCCDC]">{label}</div>
        {hint && (
          <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] truncate">{hint}</div>
        )}
      </div>
      <Switch checked={checked} onChange={onChange} label={label} />
    </div>
  );
}

export function EtpPicker({
  label = 'ETP Transport',
  hint,
  value,
  etps,
  allowedKinds,
  required,
  emptyLabel = '— None (Local only) —',
  onChange,
}: {
  label?: string;
  hint?: string;
  value: string | null | undefined;
  etps: ETP[];
  allowedKinds: readonly string[];
  required?: boolean;
  emptyLabel?: string;
  onChange: (etpId: string | null, selectedEtp?: ETP) => void;
}) {
  const cur = typeof value === 'string' ? value : '';
  const compatible = etps.filter((e) => e.enabled !== false && allowedKinds.includes(e.kind));
  const selectedExists = cur ? compatible.some((e) => e.id === cur) : false;

  return (
    <Field
      label={label}
      hint={hint ?? `Supported: ${allowedKinds.slice(0, 4).join(', ')}${allowedKinds.length > 4 ? ` +${allowedKinds.length - 4}` : ''}`}
      required={required}
    >
      <div className="space-y-1.5">
        <Select
          value={cur}
          onChange={(e) => {
            const id = e.target.value;
            if (!id) {
              onChange(null, undefined);
              return;
            }
            const found = compatible.find((x) => x.id === id) ?? etps.find((x) => x.id === id);
            onChange(id, found);
          }}
        >
          <option value="">{required ? 'Select ETP transport…' : emptyLabel}</option>
          {compatible.map((etp) => (
            <option key={etp.id} value={etp.id}>
              {etp.id} ({etp.kind} · {etp.security})
            </option>
          ))}
          {cur && !selectedExists && (
            <option value={cur}>
              {cur} (not in compatible ETP list)
            </option>
          )}
        </Select>
        {compatible.length === 0 && (
          <div className="flex items-center justify-between gap-2 rounded border border-amber-200 dark:border-amber-500/30 bg-amber-50/70 dark:bg-amber-500/10 px-2.5 py-1.5 text-[11px] text-amber-800 dark:text-amber-300">
            <span className="flex items-center gap-1.5 min-w-0">
              <Cable className="w-3.5 h-3.5 shrink-0" />
              <span className="truncate">
                No compatible ETP configured ({allowedKinds.join(', ')})
              </span>
            </span>
            <Link
              to="/etps"
              className="font-medium underline underline-offset-2 shrink-0 hover:opacity-80"
            >
              Configure ETP →
            </Link>
          </div>
        )}
      </div>
    </Field>
  );
}

export function UpstreamPicker({
  label,
  hint,
  value,
  upstreams,
  required,
  excludeRaw = true,
  onChange,
}: {
  label: string;
  hint?: string;
  value: string;
  upstreams: Upstream[];
  required?: boolean;
  excludeRaw?: boolean;
  onChange: (upstreamId: string) => void;
}) {
  const compatible = upstreams.filter(
    (u) =>
      u.enabled !== false &&
      (!excludeRaw || (u.application_protocol !== 'tcp' && u.application_protocol !== 'udp')),
  );
  const exists = value ? compatible.some((u) => u.id === value) : false;
  return (
    <Field label={label} hint={hint} required={required}>
      <Select value={value} onChange={(e) => onChange(e.target.value)}>
        <option value="">Select upstream…</option>
        {compatible.map((u) => (
          <option key={u.id} value={u.id}>
            {u.id} ({u.application_protocol})
          </option>
        ))}
        {value && !exists && <option value={value}>{value} (incompatible or disabled)</option>}
      </Select>
    </Field>
  );
}

export function SubSection({
  title,
  description,
  actions,
  children,
}: {
  title: string;
  description?: string;
  actions?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619]/70 p-3.5 space-y-3">
      <div className="flex items-center justify-between gap-2">
        <div className="min-w-0">
          <div className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">{title}</div>
          {description && (
            <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">{description}</div>
          )}
        </div>
        {actions}
      </div>
      {children}
    </div>
  );
}
