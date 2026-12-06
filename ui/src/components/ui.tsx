import type { ComponentType, ReactNode, ButtonHTMLAttributes, InputHTMLAttributes, SelectHTMLAttributes, TextareaHTMLAttributes } from 'react';
import { X } from 'lucide-react';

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
      className={`rounded-md border border-slate-200 dark:border-gf-border bg-white dark:bg-gf-panel shadow-xs ${className}`}
    >
      {(title || actions) && (
        <div className="flex items-center justify-between gap-3 px-4 py-2.5 border-b border-slate-200 dark:border-gf-border">
          <div>
            {title && (
              <h2 className="text-[13px] font-semibold text-slate-900 dark:text-[#f0f2f5]">
                {title}
              </h2>
            )}
            {subtitle && (
              <p className="text-[11px] text-slate-500 dark:text-[#8e95a5] mt-0.5">{subtitle}</p>
            )}
          </div>
          {actions && <div className="flex items-center gap-2 shrink-0">{actions}</div>}
        </div>
      )}
      <div className="p-4">{children}</div>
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
    <div className="flex flex-wrap items-start justify-between gap-3 mb-4">
      <div>
        <div className="flex items-center gap-2.5">
          <h1 className="text-lg font-semibold text-slate-900 dark:text-[#f0f2f5] tracking-tight">
            {title}
          </h1>
          {badge}
        </div>
        {subtitle && (
          <p className="text-[12px] text-slate-500 dark:text-[#8e95a5] mt-0.5">{subtitle}</p>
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
  const base =
    'inline-flex items-center justify-center gap-1.5 rounded font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed cursor-pointer';
  const sizes = {
    sm: 'px-2.5 py-1 text-[12px]',
    md: 'px-3 py-1.5 text-[12.5px]',
  };
  const variants: Record<ButtonVariant, string> = {
    primary: 'bg-velda-500 hover:bg-velda-600 text-white border border-transparent',
    amber: 'bg-ember-500 hover:bg-ember-600 text-white border border-transparent',
    secondary:
      'bg-slate-100 hover:bg-slate-200 dark:bg-gf-elevated dark:hover:bg-[#2c3038] text-slate-800 dark:text-[#e6e9ef] border border-slate-300 dark:border-gf-border',
    danger:
      'bg-rose-600/15 hover:bg-rose-600/25 text-rose-700 dark:text-[#ff7383] border border-rose-500/30',
    ghost:
      'bg-transparent hover:bg-slate-100 dark:hover:bg-gf-elevated text-slate-600 dark:text-[#a6adc8] border border-transparent',
  };
  return <button className={`${base} ${sizes[size]} ${variants[variant]} ${className}`} {...props} />;
}

type BadgeTone = 'neutral' | 'blue' | 'green' | 'amber' | 'red' | 'purple';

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
      'bg-slate-100 dark:bg-[#262a32] text-slate-700 dark:text-[#c7d0d9] border-slate-200 dark:border-[#343a44]',
    blue: 'bg-blue-500/12 text-blue-700 dark:text-[#6ea8fe] border-blue-500/25',
    green: 'bg-emerald-500/12 text-emerald-700 dark:text-[#73bf69] border-emerald-500/25',
    amber: 'bg-amber-500/15 text-amber-800 dark:text-[#ff9830] border-amber-500/30',
    red: 'bg-rose-500/12 text-rose-700 dark:text-[#ff7383] border-rose-500/25',
    purple: 'bg-purple-500/12 text-purple-700 dark:text-[#b877d9] border-purple-500/25',
  };
  return (
    <span
      className={`inline-flex items-center gap-1 px-1.5 py-0.5 text-[11px] font-medium rounded border ${tones[tone]} ${className}`}
    >
      {children}
    </span>
  );
}

export function Input({ className = '', ...props }: InputHTMLAttributes<HTMLInputElement>) {
  return (
    <input
      className={`w-full rounded border border-slate-300 dark:border-gf-border bg-white dark:bg-[#111217] px-2.5 py-1.5 text-[12.5px] text-slate-900 dark:text-[#f0f2f5] placeholder:text-slate-400 dark:placeholder:text-[#666d7a] focus:outline-none focus:border-velda-400 ${className}`}
      {...props}
    />
  );
}

