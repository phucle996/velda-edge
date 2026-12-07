import {
  Children,
  Fragment,
  isValidElement,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ChangeEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactElement,
  type ReactNode,
  type SelectHTMLAttributes,
} from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronDown } from 'lucide-react';
import { cn } from './cn';

interface ParsedSelectOption {
  value: string;
  label: string;
  description?: string;
  disabled?: boolean;
}

function flattenNodeText(node: ReactNode): string {
  if (node == null || typeof node === 'boolean') return '';
  if (typeof node === 'string' || typeof node === 'number') return String(node);
  if (Array.isArray(node)) return node.map(flattenNodeText).join('');
  if (isValidElement<{ children?: ReactNode }>(node)) {
    return flattenNodeText(node.props.children);
  }
  return '';
}

function parseSelectOptions(children: ReactNode): ParsedSelectOption[] {
  const out: ParsedSelectOption[] = [];
  const walk = (nodes: ReactNode) => {
    Children.forEach(nodes, (child) => {
      if (!isValidElement(child)) return;
      if (child.type === Fragment || child.type === 'optgroup') {
        walk((child as ReactElement<{ children?: ReactNode }>).props.children);
        return;
      }
      if (child.type === 'option') {
        const props = (
          child as ReactElement<{
            value?: string | number | readonly string[];
            disabled?: boolean;
            children?: ReactNode;
          }>
        ).props;
        const rawText = flattenNodeText(props.children).trim();
        const val = props.value !== undefined ? String(props.value) : rawText;
        const dashIdx = rawText.indexOf(' — ');
        if (dashIdx > 0) {
          out.push({
            value: val,
            label: rawText.slice(0, dashIdx).trim(),
            description: rawText.slice(dashIdx + 3).trim(),
            disabled: Boolean(props.disabled),
          });
        } else {
          out.push({
            value: val,
            label: rawText || val,
            disabled: Boolean(props.disabled),
          });
        }
      }
    });
  };
  walk(children);
  return out;
}

