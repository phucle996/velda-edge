package plugin

import (
	"encoding/json"
	"time"
)

type Plugin struct {
	ID        string          `json:"id"`
	Kind      string          `json:"kind"`
	Phase     string          `json:"phase"`
	Config    json.RawMessage `json:"config"`
	Enabled   bool            `json:"enabled"`
	Version   int64           `json:"version"`
	CreatedAt time.Time       `json:"created_at"`
	UpdatedAt time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID      string          `json:"id,omitempty"`
	Kind    string          `json:"kind"`
	Config  json.RawMessage `json:"config"`
	Enabled *bool           `json:"enabled,omitempty"`
}
