import { useState } from 'react';
import { Eye, EyeOff, Lock, Plus, Trash2 } from 'lucide-react';
import { Badge, Button, Input } from '../../components/ui';

const SECRET_MASK = '••••••••';

export function SealedEnvEditor({
  value,
  onChange,
  disabled,
}: {
  value: Record<string, string>;
  onChange: (next: Record<string, string>) => void;
  disabled?: boolean;
}) {
  const [newKey, setNewKey] = useState('');
  const [newVal, setNewVal] = useState('');
  const [showVal, setShowVal] = useState(false);
  const entries = Object.entries(value);

  const addVar = () => {
    const k = newKey.trim();
    if (!k || !newVal) return;
    onChange({ ...value, [k]: newVal });
    setNewKey('');
    setNewVal('');
    setShowVal(false);
  };

  const removeVar = (k: string) => {
    const next = { ...value };
    delete next[k];
    onChange(next);
  };

  return (
    <div className="space-y-2">
      {entries.length > 0 && (
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
          {entries.map(([k, v]) => (
            <div key={k} className="flex items-center justify-between gap-2 px-3 py-1.5 text-xs">
              <div className="flex items-center gap-2 min-w-0">
                <Lock className="w-3 h-3 text-amber-500 shrink-0" />
                <code className="mono font-medium truncate">{k}</code>
                <Badge tone={v === SECRET_MASK ? 'neutral' : 'emerald'} className="mono">
                  {v === SECRET_MASK ? 'sealed' : 'pending save'}
                </Badge>
              </div>
              {!disabled && (
                <Button size="sm" variant="ghost" type="button" onClick={() => removeVar(k)}>
                  <Trash2 className="w-3.5 h-3.5 text-rose-500" />
                </Button>
              )}
            </div>
          ))}
        </div>
      )}
      {!disabled && (
        <div className="grid grid-cols-1 md:grid-cols-12 gap-2">
          <div className="md:col-span-4">
            <Input
              value={newKey}
              onChange={(e) => setNewKey(e.target.value)}
              placeholder="KEY (e.g. API_KEY)"
              className="mono text-xs"
            />
          </div>
          <div className="md:col-span-6 relative">
            <Input
              type={showVal ? 'text' : 'password'}
              value={newVal}
              onChange={(e) => setNewVal(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  addVar();
                }
              }}
              placeholder="Value (write-only, always sealed)"
              className="mono text-xs pr-8"
            />
            <button
              type="button"
              tabIndex={-1}
              onClick={() => setShowVal((v) => !v)}
              className="absolute right-2 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-600 dark:hover:text-slate-200"
              aria-label={showVal ? 'Hide value' : 'Show value'}
            >
              {showVal ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
            </button>
          </div>
          <div className="md:col-span-2">
            <Button
              type="button"
              size="sm"
              variant="secondary"
              className="w-full"
              disabled={!newKey.trim() || !newVal}
              onClick={addVar}
            >
              <Plus className="w-3.5 h-3.5" /> Add
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}
