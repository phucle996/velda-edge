package etp

import (
	"encoding/json"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func Redact(item ETP) ETP {
	if len(item.TLS) > 0 {
		item.TLS = secretbox.RedactJSON(item.TLS, secretbox.TLSSecretKeys)
	}
	if len(item.Settings) > 0 {
		item.Settings = secretbox.RedactJSON(item.Settings, secretbox.ETPSecretKeys)
	}
	item.ConnectionSecret = ""
	item.EdgeWrappedSecret = ""
	item.SealedPayload = ""
	return item
}

type ETP struct {
	ID                string          `json:"id"`
	Kind              string          `json:"kind"`
	Security          string          `json:"security"`
	Pool              json.RawMessage `json:"pool"`
	TLS               json.RawMessage `json:"tls,omitempty"`
	Settings          json.RawMessage `json:"settings"`
	ConnectionKey     string          `json:"connection_key,omitempty"`
	ConnectionSecret  string          `json:"connection_secret,omitempty"`
	EdgeWrappedSecret string          `json:"-"`
	SealedPayload     string          `json:"-"`
	Enabled           bool            `json:"enabled"`
	Version           int64           `json:"version"`
	CreatedAt         time.Time       `json:"created_at"`
	UpdatedAt         time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID               string          `json:"id,omitempty"`
	Kind             string          `json:"kind"`
	Security         string          `json:"security"`
	Pool             json.RawMessage `json:"pool,omitempty"`
	TLS              json.RawMessage `json:"tls,omitempty"`
	Settings         json.RawMessage `json:"settings"`
	ConnectionKey    string          `json:"connection_key,omitempty"`
	ConnectionSecret string          `json:"connection_secret,omitempty"`
	Enabled          *bool           `json:"enabled,omitempty"`
}
