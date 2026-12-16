import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { Copy, Download, ShieldCheck, Upload } from 'lucide-react';
import { apiRequest, copyToClipboard } from '../../api/client';
import { useAuth } from '../../auth/AuthContext';
import { JsonEditor } from '../../components/JsonEditor';
import { Badge, Button, Field, PageHeader, Panel, Select, TabBar } from '../../components/ui';

type ConfigTab = 'export' | 'import';

interface SectionDef {
  key: string;
  label: string;
  desc: string;
}

const GATEWAY_SECTIONS: SectionDef[] = [
  { key: 'listeners', label: 'listeners', desc: 'Ingress ports & protocol configs' },
  { key: 'upstreams', label: 'upstreams', desc: 'Backend pools, LB & health checks' },
  { key: 'containers', label: 'containers', desc: 'Serverless .wasm workers & sealed env' },
  { key: 'routes', label: 'routes', desc: 'L7/L4 routing rules & plugin bindings' },
  { key: 'plugins', label: 'plugins', desc: 'Phased & background plugin specs' },
  { key: 'etp', label: 'etp', desc: 'External third-party providers' },
  { key: 'tls', label: 'tls', desc: 'SNI certificates & ALPN profiles' },
];

const GOVERNANCE_SECTIONS: SectionDef[] = [
  { key: 'active_release', label: 'active_release', desc: 'Currently live release revision' },
  { key: 'releases', label: 'releases', desc: 'Immutable release history (up to 50)' },
  { key: 'commits', label: 'commits', desc: 'Saved declarative commits' },
  { key: 'prs', label: 'prs', desc: 'Pull requests, diffs & review state' },
  { key: 'discussions', label: 'discussions', desc: 'Discussion threads & replies' },
  { key: 'roles', label: 'roles', desc: 'RBAC roles & permission bindings' },
  { key: 'obs_connections', label: 'obs_connections', desc: 'Observability data sources' },
];

const GATEWAY_KEYS = GATEWAY_SECTIONS.map((s) => s.key);
const ALL_KEYS = [...GATEWAY_SECTIONS, ...GOVERNANCE_SECTIONS].map((s) => s.key);