export function Select({ className = '', ...props }: SelectHTMLAttributes<HTMLSelectElement>) {
  return (
    <select
      className={`w-full rounded border border-slate-300 dark:border-gf-border bg-white dark:bg-[#111217] px-2.5 py-1.5 text-[12.5px] text-slate-900 dark:text-[#f0f2f5] focus:outline-none focus:border-velda-400 ${className}`}
      {...props}
    />
  );
}

export function Textarea({ className = '', ...props }: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return (
    <textarea
      className={`w-full rounded border border-slate-300 dark:border-gf-border bg-white dark:bg-[#111217] px-2.5 py-1.5 text-[12.5px] text-slate-900 dark:text-[#f0f2f5] placeholder:text-slate-400 dark:placeholder:text-[#666d7a] focus:outline-none focus:border-velda-400 ${className}`}
      {...props}
    />
  );
}

export function Field({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: ReactNode;
}) {
  return (
    <label className="block space-y-1">
      <div className="flex items-center justify-between">
        <span className="text-[11.5px] font-medium text-slate-700 dark:text-[#c7d0d9]">{label}</span>
        {hint && <span className="text-[11px] text-slate-400 dark:text-[#7c8496]">{hint}</span>}
      </div>
      {children}
    </label>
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
    blue: 'border-t-[#5794f2]',
    green: 'border-t-[#73bf69]',
    amber: 'border-t-[#ff9830]',
    red: 'border-t-[#f2495c]',
    neutral: 'border-t-slate-400 dark:border-t-[#4e5563]',
  };
  return (
    <div
      className={`rounded-md border border-slate-200 dark:border-gf-border border-t-2 ${accent[tone]} bg-white dark:bg-gf-panel px-4 py-3`}
    >
      <div className="text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8e95a5] font-medium">
        {label}
      </div>
      <div className="text-xl font-semibold text-slate-900 dark:text-[#f0f2f5] tabular-nums mt-1">
        {value}
      </div>
      {sub && <div className="text-[11px] text-slate-500 dark:text-[#8e95a5] mt-0.5">{sub}</div>}
    </div>
  );
}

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
  if (!open) return null;
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-[1px] p-4">
      <div
        className={`w-full ${width} max-h-[90vh] flex flex-col rounded-md border border-slate-200 dark:border-gf-border bg-white dark:bg-gf-panel shadow-2xl`}
      >
        <div className="flex items-center justify-between px-4 py-3 border-b border-slate-200 dark:border-gf-border">
          <div>
            <h3 className="text-[14px] font-semibold text-slate-900 dark:text-[#f0f2f5]">{title}</h3>
            {subtitle && (
              <p className="text-[11.5px] text-slate-500 dark:text-[#8e95a5]">{subtitle}</p>
            )}
          </div>
          <button
            type="button"
            onClick={onClose}
            className="p-1 rounded hover:bg-slate-100 dark:hover:bg-gf-elevated text-slate-500 cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>
        <div className="p-4 overflow-y-auto flex-1">{children}</div>
      </div>
    </div>
  );
}

export function EmptyState({ title, description }: { title: string; description?: string }) {
  return (
    <div className="py-10 text-center text-slate-500 dark:text-[#8e95a5]">
      <div className="text-[13px] font-medium text-slate-700 dark:text-[#c7d0d9]">{title}</div>
      {description && <div className="text-[12px] mt-1">{description}</div>}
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
                  className={`h-3.5 w-3.5 shrink-0 ${isActive ? 'text-[#FF9830]' : ''}`}
                />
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

export function Table({
  headers,
  children,
}: {
  headers: string[];
  children: ReactNode;
}) {
  return (
    <div className="overflow-x-auto">
      <table className="w-full text-left border-collapse">
        <thead>
          <tr className="border-b border-slate-200 dark:border-gf-border text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8e95a5]">
            {headers.map((h) => (
              <th key={h} className="py-2 px-3 font-medium">
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="divide-y divide-slate-100 dark:divide-[#23272e] text-[12.5px]">
          {children}
        </tbody>
      </table>
    </div>
  );
}
