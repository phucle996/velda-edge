import type { ButtonHTMLAttributes, ReactNode } from 'react';
import { cn } from './cn';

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
          <div className={subtitle ? 'min-w-0 flex-1' : 'shrink-0'}>
            {title && (
              <h2 className="text-[13px] font-semibold text-[#24292E] dark:text-[#F0F2F5] whitespace-nowrap">
                {title}
              </h2>
            )}
            {subtitle && (
              <p className="text-[11px] text-slate-500 dark:text-[#8E95A5] mt-0.5 break-words">{subtitle}</p>
            )}
          </div>
          {actions && <div className="flex flex-wrap items-center gap-2 max-w-full">{actions}</div>}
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
    <div className="flex flex-wrap items-start justify-between gap-3 pb-4 border-b border-[#DCE1E7] dark:border-[#2C3235]">
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2.5 flex-wrap">
          <h1 className="text-[20px] font-semibold text-[#24292E] dark:text-[#F0F2F5] leading-snug">
            {title}
          </h1>
          {badge}
        </div>
        {subtitle && (
          <p className="mt-0.5 text-xs text-slate-500 dark:text-[#8E95A5]">{subtitle}</p>
        )}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2 max-w-full">{actions}</div>}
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
      'bg-[var(--velda-accent)] text-white hover:bg-[var(--velda-accent-hover)] dark:bg-[var(--velda-accent-dark)] dark:hover:bg-[var(--velda-accent-dark-hover)]',
    amber: 'bg-[#FF780A] text-white hover:bg-[#F05A28]',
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
        checked ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)]' : 'bg-slate-300 dark:bg-[#343942]',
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
