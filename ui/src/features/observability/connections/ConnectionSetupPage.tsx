import { useEffect, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { toast } from 'sonner';
import { apiRequest } from '../../../api/client';
import type { ListResponse, ObsConnection, ObsProvider } from '../../../api/types';
import { useAuth } from '../../../auth/AuthContext';
import { ConfirmDialog, EmptyState, Button } from '../../../components/ui';
import { OBS_CATALOG, getCatalogItem } from './catalog';
import { ConnectionSetup } from './ConnectionSetup';

export function ConnectionSetupPage() {
  const { id, provider } = useParams<{ id?: string; provider?: string }>();
  const navigate = useNavigate();
  const { can } = useAuth();
  const canWrite = can('observability:connections:write');

  const [conn, setConn] = useState<ObsConnection | null>(null);
  const [loading, setLoading] = useState(Boolean(id));
  const [notFound, setNotFound] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<ObsConnection | null>(null);

  useEffect(() => {
    if (!id) {
      setConn(null);
      setLoading(false);
      setNotFound(false);
      return;
    }
    let cancelled = false;
    setLoading(true);
    setNotFound(false);
    void apiRequest<ListResponse<ObsConnection>>('/api/v1/obs/connections')
      .then((res) => {
        if (cancelled) return;
        const match = (res.items ?? []).find((c) => c.id === id) ?? null;
        if (!match) {
          setNotFound(true);
        } else {
          setConn(match);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          toast.error(err instanceof Error ? err.message : 'Failed to load data source');
          setNotFound(true);
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [id]);

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/obs/connections/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${deleteTarget.name}`);
      setDeleteTarget(null);
      navigate('/obs/connections', { replace: true });
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete data source');
    }
  };

  if (loading) {
    return (
      <div className="py-16 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
        Loading data source configuration…
      </div>
    );
  }

  if (id && notFound) {
    return (
      <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-8">
        <EmptyState
          title="Data source not found"
          description={`No observability connection exists with ID "${id}".`}
          action={
            <Button variant="primary" size="sm" onClick={() => navigate('/obs/connections')}>
              Back to Connections
            </Button>
          }
        />
      </div>
    );
  }

  const catalogMatch = id && conn
    ? getCatalogItem(conn.provider)
    : OBS_CATALOG.find((c) => c.provider === (provider as ObsProvider)) ?? OBS_CATALOG[0];

  return (
    <>
      <ConnectionSetup
        key={conn?.id ?? `new-${catalogMatch.provider}`}
        catalogItem={catalogMatch}
        initial={conn}
        canWrite={canWrite}
        onBack={() => navigate('/obs/connections')}
        onSaved={(saved) => {
          setConn(saved);
          if (!id) {
            navigate(`/obs/connections/${encodeURIComponent(saved.id)}`, { replace: true });
          }
        }}
        onDelete={(target) => setDeleteTarget(target)}
      />

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Observability Data Source?"
        message={`Delete connection "${deleteTarget?.name}" (${deleteTarget?.endpoint})?`}
        confirmLabel="Delete Connection"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </>
  );
}
