import { useLocation, useNavigate } from 'react-router-dom';
import { ArrowLeft, Compass, Home } from 'lucide-react';
import { Badge, Button, Panel } from '../../components/ui';

export function NotFoundPage() {
  const location = useLocation();
  const navigate = useNavigate();

  return (
    <div className="py-12 max-w-xl mx-auto">
      <Panel>
        <div className="py-8 px-4 flex flex-col items-center text-center space-y-4">
          <div className="w-12 h-12 rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F4F5F5] dark:bg-[#141619] flex items-center justify-center text-slate-500 dark:text-[#8E95A5]">
            <Compass className="w-6 h-6" />
          </div>

          <div className="space-y-1.5">
            <Badge tone="amber" className="mono">
              404 · NOT FOUND
            </Badge>
            <h1 className="text-lg font-semibold text-[#24292E] dark:text-[#F0F2F5]">
              Page not found
            </h1>
            <p className="text-[13px] text-slate-500 dark:text-[#8E95A5] max-w-md">
              The route{' '}
              <code className="mono px-1.5 py-0.5 rounded bg-slate-100 dark:bg-[#111217] border border-slate-200 dark:border-[#2C3235] text-slate-700 dark:text-[#CCCCDC]">
                {location.pathname}
              </code>{' '}
              does not exist in the Velda Edge Control Plane.
            </p>
          </div>

          <div className="flex items-center gap-2 pt-2">
            <Button onClick={() => navigate(-1)}>
              <ArrowLeft className="w-3.5 h-3.5" /> Go Back
            </Button>
            <Button variant="primary" onClick={() => navigate('/')}>
              <Home className="w-3.5 h-3.5" /> Overview
            </Button>
          </div>
        </div>
      </Panel>
    </div>
  );
}