export function ConfigOpsPage() {
  const { t } = useTranslation();
  const { can } = useAuth();
  const canExport = can('config:export');
  const canImport = can('config:import');
  const [tab, setTab] = useState<ConfigTab>(canExport ? 'export' : 'import');
  const [selected, setSelected] = useState<string[]>([...GATEWAY_KEYS, 'active_release']);
  const [exported, setExported] = useState('');
  const [importMode, setImportMode] = useState<'merge' | 'replace'>('merge');
  const [importPayload, setImportPayload] = useState(
    JSON.stringify(
      {
        listeners: [],
        upstreams: [],
        containers: [],
        tls: [],
        etp: [],
        plugins: [],
        routes: [],
      },
      null,
      2,
    ),
  );
  const [busy, setBusy] = useState(false);
  const [dryRunResult, setDryRunResult] = useState<{ ok: boolean; title: string; detail: string } | null>(null);

  const toggleSection = (key: string) => {
    setSelected((prev) =>
      prev.includes(key) ? prev.filter((k) => k !== key) : [...prev, key],
    );
  };

  const includeParam = encodeURIComponent(selected.join(','));

  const exportNow = async () => {
    if (selected.length === 0) return;
    setBusy(true);
    try {
      const data = await apiRequest(`/api/v1/config/export?include=${includeParam}`);
      setExported(JSON.stringify(data, null, 2));
      toast.success(`Exported ${selected.length} section${selected.length > 1 ? 's' : ''}`);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Export failed');
    } finally {
      setBusy(false);
    }
  };

  const downloadFile = async () => {
    if (selected.length === 0) return;
    setBusy(true);
    try {
      const data = await apiRequest(`/api/v1/config/export?include=${includeParam}`);
      const json = JSON.stringify(data, null, 2);
      const blob = new Blob([json], { type: 'application/json;charset=utf-8' });
      const url = URL.createObjectURL(blob);
      const stamp = new Date().toISOString().replace(/[-:T]/g, '').slice(0, 14);
      const a = document.createElement('a');
      a.href = url;
      a.download = `velda-config-${stamp}.json`;
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
      toast.success(`Downloaded export (${selected.length} section${selected.length > 1 ? 's' : ''})`);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Download failed');
    } finally {
      setBusy(false);
    }
  };

  const handleCopyJson = async () => {
    if (!exported) return;
    const ok = await copyToClipboard(exported);
    if (ok) {
      toast.success('Copied export JSON to clipboard');
    } else {
      toast.error('Failed to copy to clipboard');
    }
  };

  const dryRunValidate = async () => {
    setBusy(true);
    setDryRunResult(null);
    try {
      const parsed = JSON.parse(importPayload);
      const res = await apiRequest<{
        mode: string;
        dry_run?: boolean;
        listeners: number;
        upstreams: number;
        containers?: number;
        tls: number;
        etp: number;
        plugins: number;
        routes: number;
        note: string;
      }>('/api/v1/config/import?dry_run=true', {
        method: 'POST',
        body: { ...parsed, mode: importMode },
      });
      const counts = [
        res.listeners ? `${res.listeners} listeners` : '',
        res.upstreams ? `${res.upstreams} upstreams` : '',
        res.containers ? `${res.containers} containers` : '',
        res.tls ? `${res.tls} tls` : '',
        res.etp ? `${res.etp} etp` : '',
        res.plugins ? `${res.plugins} plugins` : '',
        res.routes ? `${res.routes} routes` : '',
      ]
        .filter(Boolean)
        .join(', ');
      setDryRunResult({
        ok: true,
        title: `Dry-run passed (${res.mode})${counts ? ` · ${counts}` : ''}`,
        detail: res.note || 'Validation succeeded; no commit was created.',
      });
      toast.success('Dry-run validation passed (no changes written)');
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Dry-run validation failed';
      setDryRunResult({ ok: false, title: 'Dry-run validation failed', detail: msg });
      toast.error(msg);
    } finally {
      setBusy(false);
    }
  };

  const importNow = async () => {
    setBusy(true);
    try {
      const parsed = JSON.parse(importPayload);
      const res = await apiRequest<{ note: string; commit_id?: string }>('/api/v1/config/import', {
        method: 'POST',
        body: { ...parsed, mode: importMode },
      });
      setDryRunResult(null);
      toast.success(res.note || 'Staged imported configuration as a personal commit');
      window.dispatchEvent(new Event('velda:draft-changed'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Import failed');
    } finally {
      setBusy(false);
    }
  };

  const renderGroup = (title: string, items: SectionDef[]) => (
    <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F4F5F5]/60 dark:bg-[#111217]/60 p-3 space-y-2.5">
      <div className="flex items-center justify-between">
        <span className="text-[11.5px] font-semibold uppercase tracking-wide text-[#24292E] dark:text-[#F0F2F5]">
          {title}
        </span>
        <Badge tone="neutral">
          {items.filter((i) => selected.includes(i.key)).length}/{items.length}
        </Badge>
      </div>
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2">
        {items.map((item) => {
          const checked = selected.includes(item.key);
          return (
            <label
              key={item.key}
              className={`flex items-start gap-2 rounded border px-2.5 py-2 text-xs cursor-pointer transition-colors select-none ${
                checked
                  ? 'border-[var(--velda-accent)] bg-[var(--velda-accent-soft)] dark:border-[var(--velda-accent-dark)]'
                  : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] hover:border-slate-300 dark:hover:border-[#3c434d]'
              }`}
            >
              <input
                type="checkbox"
                className="mt-0.5"
                checked={checked}
                onChange={() => toggleSection(item.key)}
              />
              <span className="min-w-0">
                <span className="block mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  {item.label}
                </span>
                <span className="block text-[11px] text-slate-500 dark:text-[#8E95A5] truncate">
                  {item.desc}
                </span>
              </span>
            </label>
          );
        })}
      </div>
    </div>
  );

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.configOps.title')}
        subtitle={t('pages.configOps.subtitle')}
      />

      <TabBar<ConfigTab>
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'export', label: 'Export & Backup', icon: Download, visible: canExport },
          { key: 'import', label: 'Import Into Draft', icon: Upload, visible: canImport },
        ]}
      />

      {tab === 'export' ? (
        <Panel
          title="Export Backup Bundle"
          subtitle="Gateway domains export the active published Release; include commits/prs for unmerged Working Draft changes."
          actions={
            <div className="flex items-center gap-2">
              {exported && (
                <Button size="sm" variant="secondary" onClick={() => void handleCopyJson()}>
                  <Copy className="w-3.5 h-3.5" /> Copy JSON
                </Button>
              )}
              <Button size="sm" onClick={() => void exportNow()} disabled={busy || selected.length === 0}>
                Preview JSON
              </Button>
              <Button size="sm" variant="primary" onClick={downloadFile} disabled={busy || selected.length === 0}>
                <Download className="w-3.5 h-3.5" /> Download .json
              </Button>
            </div>
          }
        >
          <div className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-[11.5px] font-medium text-slate-500 dark:text-[#8E95A5] mr-1">
                  Presets:
                </span>
                <Button size="sm" variant="secondary" onClick={() => setSelected([...GATEWAY_KEYS])}>
                  Gateway Only
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() =>
                    setSelected([...GATEWAY_KEYS, 'active_release', 'commits', 'prs', 'discussions'])
                  }
                >
                  Gateway + PRs &amp; Commits
                </Button>
                <Button size="sm" variant="secondary" onClick={() => setSelected([...ALL_KEYS])}>
                  Full Backup (All)
                </Button>
                <Button size="sm" variant="ghost" onClick={() => setSelected([])}>
                  Clear
                </Button>
              </div>
              <span className="text-[11.5px] text-slate-500 dark:text-[#8E95A5] mono">
                {selected.length} / {ALL_KEYS.length} selected
              </span>
            </div>

            {renderGroup('Gateway Domains', GATEWAY_SECTIONS)}
            {renderGroup('Governance & Platform', GOVERNANCE_SECTIONS)}

            {exported ? (
              <pre className="rounded border border-slate-200 dark:border-gf-border bg-slate-50 dark:bg-[#0d0e12] p-3 text-[11.5px] mono overflow-auto max-h-[58vh]">
                {exported}
              </pre>
            ) : (
              <div className="text-[12px] text-slate-500 dark:text-[#8e95a5] py-8 text-center">
                {selected.length === 0
                  ? 'Select at least one section above to enable Preview or Download.'
                  : 'Click "Preview JSON" or "Download .json" to generate a portable backup.'}
              </div>
            )}
          </div>
        </Panel>
      ) : (
        <Panel
          title="Import as Staged Commit"
          subtitle="Validates every item fail-fast before staging as an isolated personal commit"
        >
          <div className="space-y-3">
            <Field label="Import Mode">
              <Select
                value={importMode}
                onChange={(e) => {
                  setImportMode(e.target.value as 'merge' | 'replace');
                  setDryRunResult(null);
                }}
              >
                <option value="merge">merge (upsert by ID, keep existing)</option>
                <option value="replace">replace (wipe draft tables and load bundle)</option>
              </Select>
            </Field>
            <JsonEditor
              label="Bundle Payload (JSON)"
              value={importPayload}
              onChange={(v) => {
                setImportPayload(v);
                setDryRunResult(null);
              }}
              rows={16}
            />
            {dryRunResult && (
              <div
                className={`rounded-md border px-3.5 py-2.5 text-xs ${
                  dryRunResult.ok
                    ? 'border-emerald-500/35 bg-emerald-500/10 text-emerald-800 dark:text-emerald-300'
                    : 'border-rose-500/35 bg-rose-500/10 text-rose-700 dark:text-[#FF7383]'
                }`}
              >
                <div className="font-semibold">{dryRunResult.title}</div>
                <div className="mt-0.5 opacity-90">{dryRunResult.detail}</div>
              </div>
            )}
            {canImport && (
              <div className="flex justify-end gap-2">
                <Button variant="secondary" onClick={() => void dryRunValidate()} disabled={busy}>
                  <ShieldCheck className="w-3.5 h-3.5" /> Dry-Run Validate
                </Button>
                <Button variant="amber" onClick={() => void importNow()} disabled={busy}>
                  <Upload className="w-3.5 h-3.5" /> Import Into Draft
                </Button>
              </div>
            )}
          </div>
        </Panel>
      )}
    </div>
  );
}
