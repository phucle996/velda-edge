package obs

import (
	"encoding/json"
	"time"
)

const (
	AlertChannelSlack    = "slack"
	AlertChannelDiscord  = "discord"
	AlertChannelTelegram = "telegram"
	AlertChannelWebhook  = "webhook"

	AlertSourceMetrics = "metrics"
	AlertSourceLogs    = "logs"
	AlertSourceTLSCert = "tls_cert"

	AlertStateOK      = "ok"
	AlertStatePending = "pending"
	AlertStateFiring  = "firing"

	AlertEventFiring   = "firing"
	AlertEventResolved = "resolved"
	AlertEventTest     = "test"
)

// AlertChannelView is the only channel representation returned over HTTP.
// Secrets are write-only and NEVER serialized back to the UI.
type AlertChannelView struct {
	ID                string         `json:"id"`
	Name              string         `json:"name"`
	Kind              string         `json:"kind"`
	Config            map[string]any `json:"config"`
	ConfiguredSecrets []string       `json:"configured_secrets"`
	Enabled           bool           `json:"enabled"`
	CreatedAt         time.Time      `json:"created_at"`
	UpdatedAt         time.Time      `json:"updated_at"`
}

type alertChannelRecord struct {
	ID         string
	Name       string
	Kind       string
	Config     map[string]any
	SecretsEnc string
	Enabled    bool
	CreatedAt  time.Time
	UpdatedAt  time.Time
}

type AlertChannelInput struct {
	ID      string            `json:"id"`
	Name    string            `json:"name"`
	Kind    string            `json:"kind"`
	Config  map[string]any    `json:"config"`
	Secrets map[string]string `json:"secrets"`
	Enabled *bool             `json:"enabled,omitempty"`
}

type AlertRule struct {
	ID              string     `json:"id"`
	Name            string     `json:"name"`
	Description     string     `json:"description"`
	Builtin         bool       `json:"builtin"`
	Source          string     `json:"source"`
	ConnectionID    string     `json:"connection_id"`
	Query           string     `json:"query"`
	Operator        string     `json:"operator"`
	Threshold       float64    `json:"threshold"`
	EvalIntervalSec int        `json:"eval_interval_sec"`
	ForDurationSec  int        `json:"for_duration_sec"`
	CooldownSec     int        `json:"cooldown_sec"`
	Severity        string     `json:"severity"`
	ChannelIDs      []string   `json:"channel_ids"`
	Enabled         bool       `json:"enabled"`
	State           string     `json:"state"`
	PendingSince    *time.Time `json:"pending_since,omitempty"`
	LastEvalAt      *time.Time `json:"last_eval_at,omitempty"`
	LastFiredAt     *time.Time `json:"last_fired_at,omitempty"`
	SilencedUntil   *time.Time `json:"silenced_until,omitempty"`
	LastValue       *float64   `json:"last_value,omitempty"`
	LastDetail      string     `json:"last_detail"`
	LastError       string     `json:"last_error"`
	CreatedAt       time.Time  `json:"created_at"`
	UpdatedAt       time.Time  `json:"updated_at"`
}

type AlertRuleInput struct {
	ID              string   `json:"id"`
	Name            string   `json:"name"`
	Description     string   `json:"description"`
	Source          string   `json:"source"`
	ConnectionID    string   `json:"connection_id"`
	Query           string   `json:"query"`
	Operator        string   `json:"operator"`
	Threshold       float64  `json:"threshold"`
	EvalIntervalSec int      `json:"eval_interval_sec"`
	ForDurationSec  int      `json:"for_duration_sec"`
	CooldownSec     int      `json:"cooldown_sec"`
	Severity        string   `json:"severity"`
	ChannelIDs      []string `json:"channel_ids"`
	Enabled         *bool    `json:"enabled,omitempty"`
}

type DeliveryResult struct {
	ChannelID   string `json:"channel_id"`
	ChannelName string `json:"channel_name"`
	Kind        string `json:"kind"`
	OK          bool   `json:"ok"`
	StatusCode  int    `json:"status_code,omitempty"`
	Error       string `json:"error,omitempty"`
}

type AlertEvent struct {
	ID         int64            `json:"id"`
	RuleID     string           `json:"rule_id"`
	RuleName   string           `json:"rule_name"`
	Severity   string           `json:"severity"`
	EventType  string           `json:"event_type"`
	Value      *float64         `json:"value,omitempty"`
	Summary    string           `json:"summary"`
	Deliveries []DeliveryResult `json:"deliveries"`
	CreatedAt  time.Time        `json:"created_at"`
}

type AlertSummary struct {
	TotalRules    int `json:"total_rules"`
	EnabledRules  int `json:"enabled_rules"`
	FiringRules   int `json:"firing_rules"`
	PendingRules  int `json:"pending_rules"`
	SilencedRules int `json:"silenced_rules"`
	ChannelCount  int `json:"channel_count"`
}

