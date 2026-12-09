import type { ComponentType } from 'react';
import {
  Activity,
  Bot,
  Code2,
  Cpu,
  Flame,
  Gauge,
  GitFork,
  HardDrive,
  KeyRound,
  Layers,
  Shield,
  Shuffle,
  Zap,
} from 'lucide-react';
import type { ETP, Plugin, Upstream } from '../../../api/types';

export type PluginPhase = Plugin['phase'];

export type PluginCategory =
  | 'Security'
  | 'Auth'
  | 'Traffic'
  | 'Transform'
  | 'Routing'
  | 'Caching'
  | 'Observability'
  | 'AI'
  | 'Chaos'
  | 'Serverless'
  | 'Custom';

export const PLUGIN_PHASES: PluginPhase[] = [
  'pre_route',
  'pre_upstream',
  'post_response',
  'background',
  'custom',
];

export const PLUGIN_CATEGORIES: PluginCategory[] = [
  'Security',
  'Auth',
  'Traffic',
  'Transform',
  'Routing',
  'Caching',
  'Observability',
  'AI',
  'Chaos',
  'Serverless',
  'Custom',
];

export interface PluginFormProps {
  config: Record<string, unknown>;
  onChange: (next: Record<string, unknown>) => void;
  etps: ETP[];
  upstreams: Upstream[];
}

export interface PluginDefinition {
  kind: string;
  name: string;
  phase: PluginPhase;
  category: PluginCategory;
  description: string;
  defaultId: string;
  allowedEtpKinds?: readonly string[];
  etpRequired?: boolean;
  defaultConfig: Record<string, unknown>;
  summarize: (cfg: Record<string, unknown>) => string;
  Form: ComponentType<PluginFormProps>;
}

export function phaseTone(phase: string): 'blue' | 'amber' | 'green' | 'purple' | 'emerald' {
  if (phase === 'pre_route') return 'blue';
  if (phase === 'pre_upstream') return 'amber';
  if (phase === 'post_response') return 'green';
  if (phase === 'custom') return 'emerald';
  return 'purple';
}

export function phaseDescription(phase: PluginPhase): string {
  switch (phase) {
    case 'pre_route':
      return 'Executes immediately after ingress decode, before route matching. Ideal for edge filtering, CORS preflight, and DDoS/WAF protection.';
    case 'pre_upstream':
      return 'Executes after a route matches and before forwarding to the upstream. Ideal for auth, rate limiting, caching lookup, and traffic shaping.';
    case 'post_response':
      return 'Executes on the upstream response before sending to the client. Ideal for security headers, compression, CORS, and cache storage.';
    case 'background':
      return 'Runs asynchronously on background workers across all Data Plane nodes (zero hot-path blocking). Active globally once published.';
    case 'custom':
      return 'In-process Wasm AOT plugin compiled to native machine code per edge core. Attachable to any traffic phase (pre_route, pre_upstream, post_response) in strict FIFO order.';
  }
}

export function categoryIcon(category: string): ComponentType<{ className?: string }> {
  switch (category) {
    case 'Security':
      return Shield;
    case 'Auth':
      return KeyRound;
    case 'Traffic':
      return Gauge;
    case 'Transform':
      return Shuffle;
    case 'Routing':
      return GitFork;
    case 'Caching':
      return HardDrive;
    case 'Observability':
      return Activity;
    case 'AI':
      return Cpu;
    case 'Chaos':
      return Flame;
    case 'Serverless':
      return Zap;
    case 'Custom':
      return Code2;
    case 'Protection':
      return Bot;
    default:
      return Layers;
  }
}

export function asRecord(v: unknown): Record<string, unknown> {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
}

export function asString(v: unknown, fallback = ''): string {
  return typeof v === 'string' ? v : fallback;
}

export function asNumber(v: unknown, fallback: number): number {
  return typeof v === 'number' && Number.isFinite(v) ? v : fallback;
}

export function asOptionalNumber(v: unknown): number | undefined {
  return typeof v === 'number' && Number.isFinite(v) ? v : undefined;
}

export function asBool(v: unknown, fallback = false): boolean {
  return typeof v === 'boolean' ? v : fallback;
}

export function asStringArray(v: unknown): string[] {
  return Array.isArray(v) ? v.map((x) => String(x)) : [];
}

export function asStringMap(v: unknown): Record<string, string> {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {};
  const out: Record<string, string> = {};
  for (const [k, val] of Object.entries(v as Record<string, unknown>)) {
    out[k] = String(val ?? '');
  }
  return out;
}

export function arrLen(v: unknown): number {
  return Array.isArray(v) ? v.length : 0;
}

export function objLen(v: unknown): number {
  return v && typeof v === 'object' && !Array.isArray(v) ? Object.keys(v).length : 0;
}
