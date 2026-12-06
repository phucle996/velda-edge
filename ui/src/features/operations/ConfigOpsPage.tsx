import { useState } from 'react';
import { toast } from 'sonner';
import { Download, Upload } from 'lucide-react';
import { apiRequest } from '../../api/client';
import { useAuth } from '../auth/AuthContext';
import { JsonEditor } from '../../components/JsonEditor';
import { Button, Field, PageHeader, Panel, Select, TabBar } from '../../components/ui';

type ConfigTab = 'export' | 'import';

export function ConfigOpsPage() {
  const { can } = useAuth();
  const canExport = can('config:export');
  const canImport = can('config:import');
  const [tab, setTab] = useState<ConfigTab>(canExport ? 'export' : 'import');
  const [includeReleases, setIncludeReleases] = useState(false);
  const [exported, setExported] = useState('');
  const [importMode, setImportMode] = useState<'merge' | 'replace'>('merge');
  const [importPayload, setImportPayload] = useState(
    JSON.stringify(
      {
        listeners: [],
        upstreams: [],
        tls: [],
        etp: [],
        plugins: [],
        routes: [],
      },
      null,
      2
    )
  );
  const [busy, setBusy] = useState(false);

  const exportNow = async () => {
    setBusy(true);
    try {
      const data = await apiRequest(
        `/api/v1/config/export?include_releases=${includeReleases ? 'true' : 'false'}`
      );
      setExported(JSON.stringify(data, null, 2));
      toast.success('Exported current 6-domain Working Draft');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Export failed');
    } finally {
      setBusy(false);
    }
  };

  const downloadFile = () => {
    window.location.href = `/api/v1/config/export?download=true&include_releases=${
      includeReleases ? 'true' : 'false'
    }`;
  };

  const importNow = async () => {
    setBusy(true);
    try {
      const parsed = JSON.parse(importPayload);
      const res = await apiRequest<{ note: string }>('/api/v1/config/import', {
        method: 'POST',
        body: { ...parsed, mode: importMode },
      });
      toast.success(res.note || 'Imported into Working Draft');
      window.dispatchEvent(new Event('velda:draft-changed'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Import failed');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader
        title="Declarative Config (Export / Import)"
        subtitle="Portable JSON backup & restore of all 6 domains into Working Draft (never auto-publishes)"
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
          subtitle="Download or inspect a full JSON snapshot of listeners, upstreams, routes, plugins, ETPs, and TLS"
          actions={
            <div className="flex items-center gap-2">
              <Button size="sm" onClick={() => void exportNow()} disabled={busy}>
                Preview JSON
              </Button>
              <Button size="sm" variant="primary" onClick={downloadFile}>
                <Download className="w-3.5 h-3.5" /> Download .json
              </Button>
            </div>
          }
        >
          <div className="space-y-3">
            <label className="flex items-center gap-2 text-[12px]">
              <input
                type="checkbox"
                checked={includeReleases}
                onChange={(e) => setIncludeReleases(e.target.checked)}
              />
              <span>Include release history metadata</span>
            </label>
            {exported ? (
              <pre className="rounded border border-slate-200 dark:border-gf-border bg-slate-50 dark:bg-[#0d0e12] p-3 text-[11.5px] mono overflow-auto max-h-[58vh]">
                {exported}
              </pre>
            ) : (
              <div className="text-[12px] text-slate-500 dark:text-[#8e95a5] py-8 text-center">
                Click "Preview JSON" or "Download .json" to generate a portable backup.
              </div>
            )}
          </div>
        </Panel>
      ) : (
        <Panel
          title="Import Into Working Draft"
          subtitle="Validates every item fail-fast before writing to Working Draft tables"
        >
          <div className="space-y-3">
            <Field label="Import Mode">
              <Select value={importMode} onChange={(e) => setImportMode(e.target.value as 'merge' | 'replace')}>
                <option value="merge">merge (upsert by ID, keep existing)</option>
                <option value="replace">replace (wipe draft tables and load bundle)</option>
              </Select>
            </Field>
            <JsonEditor label="Bundle Payload (JSON)" value={importPayload} onChange={setImportPayload} rows={16} />
            {canImport && (
              <div className="flex justify-end">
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