func BuiltinAlertRules() []AlertRule {
	return []AlertRule{
		{
			ID:              "builtin-tls-cert-expiring",
			Name:            "TLS Certificate Expiring Soon (< 14 days)",
			Description:     "Inspects enabled TLS profiles in Control Plane and alerts when any certificate expires in fewer than 14 days.",
			Builtin:         true,
			Source:          AlertSourceTLSCert,
			Operator:        "lt",
			Threshold:       14,
			EvalIntervalSec: 300,
			ForDurationSec:  0,
			CooldownSec:     21600,
			Severity:        "warning",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
		{
			ID:              "builtin-tls-cert-critical",
			Name:            "TLS Certificate Critical / Expired (< 3 days)",
			Description:     "Inspects enabled TLS profiles in Control Plane and alerts urgently when any certificate expires in fewer than 3 days.",
			Builtin:         true,
			Source:          AlertSourceTLSCert,
			Operator:        "lt",
			Threshold:       3,
			EvalIntervalSec: 300,
			ForDurationSec:  0,
			CooldownSec:     3600,
			Severity:        "critical",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
		{
			ID:              "builtin-high-5xx-rate",
			Name:            "High Gateway / Upstream 5xx Error Rate (> 5%)",
			Description:     "Fires when upstream or gateway error reasons exceed 5% of total traffic over a 5-minute window.",
			Builtin:         true,
			Source:          AlertSourceMetrics,
			Query:           `100 * (sum(rate(velda_requests_total{reason=~"upstream_.*|internal_error|service_unavailable|bad_gateway|gateway_timeout"}[5m])) or vector(0)) / clamp_min(sum(rate(velda_requests_total[5m])), 1)`,
			Operator:        "gt",
			Threshold:       5,
			EvalIntervalSec: 60,
			ForDurationSec:  120,
			CooldownSec:     300,
			Severity:        "critical",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
		{
			ID:              "builtin-high-p99-latency",
			Name:            "High Request Latency (p99 > 1s)",
			Description:     "Fires when edge request p99 latency exceeds 1.0 second over 5 minutes.",
			Builtin:         true,
			Source:          AlertSourceMetrics,
			Query:           `histogram_quantile(0.99, sum(rate(velda_request_duration_seconds_bucket[5m])) by (le))`,
			Operator:        "gt",
			Threshold:       1,
			EvalIntervalSec: 60,
			ForDurationSec:  120,
			CooldownSec:     300,
			Severity:        "warning",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
		{
			ID:              "builtin-pool-unhealthy",
			Name:            "Upstream Pool Unhealthy / Lease Timeouts",
			Description:     "Fires when upstream connection leases time out or connections are evicted due to unhealthy backends.",
			Builtin:         true,
			Source:          AlertSourceMetrics,
			Query:           `(increase(velda_pool_lease_timeouts_total[5m]) or vector(0)) + (increase(velda_pool_evictions_total{reason="unhealthy"}[5m]) or vector(0))`,
			Operator:        "gt",
			Threshold:       0,
			EvalIntervalSec: 60,
			ForDurationSec:  60,
			CooldownSec:     300,
			Severity:        "critical",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
		{
			ID:              "builtin-config-reload-error",
			Name:            "Config Hot-Reload Failure",
			Description:     "Fires immediately when any velda-edge node records a configuration hot-reload error.",
			Builtin:         true,
			Source:          AlertSourceMetrics,
			Query:           `increase(velda_config_reload_errors_total[5m])`,
			Operator:        "gt",
			Threshold:       0,
			EvalIntervalSec: 60,
			ForDurationSec:  0,
			CooldownSec:     300,
			Severity:        "critical",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
		{
			ID:              "builtin-tls-handshake-errors",
			Name:            "TLS Handshake Error Spike",
			Description:     "Fires when downstream TLS handshake errors exceed 20 in 5 minutes.",
			Builtin:         true,
			Source:          AlertSourceMetrics,
			Query:           `increase(velda_tls_handshake_errors_total[5m])`,
			Operator:        "gt",
			Threshold:       20,
			EvalIntervalSec: 60,
			ForDurationSec:  60,
			CooldownSec:     300,
			Severity:        "warning",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
		{
			ID:              "builtin-container-traps",
			Name:            "Serverless Container Trap / OOMKilled Burst",
			Description:     "Fires when serverless containers trap (OOMKilled, OutOfFuel, or runtime trap) over a 5-minute window.",
			Builtin:         true,
			Source:          AlertSourceMetrics,
			Query:           `sum(increase(velda_container_traps_total[5m]))`,
			Operator:        "gt",
			Threshold:       0,
			EvalIntervalSec: 60,
			ForDurationSec:  0,
			CooldownSec:     300,
			Severity:        "critical",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
		{
			ID:              "builtin-ai-missing-usage",
			Name:            "AI Upstream Missing Token Usage",
			Description:     "Fires when an upstream LLM provider omits the OpenAI usage object on completed responses.",
			Builtin:         true,
			Source:          AlertSourceMetrics,
			Query:           `increase(velda_ai_missing_usage_total[5m])`,
			Operator:        "gt",
			Threshold:       0,
			EvalIntervalSec: 60,
			ForDurationSec:  0,
			CooldownSec:     300,
			Severity:        "warning",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
		{
			ID:              "builtin-ai-model-unavailable",
			Name:            "AI Model Unavailable (503)",
			Description:     "Fires when AI Gateway returns 503 model_unavailable because all LLM endpoints are down or saturated.",
			Builtin:         true,
			Source:          AlertSourceMetrics,
			Query:           `increase(velda_ai_model_unavailable_total[5m])`,
			Operator:        "gt",
			Threshold:       0,
			EvalIntervalSec: 60,
			ForDurationSec:  60,
			CooldownSec:     300,
			Severity:        "critical",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
		{
			ID:              "builtin-ai-quota-fail-closed",
			Name:            "AI Quota ETP Fail-Closed (503)",
			Description:     "Fires immediately when AI Gateway rejects requests fail-closed because quota ETP storage is unreachable.",
			Builtin:         true,
			Source:          AlertSourceMetrics,
			Query:           `increase(velda_ai_quota_store_fail_closed_total[5m])`,
			Operator:        "gt",
			Threshold:       0,
			EvalIntervalSec: 60,
			ForDurationSec:  0,
			CooldownSec:     300,
			Severity:        "critical",
			ChannelIDs:      []string{},
			Enabled:         true,
		},
	}
}

func marshalJSONString(v any) string {
	b, err := json.Marshal(v)
	if err != nil {
		return "{}"
	}
	return string(b)
}
