import { useCallback, useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { ChevronDown, GitCommitHorizontal, MessageSquareText } from 'lucide-react';
import { cn } from './cn';
import { Field, Input } from './forms';
import { Modal } from './overlays';
import { Button } from './primitives';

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
  const { t } = useTranslation();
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
        {loading ? t('common.saving') : t('common.saveToDraft')}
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
        className="inline-flex items-stretch rounded-md shadow-xs bg-[var(--velda-accent)] hover:bg-[var(--velda-accent-hover)] dark:bg-[var(--velda-accent-dark)] dark:hover:bg-[var(--velda-accent-dark-hover)] text-white"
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
          {loading ? t('common.committing') : t('common.commit')}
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
              <GitCommitHorizontal className="w-3.5 h-3.5 mt-0.5 shrink-0 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]" />
              <span className="min-w-0 flex-1">
                <span className="block text-[12.5px] font-medium leading-snug">{t('common.commit')}</span>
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
                  {t('common.commitWithMessage')}
                </span>
                <span className="block text-[11px] text-slate-500 dark:text-[#8E95A5] mt-0.5">
                  {t('common.commitWithMessageDesc')}
                </span>
              </span>
            </button>
          </div>,
          document.body,
        )}

      <Modal
        open={msgModalOpen}
        title={t('common.commitWithMessageTitle')}
        subtitle={t('common.commitWithMessageSubtitle')}
        onClose={() => setMsgModalOpen(false)}
        width="max-w-md"
      >
        <div className="space-y-4">
          <Field label={t('common.commitMessageLabel')} hint={t('common.commitMessageHint')}>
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
            <Button onClick={() => setMsgModalOpen(false)}>{t('common.cancel')}</Button>
            <Button variant="primary" onClick={submitCustom} disabled={isDisabled}>
              <GitCommitHorizontal className="w-3.5 h-3.5" />
              {t('common.commit')}
            </Button>
          </div>
        </div>
      </Modal>
    </>
  );
}
