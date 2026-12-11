import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronDown } from 'lucide-react';
import { cn } from './cn';

export interface MultiSelectOption {
  value: string;
  label: string;
  description?: string;
}

export function MultiSelect({
  options,
  value,
  onChange,
  placeholder = 'Select options…',
  disabled,
  minSelected = 0,
  className = '',
}: {
  options: MultiSelectOption[];
  value: string[];
  onChange: (next: string[]) => void;
  placeholder?: string;
  disabled?: boolean;
  minSelected?: number;
  className?: string;
}) {
  const [open, setOpen] = useState(false);
  const [menuStyle, setMenuStyle] = useState<{
    top?: number;
    bottom?: number;
    left: number;
    width: number;
    maxHeight: number;
  } | null>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const selectedSet = useMemo(() => new Set(value), [value]);

  const positionMenu = useCallback(() => {
    const el = triggerRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const spaceBelow = window.innerHeight - rect.bottom - 12;
    const spaceAbove = rect.top - 12;
    const openUp = spaceBelow < 180 && spaceAbove > spaceBelow;
    const maxHeight = Math.max(120, Math.min(280, openUp ? spaceAbove : spaceBelow));
    const width = Math.max(rect.width, 220);
    const left = Math.min(rect.left, Math.max(8, window.innerWidth - width - 8));
    setMenuStyle(
      openUp
        ? { bottom: window.innerHeight - rect.top + 4, left, width, maxHeight }
        : { top: rect.bottom + 4, left, width, maxHeight },
    );
  }, []);

  useEffect(() => {
    if (!open) return;
    positionMenu();
    const onDocDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (triggerRef.current?.contains(target) || menuRef.current?.contains(target)) return;
      setOpen(false);
    };
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === 'Escape') setOpen(false);
    };
    window.addEventListener('mousedown', onDocDown);
    window.addEventListener('keydown', onKey);
    window.addEventListener('resize', positionMenu);
    window.addEventListener('scroll', positionMenu, true);
    return () => {
      window.removeEventListener('mousedown', onDocDown);
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('resize', positionMenu);
      window.removeEventListener('scroll', positionMenu, true);
    };
  }, [open, positionMenu]);

  const toggle = (val: string) => {
    if (selectedSet.has(val)) {
      if (value.length <= minSelected) return;
      onChange(value.filter((v) => v !== val));
      return;
    }
    const nextSet = new Set(value);
    nextSet.add(val);
    onChange(options.map((o) => o.value).filter((v) => nextSet.has(v)));
  };

  const hasExplicitWidth = /\bw-/.test(className);
  const selectedOptions = options.filter((o) => selectedSet.has(o.value));

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        aria-expanded={open}
        aria-haspopup="listbox"
        disabled={disabled}
        onClick={() => setOpen((o) => !o)}
        className={cn(
          !hasExplicitWidth && 'w-full',
          'inline-flex items-center justify-between gap-2 min-h-[34px] rounded-md border border-[#DCE1E7] bg-white px-2.5 py-1 text-[13px] text-[#24292E] transition-colors cursor-pointer',
          'hover:border-slate-300 focus:border-[var(--velda-accent)] focus:outline-none focus:ring-2 focus:ring-[var(--velda-accent-ring)]',
          'disabled:cursor-not-allowed disabled:bg-slate-50 disabled:text-slate-400',
          'dark:border-[#2C3235] dark:bg-[#111217] dark:text-[#E6E9F0] dark:hover:border-[#3E4552] dark:focus:border-[var(--velda-accent-dark)] dark:focus:ring-[var(--velda-accent-ring)] dark:disabled:bg-[#141619]',
          open && 'border-[var(--velda-accent)] ring-2 ring-[var(--velda-accent-ring)] dark:border-[var(--velda-accent-dark)]',
          className,
        )}
      >
        <span className="flex flex-wrap items-center gap-1 min-w-0 flex-1 text-left">
          {selectedOptions.length > 0 ? (
            selectedOptions.map((o) => (
              <span
                key={o.value}
                className="inline-flex items-center rounded bg-[var(--velda-accent-soft)] px-1.5 py-0.5 text-[11px] font-medium mono text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]"
              >
                {o.value}
              </span>
            ))
          ) : (
            <span className="text-slate-400 dark:text-[#6E7687]">{placeholder}</span>
          )}
        </span>
        <ChevronDown
          className={cn(
            'h-3.5 w-3.5 shrink-0 text-slate-400 dark:text-[#8E95A5] transition-transform duration-150',
            open && 'rotate-180 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]',
          )}
        />
      </button>

      {open &&
        menuStyle &&
        createPortal(
          <div
            ref={menuRef}
            role="listbox"
            aria-multiselectable="true"
            style={{
              position: 'fixed',
              top: menuStyle.top,
              bottom: menuStyle.bottom,
              left: menuStyle.left,
              width: menuStyle.width,
              maxHeight: menuStyle.maxHeight,
              zIndex: 90,
            }}
            className="overflow-y-auto rounded-lg border border-[#DCE1E7] dark:border-[#30363D] bg-white dark:bg-[#181B1F] p-1 shadow-xl shadow-black/15 dark:shadow-black/60"
          >
            {options.map((opt) => {
              const checked = selectedSet.has(opt.value);
              const locked = checked && value.length <= minSelected;
              return (
                <button
                  key={opt.value}
                  type="button"
                  role="option"
                  aria-selected={checked}
                  disabled={locked}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    toggle(opt.value);
                  }}
                  className={cn(
                    'w-full flex items-start gap-2.5 rounded-md px-2.5 py-1.5 text-left transition-colors cursor-pointer',
                    locked && 'opacity-70 cursor-not-allowed',
                    checked
                      ? 'bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                      : 'text-[#24292E] dark:text-[#CCCCDC] hover:bg-slate-100 dark:hover:bg-[#22252B]',
                  )}
                >
                  <span
                    className={cn(
                      'mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded border transition-colors',
                      checked
                        ? 'border-[var(--velda-accent)] bg-[var(--velda-accent)] text-white dark:border-[var(--velda-accent-dark)] dark:bg-[var(--velda-accent-dark)]'
                        : 'border-slate-300 dark:border-[#464D5B] bg-white dark:bg-[#111217]',
                    )}
                  >
                    {checked && <Check className="h-3 w-3 stroke-[2.5]" />}
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="block text-[12.5px] font-medium leading-snug">{opt.label}</span>
                    {opt.description && (
                      <span className="block text-[11px] leading-snug text-slate-500 dark:text-[#8E95A5] mt-0.5">
                        {opt.description}
                      </span>
                    )}
                  </span>
                </button>
              );
            })}
          </div>,
          document.body,
        )}
    </>
  );
}
