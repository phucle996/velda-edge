package tls

import "time"

type Profile struct {
	ID          string    `json:"id"`
	SNI         []string  `json:"sni"`
	CertPEM     string    `json:"cert_pem"`
	KeyPEM      string    `json:"key_pem"`
	ClientCAPEM *string   `json:"client_ca_pem,omitempty"`
	Versions    []string  `json:"versions"`
	ALPN        []string  `json:"alpn"`
	Enabled     bool      `json:"enabled"`
	Version     int64     `json:"version"`
	CreatedAt   time.Time `json:"created_at"`
	UpdatedAt   time.Time `json:"updated_at"`
}

type UpsertRequest struct {
	ID          string   `json:"id,omitempty"`
	SNI         []string `json:"sni,omitempty"`
	CertPEM     string   `json:"cert_pem"`
	KeyPEM      string   `json:"key_pem"`
	ClientCAPEM *string  `json:"client_ca_pem,omitempty"`
	Versions    []string `json:"versions,omitempty"`
	ALPN        []string `json:"alpn,omitempty"`
	Enabled     *bool    `json:"enabled,omitempty"`
}
