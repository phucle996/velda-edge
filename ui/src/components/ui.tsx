import {
  Children,
  Fragment,
  isValidElement,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type ChangeEvent,
  type ComponentProps,
  type ComponentType,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactElement,
  type ReactNode,
  type SelectHTMLAttributes,
  type TextareaHTMLAttributes,
} from 'react';
import { createPortal } from 'react-dom';
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  GitCommitHorizontal,
  MessageSquareText,
  X,
} from 'lucide-react';

export function cn(...classes: Array<string | false | null | undefined>): string {
  return classes.filter(Boolean).join(' ');
}

export function Panel({
  title,
  subtitle,
  actions,
  children,
  className = '',
}: {
  title?: string;
  subtitle?: string;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cn(
        'rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F]',
        className,
      )}
    >
      {(title || actions) && (
        <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-2.5 border-b border-[#DCE1E7] dark:border-[#2C3235]">
          <div>
            {title && (
              <h2 className="text-[13px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                {title}
              </h2>
            )}
            {subtitle && (
              <p className="text-[11px] text-slate-500 dark:text-[#8E95A5] mt-0.5">{subtitle}</p>
            )}
          </div>
          {actions && <div className="flex items-center gap-2 shrink-0">{actions}</div>}
        </div>
      )}
      <div className="p-4">{children}</div>
    </div>
  );
}

export function Card({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div
      className={cn(
        'rounded-md border border-[#DCE1E7] bg-white dark:border-[#2C3235] dark:bg-[#181B1F]',
        className,
      )}
    >
      {children}
    </div>
  );
}

export function PageHeader({
  title,
  subtitle,
  actions,
  badge,
}: {
  title: string;
  subtitle?: string;
  actions?: ReactNode;
  badge?: ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-start justify-between gap-4 pb-4 border-b border-[#DCE1E7] dark:border-[#2C3235]">
      <div>
        <div className="flex items-center gap-2.5">
          <h1 className="text-[20px] font-semibold text-[#24292E] dark:text-[#F0F2F5] leading-snug">
            {title}
          </h1>
          {badge}
        </div>
        {subtitle && (
          <p className="mt-0.5 text-xs text-slate-500 dark:text-[#8E95A5]">{subtitle}</p>
        )}
      </div>
      {actions && <div className="flex items-center gap-2 flex-wrap">{actions}</div>}
    </div>
  );
}

type ButtonVariant = 'primary' | 'secondary' | 'danger' | 'ghost' | 'amber';

export function Button({
  variant = 'secondary',
  size = 'md',
  className = '',
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: ButtonVariant;
  size?: 'sm' | 'md';
}) {
  const sizes = {
    sm: 'px-2.5 py-1 text-xs',
    md: 'px-3 py-1.5 text-[13px]',
  };
  const variants: Record<ButtonVariant, string> = {
    primary:
      'bg-[#3871DC] text-white hover:bg-[#3274D9] dark:bg-[#3871DC] dark:hover:bg-[#5794F2]',
    amber:
      'bg-[#FF780A] text-white hover:bg-[#F05A28]',
    secondary:
      'bg-white text-[#24292E] ring-1 ring-inset ring-[#DCE1E7] hover:bg-[#F4F5F5] dark:bg-[#22252B] dark:text-[#CCCCDC] dark:ring-[#343942] dark:hover:bg-[#2B3038]',
    danger:
      'bg-rose-600/15 hover:bg-rose-600/25 text-rose-700 dark:text-[#FF7383] ring-1 ring-inset ring-rose-500/30',
    ghost:
      'text-slate-600 hover:bg-slate-100 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:bg-[#22252B] dark:hover:text-[#F0F2F5]',
  };
  return (
    <button
      className={cn(
        'inline-flex items-center justify-center gap-1.5 rounded font-medium transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed',
        sizes[size],
        variants[variant],
        className,
      )}
      {...props}
    />
  );
}

export function Switch({
  checked,
  onChange,
  disabled,
  label,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
  label?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        'relative inline-flex h-[18px] w-8 shrink-0 items-center rounded-full transition-colors cursor-pointer disabled:opacity-50',
        checked ? 'bg-[#3871DC] dark:bg-[#5794F2]' : 'bg-slate-300 dark:bg-[#343942]',
      )}
    >
      <span
        className={cn(
          'inline-block h-3.5 w-3.5 transform rounded-full bg-white shadow-xs transition-transform',
          checked ? 'translate-x-4' : 'translate-x-0.5',
        )}
      />
    </button>
  );
}

