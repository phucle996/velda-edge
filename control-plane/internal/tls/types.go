package tls

import "time"

type CertInfo struct {
	Subject       string    `json:"subject"`
	Issuer        string    `json:"issuer"`
	NotBefore     time.Time `json:"not_before"`
	NotAfter      time.Time `json:"not_after"`
	DaysRemaining int       `json:"days_remaining"`
	Status        string    `json:"status"`
}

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
	CertInfo    *CertInfo `json:"cert_info,omitempty"`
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
