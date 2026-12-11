import type { ComponentType, ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { ArrowDown, ArrowUp, ArrowUpDown, ChevronLeft, ChevronRight } from 'lucide-react';
import { cn } from './cn';
import { Button } from './primitives';

export function Pagination({
  total,
  limit,
  offset,
  onChange,
}: {
  total: number;
  limit: number;
  offset: number;
  onChange: (nextOffset: number) => void;
}) {
  const { t } = useTranslation();
  if (total <= limit && offset === 0) return null;
  const from = total === 0 ? 0 : offset + 1;
  const to = Math.min(offset + limit, total);
  return (
    <div className="flex items-center justify-between border-t border-[#DCE1E7] px-4 py-2 text-xs text-slate-500 dark:border-[#2C3235] dark:text-[#8E95A5]">
      <span className="tabular-nums">
        {t('common.showing', { from, to, total })}
      </span>
      <div className="flex items-center gap-1.5">
        <Button
          size="sm"
          variant="secondary"
          disabled={offset === 0}
          onClick={() => onChange(Math.max(0, offset - limit))}
        >
          <ChevronLeft className="h-3.5 w-3.5" /> {t('common.prev')}
        </Button>
        <Button
          size="sm"
          variant="secondary"
          disabled={offset + limit >= total}
          onClick={() => onChange(offset + limit)}
        >
          {t('common.next')} <ChevronRight className="h-3.5 w-3.5" />
        </Button>
      </div>
    </div>
  );
}

export interface TabItem<K extends string = string> {
  key: K;
  label: string;
  icon?: ComponentType<{ className?: string }>;
  count?: number;
  visible?: boolean;
}

export function TabBar<K extends string>({
  tabs,
  active,
  onChange,
}: {
  tabs: TabItem<K>[];
  active: K;
  onChange: (next: K) => void;
}) {
  return (
    <div className="flex items-center gap-1 border-b border-[#DCE1E7] dark:border-[#2C3235] overflow-x-auto">
      {tabs
        .filter((t) => t.visible !== false)
        .map((t) => {
          const Icon = t.icon;
          const isActive = active === t.key;
          return (
            <button
              key={t.key}
              type="button"
              onClick={() => onChange(t.key)}
              className={`relative inline-flex items-center gap-2 px-3.5 py-2 text-[13px] font-medium whitespace-nowrap transition-colors cursor-pointer ${
                isActive
                  ? 'text-[#24292E] dark:text-[#F0F2F5]'
                  : 'text-slate-500 hover:text-slate-800 dark:text-[#8E95A5] dark:hover:text-[#CCCCDC]'
              }`}
            >
              {Icon && (
                <Icon
                  className={`h-3.5 w-3.5 shrink-0 ${isActive ? 'text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]' : ''}`}
                />
              )}
              <span>{t.label}</span>
              {t.count !== undefined && (
                <span
                  className={`rounded px-1.5 py-0.5 text-[10.5px] tabular-nums ${
                    isActive
                      ? 'bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                      : 'bg-slate-200/70 dark:bg-[#22252B] text-slate-600 dark:text-[#8E95A5]'
                  }`}
                >
                  {t.count}
                </span>
              )}
              {isActive && (
                <span
                  className="absolute inset-x-0 bottom-0 h-[2px]"
                  style={{
                    backgroundImage: 'linear-gradient(to right, var(--velda-rail-from), var(--velda-rail-to))',
                  }}
                />
              )}
            </button>
          );
        })}
    </div>
  );
}

export type SortDir = 'asc' | 'desc';

export interface SortState {
  key: string;
  dir: SortDir;
}

export type TableHeader =
  | string
  | {
      label: string;
      sortKey?: string;
    };

export function cycleSort(prev: SortState | null, key: string): SortState | null {
  if (!prev || prev.key !== key) return { key, dir: 'asc' };
  if (prev.dir === 'asc') return { key, dir: 'desc' };
  return null;
}

export function sortRows<T>(
  rows: T[],
  sort: SortState | null,
  accessors: Record<string, (row: T) => string | number | boolean | null | undefined>,
): T[] {
  if (!sort) return rows;
  const get = accessors[sort.key];
  if (!get) return rows;
  const dir = sort.dir === 'asc' ? 1 : -1;
  return [...rows].sort((a, b) => {
    const va = get(a);
    const vb = get(b);
    if (va == null && vb == null) return 0;
    if (va == null) return 1;
    if (vb == null) return -1;
    if (typeof va === 'number' && typeof vb === 'number') return (va - vb) * dir;
    if (typeof va === 'boolean' && typeof vb === 'boolean') return (Number(va) - Number(vb)) * dir;
    return String(va).localeCompare(String(vb), undefined, { numeric: true, sensitivity: 'base' }) * dir;
  });
}

export function Table({
  headers,
  sort,
  onSort,
  children,
}: {
  headers: TableHeader[];
  sort?: SortState | null;
  onSort?: (next: SortState | null) => void;
  children: ReactNode;
}) {
  return (
    <div className="overflow-x-auto">
      <table className="w-full text-left border-collapse">
        <thead>
          <tr className="border-b border-[#DCE1E7] dark:border-[#2C3235] text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
            {headers.map((h) => {
              const label = typeof h === 'string' ? h : h.label;
              const sortKey = typeof h === 'string' ? undefined : h.sortKey;
              if (!sortKey || !onSort) {
                return (
                  <th key={label} className="py-2 px-2.5 font-medium select-none whitespace-nowrap">
                    {label}
                  </th>
                );
              }
              const activeDir = sort?.key === sortKey ? sort.dir : null;
              const tooltip =
                activeDir === 'asc'
                  ? 'Sorted ascending — click for descending'
                  : activeDir === 'desc'
                    ? 'Sorted descending — click to clear sort'
                    : 'Click to sort ascending';
              return (
                <th key={label} className="py-2 px-2.5 font-medium select-none whitespace-nowrap">
                  <button
                    type="button"
                    title={tooltip}
                    onClick={() => onSort(cycleSort(sort ?? null, sortKey))}
                    className={cn(
                      'inline-flex items-center gap-1 uppercase tracking-wider cursor-pointer transition-colors group',
                      activeDir
                        ? 'text-[#24292E] dark:text-[#F0F2F5]'
                        : 'hover:text-[#24292E] dark:hover:text-[#CCCCDC]',
                    )}
                  >
                    <span>{label}</span>
                    {activeDir === 'asc' ? (
                      <ArrowUp className="h-3 w-3 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] shrink-0" />
                    ) : activeDir === 'desc' ? (
                      <ArrowDown className="h-3 w-3 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] shrink-0" />
                    ) : (
                      <ArrowUpDown className="h-3 w-3 opacity-35 group-hover:opacity-80 shrink-0" />
                    )}
                  </button>
                </th>
              );
            })}
          </tr>
        </thead>
        <tbody className="divide-y divide-slate-100 dark:divide-[#23272e] text-[12.5px]">
          {children}
        </tbody>
      </table>
    </div>
  );
}