type BadgeTone = 'neutral' | 'blue' | 'green' | 'amber' | 'red' | 'purple' | 'emerald' | 'rose' | 'cyan';

export function Badge({
  tone = 'neutral',
  children,
  className = '',
}: {
  tone?: BadgeTone;
  children: ReactNode;
  className?: string;
}) {
  const tones: Record<BadgeTone, string> = {
    neutral:
      'bg-slate-100 text-slate-700 ring-slate-200 dark:bg-[#22252B] dark:text-[#CCCCDC] dark:ring-[#343942]',
    blue: 'bg-blue-50 text-blue-700 ring-blue-200 dark:bg-[#5794F2]/12 dark:text-[#73A7FF] dark:ring-[#5794F2]/30',
    cyan: 'bg-blue-50 text-blue-700 ring-blue-200 dark:bg-[#5794F2]/12 dark:text-[#6E9FFF] dark:ring-[#5794F2]/30',
    green: 'bg-emerald-50 text-emerald-700 ring-emerald-200 dark:bg-[#73BF69]/12 dark:text-[#73BF69] dark:ring-[#73BF69]/30',
    emerald: 'bg-emerald-50 text-emerald-700 ring-emerald-200 dark:bg-[#73BF69]/12 dark:text-[#73BF69] dark:ring-[#73BF69]/30',
    amber: 'bg-amber-50 text-amber-800 ring-amber-200 dark:bg-[#FF9830]/12 dark:text-[#FF9830] dark:ring-[#FF9830]/30',
    red: 'bg-rose-50 text-rose-700 ring-rose-200 dark:bg-[#F2495C]/12 dark:text-[#FF6B7B] dark:ring-[#F2495C]/30',
    rose: 'bg-rose-50 text-rose-700 ring-rose-200 dark:bg-[#F2495C]/12 dark:text-[#FF6B7B] dark:ring-[#F2495C]/30',
    purple: 'bg-purple-50 text-purple-700 ring-purple-200 dark:bg-[#B877D9]/12 dark:text-[#CA95E5] dark:ring-[#B877D9]/30',
  };
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] font-medium ring-1 ring-inset',
        tones[tone],
        className,
      )}
    >
      {children}
    </span>
  );
}

