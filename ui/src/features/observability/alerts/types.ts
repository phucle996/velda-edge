export type AlertChannelKind = 'slack' | 'discord' | 'telegram' | 'webhook';
export type AlertSource = 'metrics' | 'logs' | 'tls_cert';
export type AlertOperator = 'gt' | 'gte' | 'lt' | 'lte' | 'eq';
export type AlertSeverity = 'critical' | 'warning' | 'info';
export type AlertState = 'ok' | 'pending' | 'firing';

export interface AlertChannelView {
  id: string;
  name: string;
  kind: AlertChannelKind;
  config: Record<string, unknown>;
  configured_secrets: string[];
  enabled: boolean;
  created_at: string;
  updated_at: string;
}

export interface AlertRule {
  id: string;
  name: string;
  description: string;
  builtin: boolean;
  source: AlertSource;
  connection_id: string;
  query: string;
  operator: AlertOperator;
  threshold: number;
  eval_interval_sec: number;
  for_duration_sec: number;
  cooldown_sec: number;
  severity: AlertSeverity;
  channel_ids: string[];
  enabled: boolean;
  state: AlertState;
  pending_since?: string;
  last_eval_at?: string;
  last_fired_at?: string;
  silenced_until?: string;
  last_value?: number;
  last_detail: string;
  last_error: string;
  created_at: string;
  updated_at: string;
}

export interface DeliveryResult {
  channel_id: string;
  channel_name: string;
  kind: AlertChannelKind;
  ok: boolean;
  status_code?: number;
  error?: string;
}

export interface AlertEvent {
  id: number;
  rule_id: string;
  rule_name: string;
  severity: AlertSeverity;
  event_type: 'firing' | 'resolved' | 'test';
  value?: number;
  summary: string;
  deliveries: DeliveryResult[];
  created_at: string;
}

export interface AlertSummary {
  total_rules: number;
  enabled_rules: number;
  firing_rules: number;
  pending_rules: number;
  silenced_rules: number;
  channel_count: number;
}

export const OPERATOR_LABELS: Record<AlertOperator, string> = {
  gt: '>',
  gte: '>=',
  lt: '<',
  lte: '<=',
  eq: '==',
};

export const CHANNEL_KIND_META: Record<
  AlertChannelKind,
  { label: string; secretHint: string }
> = {
  slack: { label: 'Slack', secretHint: 'Incoming Webhook URL (write-only)' },
  discord: { label: 'Discord', secretHint: 'Discord Webhook URL (write-only)' },
  telegram: { label: 'Telegram', secretHint: 'Bot API Token (write-only) + Chat ID' },
  webhook: { label: 'Webhook', secretHint: 'HTTP POST URL + optional HMAC signing secret' },
};