export function Select({
  className = '',
  value,
  defaultValue,
  onChange,
  disabled,
  children,
  name,
  id,
  'aria-label': ariaLabel,
}: SelectHTMLAttributes<HTMLSelectElement>) {
  const options = useMemo(() => parseSelectOptions(children), [children]);
  const [internalVal, setInternalVal] = useState<string>(() =>
    defaultValue !== undefined ? String(defaultValue) : (options[0]?.value ?? ''),
  );
  const currentValue = value !== undefined ? String(value) : internalVal;
  const selected = options.find((o) => o.value === currentValue) ?? options[0];

  const [open, setOpen] = useState(false);
  const [activeIdx, setActiveIdx] = useState(0);
  const [menuStyle, setMenuStyle] = useState<{
    top?: number;
    bottom?: number;
    left: number;
    width: number;
    maxHeight: number;
  } | null>(null);

  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const computePosition = () => {
    const el = triggerRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const width = Math.min(Math.max(rect.width, 160), window.innerWidth - 16);
    const left = Math.min(Math.max(8, rect.left), window.innerWidth - width - 8);
    const spaceBelow = window.innerHeight - rect.bottom - 12;
    const spaceAbove = rect.top - 12;
    if (spaceBelow < 220 && spaceAbove > spaceBelow) {
      setMenuStyle({
        bottom: window.innerHeight - rect.top + 4,
        left,
        width,
        maxHeight: Math.max(120, Math.min(280, spaceAbove - 4)),
      });
    } else {
      setMenuStyle({
        top: rect.bottom + 4,
        left,
        width,
        maxHeight: Math.max(120, Math.min(280, spaceBelow - 4)),
      });
    }
  };

  const openMenu = () => {
    if (disabled || options.length === 0) return;
    computePosition();
    const curIdx = options.findIndex((o) => o.value === currentValue);
    setActiveIdx(curIdx >= 0 ? curIdx : 0);
    setOpen(true);
  };

  const commitValue = (opt: ParsedSelectOption) => {
    if (opt.disabled) return;
    if (value === undefined) setInternalVal(opt.value);
    if (onChange) {
      const synthetic = {
        target: { value: opt.value, name: name ?? '' },
        currentTarget: { value: opt.value, name: name ?? '' },
      } as ChangeEvent<HTMLSelectElement>;
      onChange(synthetic);
    }
    setOpen(false);
    triggerRef.current?.focus();
  };

  useEffect(() => {
    if (!open) return;
    const onMouseDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (triggerRef.current?.contains(target) || menuRef.current?.contains(target)) return;
      setOpen(false);
    };
    const onScroll = (e: Event) => {
      if (menuRef.current && e.target instanceof Node && menuRef.current.contains(e.target)) return;
      setOpen(false);
    };
    const onResize = () => computePosition();
    document.addEventListener('mousedown', onMouseDown);
    window.addEventListener('scroll', onScroll, true);
    window.addEventListener('resize', onResize);
    return () => {
      document.removeEventListener('mousedown', onMouseDown);
      window.removeEventListener('scroll', onScroll, true);
      window.removeEventListener('resize', onResize);
    };
  }, [open]);

  const handleKeyDown = (e: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return;
    if (e.key === 'Escape') {
      if (open) {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
      }
      return;
    }
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      if (!open) {
        openMenu();
      } else if (options[activeIdx]) {
        commitValue(options[activeIdx]);
      }
      return;
    }
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (!open) {
        openMenu();
        return;
      }
      setActiveIdx((prev) => {
        for (let step = 1; step <= options.length; step++) {
          const next = (prev + step) % options.length;
          if (!options[next].disabled) return next;
        }
        return prev;
      });
      return;
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (!open) {
        openMenu();
        return;
      }
      setActiveIdx((prev) => {
        for (let step = 1; step <= options.length; step++) {
          const next = (prev - step + options.length) % options.length;
          if (!options[next].disabled) return next;
        }
        return prev;
      });
    }
  };

  const hasExplicitWidth = /\bw-/.test(className);

  return (
    <>
      <button
        ref={triggerRef}
        id={id}
        type="button"
        role="combobox"
        aria-label={ariaLabel}
        aria-expanded={open}
        aria-haspopup="listbox"
        disabled={disabled}
        onClick={() => (open ? setOpen(false) : openMenu())}
        onKeyDown={handleKeyDown}
        className={cn(
          !hasExplicitWidth && 'w-full',
          'inline-flex items-center justify-between gap-2 min-h-[34px] rounded-md border border-[#DCE1E7] bg-white px-2.5 py-1.5 text-[13px] text-[#24292E] transition-colors cursor-pointer',
          'hover:border-slate-300 focus:border-[var(--velda-accent)] focus:outline-none focus:ring-2 focus:ring-[var(--velda-accent-ring)]',
          'disabled:cursor-not-allowed disabled:bg-slate-50 disabled:text-slate-400',
          'dark:border-[#2C3235] dark:bg-[#111217] dark:text-[#E6E9F0] dark:hover:border-[#3E4552] dark:focus:border-[var(--velda-accent-dark)] dark:focus:ring-[var(--velda-accent-ring)] dark:disabled:bg-[#141619] dark:disabled:text-[#6E7687]',
          open && 'border-[var(--velda-accent)] ring-2 ring-[var(--velda-accent-ring)] dark:border-[var(--velda-accent-dark)]',
          className,
        )}
      >
        <span className="flex items-center gap-1.5 min-w-0 flex-1 text-left">
          <span className="truncate">{selected?.label ?? '—'}</span>
          {selected?.description && (
            <span className="truncate text-[11.5px] text-slate-400 dark:text-[#7D8596]">
              · {selected.description}
            </span>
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
            {options.map((opt, idx) => {
              const isSelected = opt.value === currentValue;
              const isActive = idx === activeIdx;
              return (
                <button
                  key={`${opt.value}-${idx}`}
                  type="button"
                  role="option"
                  aria-selected={isSelected}
                  disabled={opt.disabled}
                  onMouseEnter={() => setActiveIdx(idx)}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    commitValue(opt);
                  }}
                  className={cn(
                    'w-full flex items-start justify-between gap-2 rounded-md px-2.5 py-1.5 text-left transition-colors cursor-pointer',
                    opt.disabled && 'opacity-45 cursor-not-allowed',
                    isSelected
                      ? 'bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                      : isActive
                        ? 'bg-slate-100 text-[#24292E] dark:bg-[#22252B] dark:text-[#F0F2F5]'
                        : 'text-[#24292E] dark:text-[#CCCCDC]',
                  )}
                >
                  <span className="min-w-0 flex-1">
                    <span className="block text-[12.5px] font-medium leading-snug truncate">
                      {opt.label}
                    </span>
                    {opt.description && (
                      <span className="block text-[11px] leading-snug text-slate-500 dark:text-[#8E95A5] mt-0.5 line-clamp-2">
                        {opt.description}
                      </span>
                    )}
                  </span>
                  {isSelected && (
                    <Check className="h-3.5 w-3.5 shrink-0 mt-0.5 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]" />
                  )}
                </button>
              );
            })}
          </div>,
          document.body,
        )}
    </>
  );
}
