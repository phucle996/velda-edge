import { useEffect, useMemo, useRef, useState } from 'react';
import { History, Search, Star, Trash2 } from 'lucide-react';
import { Button, Input } from '../../../components/ui';

export interface QueryHistoryEntry {
  expr: string;
  ts: number;
  starred?: boolean;
}

const MAX_HISTORY = 30;

export function useQueryHistory(storageKey: string) {
  const [entries, setEntries] = useState<QueryHistoryEntry[]>(() => {
    try {
      const raw = localStorage.getItem(storageKey);
      if (!raw) return [];
      const parsed = JSON.parse(raw);
      return Array.isArray(parsed) ? parsed : [];
    } catch {
      return [];
    }
  });

  const persist = (next: QueryHistoryEntry[]) => {
    setEntries(next);
    try {
      localStorage.setItem(storageKey, JSON.stringify(next));
    } catch {
    }
  };

  const record = (expr: string) => {
    const clean = expr.trim();
    if (!clean) return;
    setEntries((prev) => {
      const existing = prev.find((e) => e.expr === clean);
      const rest = prev.filter((e) => e.expr !== clean);
      const next: QueryHistoryEntry[] = [
        { expr: clean, ts: Date.now(), starred: existing?.starred ?? false },
        ...rest,
      ];
      const starred = next.filter((e) => e.starred);
      const recent = next.filter((e) => !e.starred).slice(0, MAX_HISTORY);
      const merged = [...starred, ...recent].sort((a, b) => b.ts - a.ts);
      try {
        localStorage.setItem(storageKey, JSON.stringify(merged));
      } catch {
      }
      return merged;
    });
  };

  const toggleStar = (expr: string) => {
    persist(entries.map((e) => (e.expr === expr ? { ...e, starred: !e.starred } : e)));
  };

  const remove = (expr: string) => {
    persist(entries.filter((e) => e.expr !== expr));
  };

  const clearUnstarred = () => {
    persist(entries.filter((e) => e.starred));
  };

  return { entries, record, toggleStar, remove, clearUnstarred };
}

export function QueryHistoryPopover({
  entries,
  onSelect,
  onToggleStar,
  onRemove,
  onClear,
}: {
  entries: QueryHistoryEntry[];
  onSelect: (expr: string) => void;
  onToggleStar: (expr: string) => void;
  onRemove: (expr: string) => void;
  onClear: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<'recent' | 'starred'>('recent');
  const [filter, setFilter] = useState('');
  const boxRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (boxRef.current && !boxRef.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener('mousedown', onDown);
    return () => window.removeEventListener('mousedown', onDown);
  }, [open]);

  const starredCount = useMemo(() => entries.filter((e) => e.starred).length, [entries]);

  const visible = useMemo(() => {
    const q = filter.trim().toLowerCase();
    return entries.filter((e) => {
      if (tab === 'starred' && !e.starred) return false;
      if (q && !e.expr.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [entries, tab, filter]);

  return (
    <div ref={boxRef} className="relative">
      <Button
        type="button"
        size="sm"
        variant={open ? 'primary' : 'secondary'}
        onClick={() => setOpen((o) => !o)}
        title="Query history & starred queries"
      >
        <History className="w-3.5 h-3.5" />
        <span className="hidden sm:inline">History</span>
        {entries.length > 0 && (
          <span className="mono text-[10px] opacity-80">({entries.length})</span>
        )}
      </Button>

      {open && (
        <div className="absolute right-0 top-full mt-1.5 z-50 w-[420px] max-w-[92vw] rounded-lg border border-[#DCE1E7] dark:border-[#30363D] bg-white dark:bg-[#181B1F] p-3 shadow-xl shadow-black/15 dark:shadow-black/60 space-y-2.5">
          <div className="flex items-center justify-between gap-2">
            <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5 text-[11px]">
              <button
                type="button"
                onClick={() => setTab('recent')}
                className={`px-2 py-0.5 rounded cursor-pointer ${
                  tab === 'recent'
                    ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                    : 'text-slate-500 dark:text-[#8E95A5]'
                }`}
              >
                Recent ({entries.length})
              </button>
              <button
                type="button"
                onClick={() => setTab('starred')}
                className={`px-2 py-0.5 rounded cursor-pointer ${
                  tab === 'starred'
                    ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                    : 'text-slate-500 dark:text-[#8E95A5]'
                }`}
              >
                Starred ({starredCount})
              </button>
            </div>
            {entries.some((e) => !e.starred) && (
              <button
                type="button"
                onClick={onClear}
                className="text-[11px] text-slate-400 hover:text-rose-500 cursor-pointer"
              >
                Clear recent
              </button>
            )}
          </div>

          <div className="relative">
            <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <Input
              className="pl-8 py-1 text-xs"
              placeholder="Filter saved queries…"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
            />
          </div>

          <div className="max-h-64 overflow-y-auto divide-y divide-slate-100 dark:divide-[#242830]">
            {visible.length === 0 ? (
              <div className="py-6 text-center text-xs text-slate-400 dark:text-[#6E7687]">
                {tab === 'starred' ? 'No starred queries yet' : 'No query history yet'}
              </div>
            ) : (
              visible.map((e) => (
                <div
                  key={e.expr}
                  className="flex items-start justify-between gap-2 py-2 px-1 hover:bg-slate-50 dark:hover:bg-[#22252B]/60 rounded"
                >
                  <button
                    type="button"
                    onClick={() => {
                      onSelect(e.expr);
                      setOpen(false);
                    }}
                    className="flex-1 min-w-0 text-left mono text-[11.5px] text-[#24292E] dark:text-[#E6E9F0] hover:text-[var(--velda-accent)] dark:hover:text-[var(--velda-accent-dark)] break-all cursor-pointer"
                  >
                    {e.expr}
                  </button>
                  <div className="flex items-center gap-1 shrink-0">
                    <button
                      type="button"
                      onClick={() => onToggleStar(e.expr)}
                      title={e.starred ? 'Unstar' : 'Star query'}
                      className={`p-1 rounded cursor-pointer ${
                        e.starred
                          ? 'text-amber-500'
                          : 'text-slate-400 hover:text-amber-500'
                      }`}
                    >
                      <Star className={`w-3.5 h-3.5 ${e.starred ? 'fill-current' : ''}`} />
                    </button>
                    <button
                      type="button"
                      onClick={() => onRemove(e.expr)}
                      title="Remove"
                      className="p-1 rounded text-slate-400 hover:text-rose-500 cursor-pointer"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>
              ))
            )}
          </div>
        </div>
      )}
    </div>
  );
}
