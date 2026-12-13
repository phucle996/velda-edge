import { useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowUpRight,
  Check,
  Copy,
  Database,
  Lock,
  Plus,
  Search,
  Trash2,
} from 'lucide-react';
import type { ETP } from '../../api/types';
import { Badge, Button, Input } from '../../components/ui';

function kindTone(kind: string): 'blue' | 'emerald' | 'purple' | 'amber' | 'neutral' {
  switch (kind.toLowerCase()) {
    case 'postgres':
    case 'mysql':
    case 'clickhouse':
    case 'mongodb':
      return 'blue';
    case 'valkey':
    case 'redis':
      return 'emerald';
    case 'kafka':
    case 'nats':
    case 'rabbitmq':
      return 'purple';
    case 's3':
    case 'elasticsearch':
    case 'otlp':
      return 'amber';
    default:
      return 'neutral';
  }
}

export function EtpBindingPicker({
  value,
  etps,
  onChange,
  disabled,
}: {
  value: string[];
  etps: ETP[];
  onChange: (next: string[]) => void;
  disabled?: boolean;
}) {
  const [pickerOpen, setPickerOpen] = useState(false);
  const [query, setQuery] = useState('');
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const etpById = useMemo(() => {
    const map = new Map<string, ETP>();
    for (const e of etps) map.set(e.id, e);
    return map;
  }, [etps]);

  const enabledEtps = useMemo(() => etps.filter((e) => e.enabled), [etps]);
  const availableCount = useMemo(
    () => enabledEtps.filter((e) => !value.includes(e.id)).length,
    [enabledEtps, value],
  );

  const filteredCandidates = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return enabledEtps;
    return enabledEtps.filter(
      (e) =>
        e.id.toLowerCase().includes(q) ||
        e.kind.toLowerCase().includes(q) ||
        (e.owner_id ?? '').toLowerCase().includes(q),
    );
  }, [enabledEtps, query]);

  const toggleBinding = (etpId: string) => {
    if (disabled) return;
    if (value.includes(etpId)) {
      onChange(value.filter((x) => x !== etpId));
    } else {
      onChange([...value, etpId]);
    }
  };

  const copyId = async (etpId: string) => {
    try {
      await navigator.clipboard.writeText(etpId);
      setCopiedId(etpId);
      toast.success(`Copied "${etpId}"`);
      setTimeout(() => setCopiedId((cur) => (cur === etpId ? null : cur)), 1500);
    } catch {
      toast.error('Clipboard unavailable');
    }
  };

  return (
    <div className="space-y-2">
      {value.length > 0 && (
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
          {value.map((etpId) => {
            const info = etpById.get(etpId);
            const isMissing = !info;
            const isDisabled = info ? !info.enabled : false;
            const dotClass = isMissing
              ? 'bg-rose-500'
              : isDisabled
                ? 'bg-amber-500'
                : 'bg-emerald-500';
            return (
              <div
                key={etpId}
                className="flex items-center justify-between gap-2 px-3 py-1.5 text-xs"
              >
                <div className="flex items-center gap-2 min-w-0 flex-wrap">
                  <span className={`w-2 h-2 rounded-full shrink-0 ${dotClass}`} />
                  <code className="mono font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                    {etpId}
                  </code>
                  {info ? (
                    <>
                      <Badge tone={kindTone(info.kind)} className="uppercase text-[10px]">
                        {info.kind}
                      </Badge>
                      {info.security && info.security !== 'plain' && (
                        <Badge tone="neutral" className="mono text-[10px] inline-flex items-center gap-1">
                          <Lock className="w-2.5 h-2.5" />
                          {info.security}
                        </Badge>
                      )}
                      {isDisabled && (
                        <Badge tone="amber" className="text-[10px] inline-flex items-center gap-1">
                          <AlertTriangle className="w-2.5 h-2.5" />
                          disabled
                        </Badge>
                      )}
                    </>
                  ) : (
                    <Badge tone="rose" className="text-[10px] inline-flex items-center gap-1">
                      <AlertTriangle className="w-2.5 h-2.5" />
                      unavailable
                    </Badge>
                  )}
                </div>
                <div className="flex items-center gap-1 shrink-0">
                  <Button
                    size="sm"
                    variant="ghost"
                    type="button"
                    onClick={() => void copyId(etpId)}
                    title={`Copy ETP ID "${etpId}"`}
                  >
                    {copiedId === etpId ? (
                      <Check className="w-3.5 h-3.5 text-emerald-500" />
                    ) : (
                      <Copy className="w-3.5 h-3.5 text-slate-400" />
                    )}
                  </Button>
                  {!disabled && (
                    <Button
                      size="sm"
                      variant="ghost"
                      type="button"
                      onClick={() => toggleBinding(etpId)}
                      title="Remove ETP binding"
                    >
                      <Trash2 className="w-3.5 h-3.5 text-rose-500" />
                    </Button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {!disabled && enabledEtps.length === 0 && (
        <div className="rounded-md border border-dashed border-[#DCE1E7] dark:border-[#2C3235] px-3 py-2.5 flex items-center justify-between gap-2 text-xs text-slate-500 dark:text-[#8E95A5]">
          <span className="inline-flex items-center gap-1.5">
            <Database className="w-3.5 h-3.5 shrink-0" />
            No enabled ETP transports available for binding.
          </span>
          <Link
            to="/etps"
            className="inline-flex items-center gap-1 text-[var(--velda-accent)] hover:underline font-medium shrink-0"
          >
            Open ETP Transports <ArrowUpRight className="w-3 h-3" />
          </Link>
        </div>
      )}

      {!disabled && enabledEtps.length > 0 && (
        <div className="space-y-2">
          {!pickerOpen ? (
            <div className="flex items-center justify-between gap-2">
              <Button
                type="button"
                size="sm"
                variant="secondary"
                onClick={() => setPickerOpen(true)}
              >
                <Plus className="w-3.5 h-3.5" />
                {value.length > 0 ? 'Manage ETP Bindings' : 'Bind ETP Transport'}
                {availableCount > 0 && (
                  <span className="ml-1 text-[10.5px] text-slate-500 dark:text-[#8E95A5]">
                    ({availableCount} available)
                  </span>
                )}
              </Button>
              {value.length > 0 && (
                <span className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  {value.length} bound
                </span>
              )}
            </div>
          ) : (
            <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#141619] p-2.5 space-y-2">
              <div className="flex items-center gap-2">
                <div className="relative flex-1">
                  <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                  <Input
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    placeholder="Filter ETPs by ID or kind (postgres, valkey, s3…)"
                    className="pl-8 text-xs"
                    autoFocus
                  />
                </div>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    setPickerOpen(false);
                    setQuery('');
                  }}
                >
                  Done
                </Button>
              </div>

              <div className="max-h-44 overflow-y-auto rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
                {filteredCandidates.length === 0 ? (
                  <div className="px-3 py-4 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
                    No matching ETP transports
                  </div>
                ) : (
                  filteredCandidates.map((e) => {
                    const selected = value.includes(e.id);
                    return (
                      <button
                        key={e.id}
                        type="button"
                        onClick={() => toggleBinding(e.id)}
                        className={`w-full flex items-center justify-between gap-2 px-3 py-2 text-left text-xs transition-colors cursor-pointer ${
                          selected
                            ? 'bg-[var(--velda-accent)]/8 dark:bg-[var(--velda-accent)]/12'
                            : 'hover:bg-slate-50 dark:hover:bg-[#1C1F23]'
                        }`}
                      >
                        <div className="flex items-center gap-2 min-w-0">
                          <span
                            className={`w-4 h-4 rounded border flex items-center justify-center shrink-0 transition-colors ${
                              selected
                                ? 'border-[var(--velda-accent)] bg-[var(--velda-accent)] text-white'
                                : 'border-[#CBD2D9] dark:border-[#3A4049]'
                            }`}
                          >
                            {selected && <Check className="w-3 h-3" />}
                          </span>
                          <span className="mono font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                            {e.id}
                          </span>
                          <Badge tone={kindTone(e.kind)} className="uppercase text-[10px]">
                            {e.kind}
                          </Badge>
                          {e.security && e.security !== 'plain' && (
                            <span className="mono text-[10px] text-slate-500 dark:text-[#8E95A5] inline-flex items-center gap-0.5">
                              <Lock className="w-2.5 h-2.5" />
                              {e.security}
                            </span>
                          )}
                        </div>
                        {e.owner_id && (
                          <span className="text-[10.5px] text-slate-400 dark:text-[#7A8291] shrink-0">
                            {e.owner_id}
                          </span>
                        )}
                      </button>
                    );
                  })
                )}
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
