package route

import (
	"encoding/json"
	"time"
)

type MatchRule struct {
	Host       *string `json:"host,omitempty"`
	Path       *string `json:"path,omitempty"`
	PathPrefix *string `json:"path_prefix,omitempty"`
	Protocol   *string `json:"protocol,omitempty"`
}

type TimeoutsConfig struct {
	DownstreamIdleMs uint64 `json:"downstream_idle_ms"`
}

type SessionAffinityConfig struct {
	Type   string `json:"type"`
	Offset uint16 `json:"offset"`
	Len    uint8  `json:"len"`
}

type PhasedPlugins struct {
	PreRoute     []string `json:"pre_route,omitempty"`
	PreUpstream  []string `json:"pre_upstream,omitempty"`
	PostResponse []string `json:"post_response,omitempty"`
}

type Route struct {
	ID              string          `json:"id"`
	Kind            string          `json:"kind"`
	ListenerID      string          `json:"listener_id"`
	UpstreamID      string          `json:"upstream_id,omitempty"`
	ContainerID     string          `json:"container_id,omitempty"`
	ETPID           string          `json:"etp_id,omitempty"`
	Match           MatchRule       `json:"match"`
	Timeouts        json.RawMessage `json:"timeouts"`
	SessionAffinity json.RawMessage `json:"session_affinity,omitempty"`
	Plugins         PhasedPlugins   `json:"plugins"`
	Enabled         bool            `json:"enabled"`
	Version         int64           `json:"version"`
	CreatedAt       time.Time       `json:"created_at"`
	UpdatedAt       time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID              string          `json:"id,omitempty"`
	Kind            string          `json:"kind"`
	ListenerID      string          `json:"listener_id"`
	UpstreamID      string          `json:"upstream_id,omitempty"`
	ContainerID     string          `json:"container_id,omitempty"`
	ETPID           string          `json:"etp_id,omitempty"`
	Match           MatchRule       `json:"match"`
	Timeouts        json.RawMessage `json:"timeouts"`
	SessionAffinity json.RawMessage `json:"session_affinity,omitempty"`
	Plugins         PhasedPlugins   `json:"plugins"`
	Enabled         *bool           `json:"enabled,omitempty"`
}
