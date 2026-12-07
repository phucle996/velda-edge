import { useEffect, useRef, useState } from 'react';
import { Calendar, ChevronLeft, ChevronRight, Clock, ZoomOut } from 'lucide-react';
import { Button } from '../../../components/ui';

export interface TimeWindow {
  mode: 'relative' | 'absolute';
  rangeMins: number;
  fromMs?: number;
  toMs?: number;
}

export const RELATIVE_RANGES = [
  { mins: 5, label: '5m' },
  { mins: 15, label: '15m' },
  { mins: 30, label: '30m' },
  { mins: 60, label: '1h' },
  { mins: 180, label: '3h' },
  { mins: 360, label: '6h' },
  { mins: 720, label: '12h' },
  { mins: 1440, label: '24h' },
  { mins: 10080, label: '7d' },
] as const;

export function resolveTimeBoundsMs(win: TimeWindow): { startMs: number; endMs: number } {
  if (
    win.mode === 'absolute' &&
    typeof win.fromMs === 'number' &&
    typeof win.toMs === 'number' &&
    win.toMs > win.fromMs
  ) {
    return { startMs: win.fromMs, endMs: win.toMs };
  }
  const endMs = Date.now();
  return { startMs: endMs - win.rangeMins * 60_000, endMs };
}

function toDatetimeLocalValue(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function formatCompactRange(startMs: number, endMs: number): string {
  const fmt = (ms: number) =>
    new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
  const sameDay = new Date(startMs).toDateString() === new Date(endMs).toDateString();
  if (sameDay) {
    return `${fmt(startMs)} – ${fmt(endMs)}`;
  }
  const dFmt = (ms: number) =>
    new Date(ms).toLocaleString([], {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    });
  return `${dFmt(startMs)} – ${dFmt(endMs)}`;
}

export function TimeRangePicker({
  value,
  onChange,
  quickRanges = [5, 15, 30, 60, 360, 1440],
}: {
  value: TimeWindow;
  onChange: (next: TimeWindow) => void;
  quickRanges?: number[];
}) {
  const [open, setOpen] = useState(false);
  const boxRef = useRef<HTMLDivElement>(null);

  const bounds = resolveTimeBoundsMs(value);
  const [fromStr, setFromStr] = useState(() => toDatetimeLocalValue(bounds.startMs));
  const [toStr, setToStr] = useState(() => toDatetimeLocalValue(bounds.endMs));

  useEffect(() => {
    if (!open) return;
    const cur = resolveTimeBoundsMs(value);
    setFromStr(toDatetimeLocalValue(cur.startMs));
    setToStr(toDatetimeLocalValue(cur.endMs));
  }, [open, value]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (boxRef.current && !boxRef.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener('mousedown', onDown);
    return () => window.removeEventListener('mousedown', onDown);
  }, [open]);

  const shiftWindow = (dir: -1 | 1) => {
    const { startMs, endMs } = resolveTimeBoundsMs(value);
    const span = Math.max(60_000, endMs - startMs);
    const delta = Math.round(span * 0.5) * dir;
    const nextEnd = Math.min(Date.now(), endMs + delta);
    const nextStart = nextEnd - span;
    onChange({ mode: 'absolute', rangeMins: Math.round(span / 60_000), fromMs: nextStart, toMs: nextEnd });
  };

  const zoomOut = () => {
    const { startMs, endMs } = resolveTimeBoundsMs(value);
    const span = Math.max(60_000, endMs - startMs);
    const mid = (startMs + endMs) / 2;
    const nextEnd = Math.min(Date.now(), Math.round(mid + span));
    const nextStart = Math.max(0, nextEnd - span * 2);
    onChange({ mode: 'absolute', rangeMins: Math.round((nextEnd - nextStart) / 60_000), fromMs: nextStart, toMs: nextEnd });
  };

  const applyAbsolute = () => {
    const fromMs = Date.parse(fromStr);
    const toMs = Date.parse(toStr);
    if (!Number.isFinite(fromMs) || !Number.isFinite(toMs) || toMs <= fromMs) return;
    onChange({
      mode: 'absolute',
      rangeMins: Math.max(1, Math.round((toMs - fromMs) / 60_000)),
      fromMs,
      toMs,
    });
    setOpen(false);
  };

  const labelForMins = (mins: number) =>
    RELATIVE_RANGES.find((r) => r.mins === mins)?.label ?? `${mins}m`;

  return (
    <div ref={boxRef} className="relative inline-flex items-center gap-1 shrink-0">
      <div className="inline-flex items-center rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
        <button
          type="button"
          title="Shift time window backward"
          onClick={() => shiftWindow(-1)}
          className="px-1.5 py-1 rounded text-slate-500 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5] cursor-pointer"
        >
          <ChevronLeft className="w-3.5 h-3.5" />
        </button>

        {quickRanges.map((mins) => {
          const active = value.mode === 'relative' && value.rangeMins === mins;
          return (
            <button
              key={mins}
              type="button"
              onClick={() => onChange({ mode: 'relative', rangeMins: mins })}
              className={`px-2 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
                active
                  ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white shadow-xs'
                  : 'text-slate-600 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]'
              }`}
            >
              {labelForMins(mins)}
            </button>
          );
        })}

        <button
          type="button"
          title="Custom absolute or extended range"
          onClick={() => setOpen((o) => !o)}
          className={`inline-flex items-center gap-1 px-2 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
            value.mode === 'absolute' || !quickRanges.includes(value.rangeMins)
              ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white shadow-xs'
              : 'text-slate-600 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]'
          }`}
        >
          <Calendar className="w-3 h-3" />
          {value.mode === 'absolute' && value.fromMs && value.toMs ? (
            <span className="mono text-[11px]">{formatCompactRange(value.fromMs, value.toMs)}</span>
          ) : !quickRanges.includes(value.rangeMins) ? (
            <span>{labelForMins(value.rangeMins)}</span>
          ) : null}
        </button>

        <button
          type="button"
          title="Shift time window forward"
          onClick={() => shiftWindow(1)}
          className="px-1.5 py-1 rounded text-slate-500 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5] cursor-pointer"
        >
          <ChevronRight className="w-3.5 h-3.5" />
        </button>

        <button
          type="button"
          title="Zoom out 2×"
          onClick={zoomOut}
          className="px-1.5 py-1 rounded text-slate-500 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5] cursor-pointer border-l border-[#DCE1E7] dark:border-[#2C3235] ml-0.5"
        >
          <ZoomOut className="w-3.5 h-3.5" />
        </button>
      </div>

      {open && (
        <div className="absolute right-0 top-full mt-1.5 z-50 w-[340px] rounded-lg border border-[#DCE1E7] dark:border-[#30363D] bg-white dark:bg-[#181B1F] p-3.5 shadow-xl shadow-black/15 dark:shadow-black/60 space-y-3">
          <div className="space-y-1.5">
            <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-400 dark:text-[#6E7687]">
              <Clock className="w-3 h-3" /> Relative Ranges
            </div>
            <div className="grid grid-cols-3 gap-1.5">
              {RELATIVE_RANGES.map((r) => (
                <button
                  key={r.mins}
                  type="button"
                  onClick={() => {
                    onChange({ mode: 'relative', rangeMins: r.mins });
                    setOpen(false);
                  }}
                  className={`px-2 py-1 rounded text-xs font-medium border transition-colors cursor-pointer ${
                    value.mode === 'relative' && value.rangeMins === r.mins
                      ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                      : 'border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] text-slate-600 dark:text-[#A5AEBE] hover:border-[var(--velda-accent)]'
                  }`}
                >
                  Last {r.label}
                </button>
              ))}
            </div>
          </div>

          <div className="space-y-2 pt-2.5 border-t border-slate-100 dark:border-[#242830]">
            <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-400 dark:text-[#6E7687]">
              <Calendar className="w-3 h-3" /> Absolute Time Range
            </div>
            <div className="space-y-2">
              <label className="block space-y-1">
                <span className="text-[11px] text-slate-500 dark:text-[#8E95A5]">From</span>
                <input
                  type="datetime-local"
                  value={fromStr}
                  onChange={(e) => setFromStr(e.target.value)}
                  className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#111217] px-2.5 py-1.5 text-xs mono text-[#24292E] dark:text-[#E6E9F0]"
                />
              </label>
              <label className="block space-y-1">
                <span className="text-[11px] text-slate-500 dark:text-[#8E95A5]">To</span>
                <input
                  type="datetime-local"
                  value={toStr}
                  onChange={(e) => setToStr(e.target.value)}
                  className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#111217] px-2.5 py-1.5 text-xs mono text-[#24292E] dark:text-[#E6E9F0]"
                />
              </label>
              <div className="flex justify-end gap-1.5 pt-1">
                <Button size="sm" variant="ghost" onClick={() => setOpen(false)}>
                  Cancel
                </Button>
                <Button size="sm" variant="primary" onClick={applyAbsolute}>
                  Apply Range
                </Button>
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
