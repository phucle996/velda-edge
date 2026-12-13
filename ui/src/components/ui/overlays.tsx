import { useEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, CheckCircle2, X } from 'lucide-react';
import { cn } from './cn';
import { Button } from './primitives';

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
  const drawerMaxWidth = remCap ? `min(calc(100vw - 1.5rem), ${remCap})` : 'min(calc(100vw - 1.5rem), 42rem)';

  const content = (
    <div
      className={cn(
        'fixed inset-0 z-50 flex justify-end transition-opacity duration-200 ease-out',
        visible ? 'opacity-100' : 'opacity-0 pointer-events-none',
      )}
    >
      <div className="fixed inset-0 bg-black/60 backdrop-blur-[1px]" onClick={onClose} />
      <div
        role="dialog"
        aria-modal="true"
        aria-label={view.title}
        style={{ maxWidth: drawerMaxWidth }}
        className={cn(
          'relative z-10 flex h-full w-full flex-col border-l border-[#DCE1E7] bg-white shadow-2xl dark:border-[#2C3235] dark:bg-[#181B1F]',
          'transform transition-transform duration-[240ms] ease-[cubic-bezier(0.22,1,0.36,1)]',
          visible ? 'translate-x-0' : 'translate-x-full',
        )}
      >
        <div className="flex items-start justify-between gap-3 border-b border-[#DCE1E7] px-5 py-3.5 dark:border-[#2C3235] shrink-0">
          <div className="min-w-0">
            <h2 className="text-[15px] font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate">
              {view.title}
            </h2>
            {view.subtitle && (
              <p className="mt-0.5 text-[11px] text-slate-500 dark:text-[#8E95A5] mono truncate">
                {view.subtitle}
              </p>
            )}
          </div>
          <button
            type="button"
            aria-label="Close drawer"
            onClick={onClose}
            className="rounded p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-700 dark:text-[#8E95A5] dark:hover:bg-[#22252B] dark:hover:text-[#F0F2F5] cursor-pointer shrink-0"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="flex-1 overflow-y-auto overflow-x-hidden px-5 py-4 space-y-4">{view.children}</div>
        {view.footer && (
          <div className="flex items-center justify-end gap-2 border-t border-[#DCE1E7] bg-[#F4F5F5] px-5 py-3 dark:border-[#2C3235] dark:bg-[#141619] shrink-0">
            {view.footer}
          </div>
        )}
      </div>
    </div>
  );

  return typeof document !== 'undefined' ? createPortal(content, document.body) : content;
}

export function ConfirmDialog({
  open,
  title,
  message,
  error,
  confirmLabel,
  danger = true,
  variant,
  busy = false,
  onCancel,
  onConfirm,
}: {
  open: boolean;
  title: string;
  message: ReactNode;
  error?: ReactNode;
  confirmLabel?: string;
  danger?: boolean;
  variant?: 'danger' | 'amber' | 'primary';
  busy?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  if (!open) return null;
  const resolvedVariant = variant ?? (danger ? 'danger' : 'amber');
  const dialog = (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-[1px]"
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy) onCancel();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="w-full max-w-md rounded-md border border-[#DCE1E7] bg-white p-5 shadow-2xl dark:border-[#2C3235] dark:bg-[#181B1F]"
      >
        <div className="flex items-start gap-3">
          <div
            className={cn(
              'rounded p-2 shrink-0',
              resolvedVariant === 'danger'
                ? 'bg-rose-50 text-rose-600 dark:bg-[#F2495C]/15 dark:text-[#FF6B7B]'
                : resolvedVariant === 'primary'
                  ? 'bg-blue-50 text-blue-600 dark:bg-blue-500/15 dark:text-blue-400'
                  : 'bg-amber-50 text-amber-600 dark:bg-[#FF9830]/15 dark:text-[#FF9830]',
            )}
          >
            {resolvedVariant === 'primary' ? (
              <CheckCircle2 className="h-5 w-5" />
            ) : (
              <AlertTriangle className="h-5 w-5" />
            )}
          </div>
          <div className="flex-1 min-w-0">
            <h3 className="text-[15px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">{title}</h3>
            <div className="mt-1.5 text-xs leading-relaxed text-slate-600 dark:text-[#8E95A5]">
              {message}
            </div>
            {error && (
              <div className="mt-3 rounded border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-xs text-rose-700 dark:text-rose-300">
                {error}
              </div>
            )}
          </div>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <Button variant="secondary" onClick={onCancel} disabled={busy}>
            {t('common.cancel')}
          </Button>
          <Button variant={resolvedVariant} onClick={onConfirm} disabled={busy}>
            {busy ? t('common.working') : (confirmLabel ?? t('common.confirm'))}
          </Button>
        </div>
      </div>
    </div>
  );
  return typeof document !== 'undefined' ? createPortal(dialog, document.body) : dialog;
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
  return (
    <Drawer open={open} title={title} subtitle={subtitle} onClose={onClose} width={width}>
      {children}
    </Drawer>
  );
}
