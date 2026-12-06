package obs

import (
	"encoding/json"
	"time"
)

type Connection struct {
	ID        string          `json:"id"`
	Name      string          `json:"name"`
	Signal    string          `json:"signal"`
	Provider  string          `json:"provider"`
	Endpoint  string          `json:"endpoint"`
	Auth      json.RawMessage `json:"auth"`
	TLS       json.RawMessage `json:"tls"`
	Settings  json.RawMessage `json:"settings"`
	IsDefault bool            `json:"is_default"`
	Enabled   bool            `json:"enabled"`
	CreatedAt time.Time       `json:"created_at"`
	UpdatedAt time.Time       `json:"updated_at"`
}

type UpsertConnectionRequest struct {
	ID        string          `json:"id,omitempty"`
	Name      string          `json:"name"`
	Signal    string          `json:"signal"`
	Provider  string          `json:"provider"`
	Endpoint  string          `json:"endpoint"`
	Auth      json.RawMessage `json:"auth,omitempty"`
	TLS       json.RawMessage `json:"tls,omitempty"`
	Settings  json.RawMessage `json:"settings,omitempty"`
	IsDefault bool            `json:"is_default"`
	Enabled   *bool           `json:"enabled,omitempty"`
}
