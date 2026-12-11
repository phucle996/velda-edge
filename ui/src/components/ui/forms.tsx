import type { ComponentProps, ReactNode, TextareaHTMLAttributes } from 'react';
import { cn } from './cn';

export function Input({ className = '', ...props }: ComponentProps<'input'>) {
  const hasExplicitWidth = /\bw-/.test(className);
  return (
    <input
      className={cn(
        !hasExplicitWidth && 'w-full',
        'rounded border border-[#DCE1E7] bg-white px-2.5 py-1.5 text-[13px] text-[#24292E] placeholder:text-slate-400 focus:border-[var(--velda-accent)] focus:outline-none focus:ring-2 focus:ring-[var(--velda-accent-ring)] disabled:bg-slate-50 disabled:text-slate-500 dark:border-[#2C3235] dark:bg-[#111217] dark:text-[#CCCCDC] dark:placeholder:text-[#6E7687] dark:focus:border-[var(--velda-accent-dark)] dark:disabled:bg-[#141619]',
        className,
      )}
      {...props}
    />
  );
}

export function Textarea({ className = '', ...props }: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return (
    <textarea
      className={cn(
        'w-full rounded border border-[#DCE1E7] bg-white px-2.5 py-1.5 text-[13px] text-[#24292E] placeholder:text-slate-400 focus:border-[var(--velda-accent)] focus:outline-none focus:ring-2 focus:ring-[var(--velda-accent-ring)] dark:border-[#2C3235] dark:bg-[#111217] dark:text-[#CCCCDC] dark:placeholder:text-[#6E7687] dark:focus:border-[var(--velda-accent-dark)]',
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
    <div className="min-w-0 space-y-1">
      <div className="flex min-w-0 items-baseline justify-between gap-2">
        <label className="shrink-0 whitespace-nowrap text-xs font-medium text-[#24292E] dark:text-[#CCCCDC]">
          {label}
          {required && <span className="ml-0.5 text-[#F2495C]">*</span>}
        </label>
        {hint && (
          <span className="min-w-0 truncate text-[11px] text-slate-400 dark:text-[#8E95A5]" title={hint}>
            {hint}
          </span>
        )}
      </div>
      {children}
    </div>
  );
}