export function Input({ className = '', ...props }: ComponentProps<'input'>) {
  const hasExplicitWidth = /\bw-/.test(className);
  return (
    <input
      className={cn(
        !hasExplicitWidth && 'w-full',
        'rounded border border-[#DCE1E7] bg-white px-2.5 py-1.5 text-[13px] text-[#24292E] placeholder:text-slate-400 focus:border-[#3871DC] focus:outline-none focus:ring-2 focus:ring-[#3871DC]/25 disabled:bg-slate-50 disabled:text-slate-500 dark:border-[#2C3235] dark:bg-[#111217] dark:text-[#CCCCDC] dark:placeholder:text-[#6E7687] dark:focus:border-[#5794F2] dark:disabled:bg-[#141619]',
        className,
      )}
      {...props}
    />
  );
}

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
          'hover:border-slate-300 focus:border-[#3871DC] focus:outline-none focus:ring-2 focus:ring-[#3871DC]/25',
          'disabled:cursor-not-allowed disabled:bg-slate-50 disabled:text-slate-400',
          'dark:border-[#2C3235] dark:bg-[#111217] dark:text-[#E6E9F0] dark:hover:border-[#3E4552] dark:focus:border-[#5794F2] dark:focus:ring-[#5794F2]/25 dark:disabled:bg-[#141619] dark:disabled:text-[#6E7687]',
          open && 'border-[#3871DC] ring-2 ring-[#3871DC]/25 dark:border-[#5794F2] dark:ring-[#5794F2]/25',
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
            open && 'rotate-180 text-[#3871DC] dark:text-[#5794F2]',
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
                      ? 'bg-[#3871DC]/10 text-[#3871DC] dark:bg-[#5794F2]/15 dark:text-[#73A7FF]'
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
                    <Check className="h-3.5 w-3.5 shrink-0 mt-0.5 text-[#3871DC] dark:text-[#5794F2]" />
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
          'hover:border-slate-300 focus:border-[#3871DC] focus:outline-none focus:ring-2 focus:ring-[#3871DC]/25',
          'disabled:cursor-not-allowed disabled:bg-slate-50 disabled:text-slate-400',
          'dark:border-[#2C3235] dark:bg-[#111217] dark:text-[#E6E9F0] dark:hover:border-[#3E4552] dark:focus:border-[#5794F2] dark:focus:ring-[#5794F2]/25 dark:disabled:bg-[#141619]',
          open && 'border-[#3871DC] ring-2 ring-[#3871DC]/25 dark:border-[#5794F2] dark:ring-[#5794F2]/25',
          className,
        )}
      >
        <span className="flex flex-wrap items-center gap-1 min-w-0 flex-1 text-left">
          {selectedOptions.length > 0 ? (
            selectedOptions.map((o) => (
              <span
                key={o.value}
                className="inline-flex items-center rounded bg-[#3871DC]/12 dark:bg-[#5794F2]/18 px-1.5 py-0.5 text-[11px] font-medium mono text-[#3871DC] dark:text-[#73A7FF]"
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
            open && 'rotate-180 text-[#3871DC] dark:text-[#5794F2]',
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
                      ? 'bg-[#3871DC]/10 text-[#3871DC] dark:bg-[#5794F2]/15 dark:text-[#73A7FF]'
                      : 'text-[#24292E] dark:text-[#CCCCDC] hover:bg-slate-100 dark:hover:bg-[#22252B]',
                  )}
                >
                  <span
                    className={cn(
                      'mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded border transition-colors',
                      checked
                        ? 'border-[#3871DC] bg-[#3871DC] text-white dark:border-[#5794F2] dark:bg-[#5794F2]'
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

export function Textarea({ className = '', ...props }: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return (
    <textarea
      className={cn(
        'w-full rounded border border-[#DCE1E7] bg-white px-2.5 py-1.5 text-[13px] text-[#24292E] placeholder:text-slate-400 focus:border-[#3871DC] focus:outline-none focus:ring-2 focus:ring-[#3871DC]/25 dark:border-[#2C3235] dark:bg-[#111217] dark:text-[#CCCCDC] dark:placeholder:text-[#6E7687] dark:focus:border-[#5794F2]',
        className,
      )}
      {...props}
    />
  );
}

export function Field({
  label,
  hint,
  required,
  children,
}: {
  label: string;
  hint?: string;
  required?: boolean;
  children: ReactNode;
}) {
  return (
    <div className="space-y-1">
      <div className="flex items-baseline justify-between gap-2">
        <label className="text-xs font-medium text-[#24292E] dark:text-[#CCCCDC]">
          {label}
          {required && <span className="ml-0.5 text-[#F2495C]">*</span>}
        </label>
        {hint && <span className="text-[11px] text-slate-400 dark:text-[#8E95A5]">{hint}</span>}
      </div>
      {children}
    </div>
  );
}

export function StatCard({
  label,
  value,
  sub,
  tone = 'blue',
}: {
  label: string;
  value: ReactNode;
  sub?: string;
  tone?: 'blue' | 'green' | 'amber' | 'red' | 'neutral';
}) {
  const accent: Record<string, string> = {
    blue: 'border-t-[#5794F2]',
    green: 'border-t-[#73BF69]',
    amber: 'border-t-[#FF9830]',
    red: 'border-t-[#F2495C]',
    neutral: 'border-t-slate-400 dark:border-t-[#4e5563]',
  };
  return (
    <div
      className={`rounded-md border border-[#DCE1E7] dark:border-[#2C3235] border-t-2 ${accent[tone]} bg-white dark:bg-[#181B1F] px-4 py-3`}
    >
      <div className="text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5] font-medium">
        {label}
      </div>
      <div className="text-xl font-semibold text-[#24292E] dark:text-[#F0F2F5] tabular-nums mt-1">
        {value}
      </div>
      {sub && <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] mt-0.5">{sub}</div>}
    </div>
  );
}

const DRAWER_MAX_REM: Record<string, string> = {
  'max-w-md': '28rem',
  'max-w-lg': '32rem',
  'max-w-xl': '36rem',
  'max-w-2xl': '42rem',
  'max-w-3xl': '48rem',
  'max-w-4xl': '56rem',
  'max-w-5xl': '64rem',
};

export function Drawer({
  open,
  onClose,
  title,
  subtitle,
  width = 'max-w-2xl',
  footer,
  children,
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  subtitle?: string;
  width?: string;
  footer?: ReactNode;
  children: ReactNode;
}) {
  const [rendered, setRendered] = useState(open);
  const [visible, setVisible] = useState(false);
  const snapshotRef = useRef({ title, subtitle, width, footer, children });

  if (open) {
    snapshotRef.current = { title, subtitle, width, footer, children };
  }

  useEffect(() => {
    if (open) {
      setRendered(true);
      let raf2 = 0;
      const raf1 = window.requestAnimationFrame(() => {
        raf2 = window.requestAnimationFrame(() => setVisible(true));
      });
      return () => {
        window.cancelAnimationFrame(raf1);
        window.cancelAnimationFrame(raf2);
      };
    }
    setVisible(false);
    const timer = window.setTimeout(() => setRendered(false), 240);
    return () => window.clearTimeout(timer);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose]);

  if (!rendered) return null;

  const view = open ? { title, subtitle, width, footer, children } : snapshotRef.current;
  const remCap = DRAWER_MAX_REM[view.width];
  const drawerMaxWidth = remCap ? `min(70vw, ${remCap})` : '70vw';

  return (
    <div
      className={cn(
        'fixed inset-0 z-50 flex justify-end transition-opacity duration-200 ease-out',
        visible ? 'opacity-100' : 'opacity-0 pointer-events-none',
      )}
    >
      <div className="fixed inset-0 bg-black/60 backdrop-blur-[1px]" onClick={onClose} />
      <div
        style={{ maxWidth: drawerMaxWidth }}
        className={cn(
          'relative z-10 flex h-full w-full flex-col border-l border-[#DCE1E7] bg-white shadow-2xl dark:border-[#2C3235] dark:bg-[#181B1F]',
          'transform transition-transform duration-[240ms] ease-[cubic-bezier(0.22,1,0.36,1)]',
          visible ? 'translate-x-0' : 'translate-x-full',
        )}
      >
        <div className="flex items-start justify-between border-b border-[#DCE1E7] px-5 py-3.5 dark:border-[#2C3235]">
          <div>
            <h2 className="text-[15px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">
              {view.title}
            </h2>
            {view.subtitle && (
              <p className="mt-0.5 text-[11px] text-slate-500 dark:text-[#8E95A5] mono">
                {view.subtitle}
              </p>
            )}
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-700 dark:text-[#8E95A5] dark:hover:bg-[#22252B] dark:hover:text-[#F0F2F5] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="flex-1 overflow-y-auto px-5 py-4 space-y-4">{view.children}</div>
        {view.footer && (
          <div className="flex items-center justify-end gap-2 border-t border-[#DCE1E7] bg-[#F4F5F5] px-5 py-3 dark:border-[#2C3235] dark:bg-[#141619]">
            {view.footer}
          </div>
        )}
      </div>
    </div>
  );
}

export function ConfirmDialog({
  open,
  title,
  message,
  confirmLabel = 'Confirm',
  danger = true,
  busy = false,
  onCancel,
  onConfirm,
}: {
  open: boolean;
  title: string;
  message: string;
  confirmLabel?: string;
  danger?: boolean;
  busy?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  if (!open) return null;
  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-[1px]"
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy) onCancel();
      }}
    >
      <div className="w-full max-w-md rounded-md border border-[#DCE1E7] bg-white p-5 shadow-2xl dark:border-[#2C3235] dark:bg-[#181B1F]">
        <div className="flex items-start gap-3">
          <div
            className={cn(
              'rounded p-2 shrink-0',
              danger
                ? 'bg-rose-50 text-rose-600 dark:bg-[#F2495C]/15 dark:text-[#FF6B7B]'
                : 'bg-amber-50 text-amber-600 dark:bg-[#FF9830]/15 dark:text-[#FF9830]',
            )}
          >
            <AlertTriangle className="h-5 w-5" />
          </div>
          <div className="flex-1">
            <h3 className="text-[15px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">{title}</h3>
            <p className="mt-1.5 text-xs leading-relaxed text-slate-600 dark:text-[#8E95A5]">
              {message}
            </p>
          </div>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <Button variant="secondary" onClick={onCancel} disabled={busy}>
            Cancel
          </Button>
          <Button variant={danger ? 'danger' : 'amber'} onClick={onConfirm} disabled={busy}>
            {busy ? 'Working…' : confirmLabel}
          </Button>
        </div>
      </div>
    </div>
  );
}

// Keep Modal alias wired directly to Drawer so any existing callers render as slide-over Drawers!
export function Modal({
  open,
  title,
  subtitle,
  onClose,
  children,
  width = 'max-w-2xl',
}: {
  open: boolean;
  title: string;
  subtitle?: string;
  onClose: () => void;
  children: ReactNode;
  width?: string;
}) {
  return (
    <Drawer open={open} title={title} subtitle={subtitle} onClose={onClose} width={width}>
      {children}
    </Drawer>
  );
}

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
  if (total <= limit && offset === 0) return null;
  const from = total === 0 ? 0 : offset + 1;
  const to = Math.min(offset + limit, total);
  return (
    <div className="flex items-center justify-between border-t border-[#DCE1E7] px-4 py-2 text-xs text-slate-500 dark:border-[#2C3235] dark:text-[#8E95A5]">
      <span className="tabular-nums">
        Showing <strong className="text-[#24292E] dark:text-[#F0F2F5]">{from}–{to}</strong> of{' '}
        <strong className="text-[#24292E] dark:text-[#F0F2F5]">{total}</strong>
      </span>
      <div className="flex items-center gap-1.5">
        <Button
          size="sm"
          variant="secondary"
          disabled={offset === 0}
          onClick={() => onChange(Math.max(0, offset - limit))}
        >
          <ChevronLeft className="h-3.5 w-3.5" /> Prev
        </Button>
        <Button
          size="sm"
          variant="secondary"
          disabled={offset + limit >= total}
          onClick={() => onChange(offset + limit)}
        >
          Next <ChevronRight className="h-3.5 w-3.5" />
        </Button>
      </div>
    </div>
  );
}

export function EmptyState({
  title,
  description,
  icon,
  action,
}: {
  title: string;
  description?: string;
  icon?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="flex flex-col items-center justify-center px-6 py-10 text-center">
      {icon && (
        <div className="rounded-md bg-slate-100 p-2.5 text-slate-400 dark:bg-[#22252B] dark:text-[#8E95A5] mb-2.5">
          {icon}
        </div>
      )}
      <div className="text-[13px] font-medium text-[#24292E] dark:text-[#F0F2F5]">{title}</div>
      {description && (
        <div className="mt-1 max-w-sm text-xs text-slate-500 dark:text-[#8E95A5]">{description}</div>
      )}
      {action && <div className="mt-3">{action}</div>}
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
                <Icon className={`h-3.5 w-3.5 shrink-0 ${isActive ? 'text-[#FF9830]' : ''}`} />
              )}
              <span>{t.label}</span>
              {t.count !== undefined && (
                <span
                  className={`rounded px-1.5 py-0.5 text-[10.5px] tabular-nums ${
                    isActive
                      ? 'bg-[#FF780A]/15 text-[#FF9830]'
                      : 'bg-slate-200/70 dark:bg-[#22252B] text-slate-600 dark:text-[#8E95A5]'
                  }`}
                >
                  {t.count}
                </span>
              )}
              {isActive && (
                <span className="absolute inset-x-0 bottom-0 h-[2px] bg-gradient-to-r from-[#FF780A] to-[#FF9830]" />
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
                  <th key={label} className="py-2 px-3 font-medium select-none">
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
                <th key={label} className="py-2 px-3 font-medium select-none">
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
                      <ArrowUp className="h-3 w-3 text-[#FF9830] shrink-0" />
                    ) : activeDir === 'desc' ? (
                      <ArrowDown className="h-3 w-3 text-[#FF9830] shrink-0" />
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

export function CommitButton({
  onCommit,
  defaultMessage,
  loading = false,
  disabled = false,
  canCommit = true,
}: {
  onCommit: (message: string) => void | Promise<void>;
  defaultMessage: string;
  loading?: boolean;
  disabled?: boolean;
  canCommit?: boolean;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [msgModalOpen, setMsgModalOpen] = useState(false);
  const [customMsg, setCustomMsg] = useState('');
  const [menuPos, setMenuPos] = useState<{ top?: number; bottom?: number; right: number } | null>(
    null,
  );
  const groupRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const positionMenu = useCallback(() => {
    const el = groupRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const spaceBelow = window.innerHeight - rect.bottom - 12;
    const openUp = spaceBelow < 140 && rect.top > 140;
    const right = Math.max(8, window.innerWidth - rect.right);
    setMenuPos(
      openUp ? { bottom: window.innerHeight - rect.top + 4, right } : { top: rect.bottom + 4, right },
    );
  }, []);

  useEffect(() => {
    if (!menuOpen) return;
    positionMenu();
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (groupRef.current?.contains(t) || menuRef.current?.contains(t)) return;
      setMenuOpen(false);
    };
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === 'Escape') setMenuOpen(false);
    };
    window.addEventListener('mousedown', onDown);
    window.addEventListener('keydown', onKey);
    window.addEventListener('resize', positionMenu);
    window.addEventListener('scroll', positionMenu, true);
    return () => {
      window.removeEventListener('mousedown', onDown);
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('resize', positionMenu);
      window.removeEventListener('scroll', positionMenu, true);
    };
  }, [menuOpen, positionMenu]);

  useEffect(() => {
    if (msgModalOpen) {
      const t = window.setTimeout(() => {
        inputRef.current?.focus();
        inputRef.current?.select();
      }, 20);
      return () => window.clearTimeout(t);
    }
  }, [msgModalOpen]);

  const isDisabled = disabled || loading;

  if (!canCommit) {
    return (
      <Button variant="primary" onClick={() => void onCommit(defaultMessage)} disabled={isDisabled}>
        <GitCommitHorizontal className="w-3.5 h-3.5" />
        {loading ? 'Saving…' : 'Save to Draft'}
      </Button>
    );
  }

  const submitCustom = () => {
    const msg = customMsg.trim() || defaultMessage;
    setMsgModalOpen(false);
    void onCommit(msg);
  };

  return (
    <>
      <div
        ref={groupRef}
        className="inline-flex items-stretch rounded-md shadow-xs bg-[#3871DC] hover:bg-[#2F63C7] dark:bg-[#5794F2] dark:hover:bg-[#4B87E8] text-white"
      >
        <button
          type="button"
          disabled={isDisabled}
          onClick={() => {
            setMenuOpen(false);
            void onCommit(defaultMessage);
          }}
          className="inline-flex items-center gap-1.5 rounded-l-md px-3 py-1.5 text-[12.5px] font-medium transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed hover:bg-black/10"
        >
          <GitCommitHorizontal className="w-3.5 h-3.5" />
          {loading ? 'Committing…' : 'Commit'}
        </button>
        <span className="w-px my-1 bg-white/25" />
        <button
          type="button"
          disabled={isDisabled}
          aria-label="Commit options"
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          onClick={() => setMenuOpen((o) => !o)}
          className="inline-flex items-center justify-center rounded-r-md px-2 py-1.5 transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed hover:bg-black/10"
        >
          <ChevronDown
            className={cn('w-3.5 h-3.5 transition-transform duration-150', menuOpen && 'rotate-180')}
          />
        </button>
      </div>

      {menuOpen &&
        menuPos &&
        createPortal(
          <div
            ref={menuRef}
            role="menu"
            style={{
              position: 'fixed',
              top: menuPos.top,
              bottom: menuPos.bottom,
              right: menuPos.right,
              zIndex: 95,
            }}
            className="w-64 rounded-lg border border-[#DCE1E7] dark:border-[#30363D] bg-white dark:bg-[#181B1F] p-1 shadow-xl shadow-black/15 dark:shadow-black/60"
          >
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                setMenuOpen(false);
                void onCommit(defaultMessage);
              }}
              className="w-full flex items-start gap-2 rounded-md px-2.5 py-2 text-left transition-colors cursor-pointer text-[#24292E] dark:text-[#E6E9F0] hover:bg-slate-100 dark:hover:bg-[#22252B]"
            >
              <GitCommitHorizontal className="w-3.5 h-3.5 mt-0.5 shrink-0 text-[#3871DC] dark:text-[#5794F2]" />
              <span className="min-w-0 flex-1">
                <span className="block text-[12.5px] font-medium leading-snug">Commit</span>
                <span className="block text-[11px] mono text-slate-500 dark:text-[#8E95A5] truncate mt-0.5">
                  {defaultMessage}
                </span>
              </span>
            </button>
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                setMenuOpen(false);
                setCustomMsg(defaultMessage);
                setMsgModalOpen(true);
              }}
              className="w-full flex items-start gap-2 rounded-md px-2.5 py-2 text-left transition-colors cursor-pointer text-[#24292E] dark:text-[#E6E9F0] hover:bg-slate-100 dark:hover:bg-[#22252B]"
            >
              <MessageSquareText className="w-3.5 h-3.5 mt-0.5 shrink-0 text-slate-500 dark:text-[#8E95A5]" />
              <span className="min-w-0 flex-1">
                <span className="block text-[12.5px] font-medium leading-snug">
                  Commit with message…
                </span>
                <span className="block text-[11px] text-slate-500 dark:text-[#8E95A5] mt-0.5">
                  Write a custom commit message
                </span>
              </span>
            </button>
          </div>,
          document.body,
        )}

      <Modal
        open={msgModalOpen}
        title="Commit with message"
        subtitle="Describe what changed in this configuration commit"
        onClose={() => setMsgModalOpen(false)}
        width="max-w-md"
      >
        <div className="space-y-4">
          <Field label="Commit Message" hint="leave blank to use auto-generated message">
            <Input
              ref={inputRef}
              value={customMsg}
              onChange={(e) => setCustomMsg(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  submitCustom();
                }
              }}
              placeholder={defaultMessage}
            />
          </Field>
          <div className="flex justify-end gap-2">
            <Button onClick={() => setMsgModalOpen(false)}>Cancel</Button>
            <Button variant="primary" onClick={submitCustom} disabled={isDisabled}>
              <GitCommitHorizontal className="w-3.5 h-3.5" />
              Commit
            </Button>
          </div>
        </div>
      </Modal>
    </>
  );
}
