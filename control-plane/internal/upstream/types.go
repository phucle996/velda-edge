package upstream

import (
	"encoding/json"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func Redact(item Upstream) Upstream {
	if len(item.TLS) > 0 {
		item.TLS = secretbox.RedactJSON(item.TLS, secretbox.TLSSecretKeys)
	}
	return item
}

var ValidAlgorithms = map[string]bool{
	"round_robin":          true,
	"weighted_round_robin": true,
	"wrr":                  true,
	"least_conn":           true,
	"least_connections":    true,
	"p2c":                  true,
	"power_of_two_choices": true,
	"random":               true,
	"ip_hash":              true,
	"hash":                 true,
}

type Endpoint struct {
	Address string `json:"address"`
	Weight  uint32 `json:"weight"`
}

type DnsTarget struct {
	Host string `json:"host"`
	Port uint16 `json:"port"`
}

type ResolverConfig struct {
	Mode              string   `json:"mode"`
	Nameservers       []string `json:"nameservers"`
	RefreshIntervalMs uint64   `json:"refresh_interval_ms"`
}

type LoadBalancerConfig struct {
	Algorithm string `json:"algorithm"`
}

type TimeoutsConfig struct {
	ConnectMs uint64 `json:"connect_ms"`
	IdleMs    uint64 `json:"idle_ms"`
	RequestMs uint64 `json:"request_ms"`
}

type PoolConfig struct {
	ConcurrencyShards    uint64 `json:"concurrency_shards"`
	MaxIdlePerKey        uint64 `json:"max_idle_per_key"`
	MaxConcurrentStreams uint32 `json:"max_concurrent_streams"`
	IdleTimeoutMs        uint64 `json:"idle_timeout_ms"`
	MaxLifetimeMs        uint64 `json:"max_lifetime_ms"`
}

type BufferConfig struct {
	ProxyBuffering       bool   `json:"proxy_buffering"`
	ProxyBufferSize      uint64 `json:"proxy_buffer_size"`
	ClientBodyBufferSize uint64 `json:"client_body_buffer_size"`
	MaxBodySize          uint64 `json:"max_body_size"`
	ProxyBuffersCount    uint64 `json:"proxy_buffers_count"`
	ProxyBuffersSize     uint64 `json:"proxy_buffers_size"`
}

type PassiveHealthConfig struct {
	Enabled                bool   `json:"enabled"`
	MaxConsecutiveFailures uint32 `json:"max_consecutive_failures"`
	CooldownMs             uint64 `json:"cooldown_ms"`
}

type ActiveHealthConfig struct {
	Enabled            bool     `json:"enabled"`
	IntervalMs         uint64   `json:"interval_ms"`
	TimeoutMs          uint64   `json:"timeout_ms"`
	UnhealthyThreshold uint32   `json:"unhealthy_threshold"`
	HealthyThreshold   uint32   `json:"healthy_threshold"`
	CheckType          string   `json:"check_type"`
	Path               string   `json:"path,omitempty"`
	ExpectedStatuses   []uint16 `json:"expected_statuses,omitempty"`
}

type HealthCheckConfig struct {
	Passive *PassiveHealthConfig `json:"passive"`
	Active  *ActiveHealthConfig  `json:"active"`
}

type UpstreamTLSConfig struct {
	CAPEM              string   `json:"ca_pem,omitempty"`
	ClientCertPEM      string   `json:"client_cert_pem,omitempty"`
	ClientKeyPEM       string   `json:"client_key_pem,omitempty"`
	Versions           []string `json:"versions"`
	ALPN               []string `json:"alpn"`
	SNI                []string `json:"sni"`
	InsecureSkipVerify bool     `json:"insecure_skip_verify"`
}

type Upstream struct {
	ID                  string          `json:"id"`
	Mode                string          `json:"mode"`
	TransportProtocol   string          `json:"transport_protocol"`
	ApplicationProtocol string          `json:"application_protocol"`
	Streaming           []string        `json:"streaming"`
	Target              json.RawMessage `json:"target,omitempty"`
	Resolver            json.RawMessage `json:"resolver,omitempty"`
	Endpoints           []Endpoint      `json:"endpoints"`
	LoadBalancer        json.RawMessage `json:"load_balancer"`
	Timeouts            json.RawMessage `json:"timeouts"`
	HealthCheck         json.RawMessage `json:"health_check"`
	TLS                 json.RawMessage `json:"tls,omitempty"`
	Pool                json.RawMessage `json:"pool"`
	Buffer              json.RawMessage `json:"buffer,omitempty"`
	Enabled             bool            `json:"enabled"`
	Version             int64           `json:"version"`
	CreatedAt           time.Time       `json:"created_at"`
	UpdatedAt           time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID                  string          `json:"id,omitempty"`
	Mode                string          `json:"mode"`
	TransportProtocol   string          `json:"transport_protocol"`
	ApplicationProtocol string          `json:"application_protocol"`
	Streaming           []string        `json:"streaming"`
	Target              json.RawMessage `json:"target,omitempty"`
	Resolver            json.RawMessage `json:"resolver,omitempty"`
	Endpoints           []Endpoint      `json:"endpoints"`
	LoadBalancer        json.RawMessage `json:"load_balancer"`
	Timeouts            json.RawMessage `json:"timeouts"`
	HealthCheck         json.RawMessage `json:"health_check"`
	TLS                 json.RawMessage `json:"tls,omitempty"`
	Pool                json.RawMessage `json:"pool"`
	Buffer              json.RawMessage `json:"buffer,omitempty"`
	Enabled             *bool           `json:"enabled,omitempty"`
}
