import { useMemo } from 'react';
import { Button } from './ui';

export function JsonEditor({
  label,
  value,
  onChange,
  rows = 8,
  hint,
}: {
  label: string;
  value: string;
  onChange: (next: string) => void;
  rows?: number;
  hint?: string;
}) {
  const parseError = useMemo(() => {
    if (!value.trim()) return null;
    try {
      JSON.parse(value);
      return null;
    } catch (err) {
      return err instanceof Error ? err.message : 'Invalid JSON';
    }
  }, [value]);

  const formatJson = () => {
    try {
      const parsed = JSON.parse(value);
      onChange(JSON.stringify(parsed, null, 2));
    } catch {
      // Keep raw content so user can fix syntax.
    }
  };

  return (
    <div className="space-y-1">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[11.5px] font-medium text-slate-700 dark:text-[#c7d0d9]">{label}</span>
        <div className="flex items-center gap-2">
          {hint && <span className="text-[11px] text-slate-400 dark:text-[#7c8496]">{hint}</span>}
          <Button type="button" size="sm" variant="ghost" onClick={formatJson}>
            Format
          </Button>
        </div>
      </div>
      <textarea
        rows={rows}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        spellCheck={false}
        className={`w-full rounded border font-mono text-[12px] leading-relaxed px-2.5 py-2 bg-slate-50 dark:bg-[#0d0e12] text-slate-900 dark:text-[#e6e9ef] focus:outline-none ${
          parseError
            ? 'border-rose-500 focus:border-rose-500'
            : 'border-slate-300 dark:border-gf-border focus:border-velda-400'
        }`}
      />
      {parseError && <div className="text-[11px] text-rose-500">{parseError}</div>}
    </div>
  );
}
