package etp

import (
	"encoding/json"
	"time"
)

type ETP struct {
	ID        string          `json:"id"`
	Kind      string          `json:"kind"`
	Security  string          `json:"security"`
	Pool      json.RawMessage `json:"pool"`
	TLS       json.RawMessage `json:"tls,omitempty"`
	Settings  json.RawMessage `json:"settings"`
	Enabled   bool            `json:"enabled"`
	Version   int64           `json:"version"`
	CreatedAt time.Time       `json:"created_at"`
	UpdatedAt time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID       string          `json:"id,omitempty"`
	Kind     string          `json:"kind"`
	Security string          `json:"security"`
	Pool     json.RawMessage `json:"pool,omitempty"`
	TLS      json.RawMessage `json:"tls,omitempty"`
	Settings json.RawMessage `json:"settings"`
	Enabled  *bool           `json:"enabled,omitempty"`
}
