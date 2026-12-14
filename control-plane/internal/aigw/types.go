package aigw

import "time"

type LlmEndpoint struct {
	Address string `json:"address"`
	Weight  uint32 `json:"weight"`
}

type LlmUpstream struct {
	ID                     string        `json:"id"`
	Transport              string        `json:"transport"`
	TLSEnabled             bool          `json:"tls_enabled"`
	TLSSNI                 string        `json:"tls_sni,omitempty"`
	TLSInsecureSkipVerify  bool          `json:"tls_insecure_skip_verify,omitempty"`
	BasePath               string        `json:"base_path,omitempty"`
	Endpoints              []LlmEndpoint `json:"endpoints"`
	Models                 []string      `json:"models"`
	KVCacheAffinity        bool          `json:"kv_cache_affinity"`
	MaxInflightPerEndpoint uint32        `json:"max_inflight_per_endpoint"`
	TTFTTimeoutMs          uint64        `json:"ttft_timeout_ms"`
	ProviderAPIKeyEnc      string        `json:"-"`
	HasProviderAPIKey      bool          `json:"has_provider_api_key"`
	OwnerID                string        `json:"owner_id"`
	OwnerLevel             int           `json:"owner_level"`
	Enabled                bool          `json:"enabled"`
	Version                int64         `json:"version"`
	CreatedAt              time.Time     `json:"created_at"`
	UpdatedAt              time.Time     `json:"updated_at"`
}

type LlmUpstreamUpsert struct {
	ID                     string        `json:"id,omitempty"`
	Transport              string        `json:"transport"`
	TLSEnabled             bool          `json:"tls_enabled"`
	TLSSNI                 string        `json:"tls_sni,omitempty"`
	TLSInsecureSkipVerify  bool          `json:"tls_insecure_skip_verify,omitempty"`
	BasePath               string        `json:"base_path,omitempty"`
	Endpoints              []LlmEndpoint `json:"endpoints"`
	Models                 []string      `json:"models"`
	KVCacheAffinity        *bool         `json:"kv_cache_affinity,omitempty"`
	MaxInflightPerEndpoint uint32        `json:"max_inflight_per_endpoint"`
	TTFTTimeoutMs          uint64        `json:"ttft_timeout_ms"`
	ProviderAPIKey         *string       `json:"provider_api_key,omitempty"`
	ClearProviderAPIKey    bool          `json:"clear_provider_api_key,omitempty"`
	Enabled                *bool         `json:"enabled,omitempty"`
}

type AiKey struct {
	ID             string     `json:"id"`
	Name           string     `json:"name"`
	KeyPrefix      string     `json:"key_prefix"`
	KeyHash        string     `json:"-"`
	AllowAllModels bool       `json:"allow_all_models"`
	AllowedModels  []string   `json:"allowed_models"`
	Tokens5hLimit  uint64     `json:"tokens_5h_limit"`
	Tokens7dLimit  uint64     `json:"tokens_7d_limit"`
	MaxInflight    uint32     `json:"max_inflight"`
	ExpiresAt      *time.Time `json:"expires_at,omitempty"`
	OwnerID        string     `json:"owner_id"`
	OwnerLevel     int        `json:"owner_level"`
	Enabled        bool       `json:"enabled"`
	Version        int64      `json:"version"`
	CreatedAt      time.Time  `json:"created_at"`
	UpdatedAt      time.Time  `json:"updated_at"`
}

type AiKeyUpsert struct {
	ID             string     `json:"id,omitempty"`
	Name           string     `json:"name"`
	AllowAllModels bool       `json:"allow_all_models"`
	AllowedModels  []string   `json:"allowed_models"`
	Tokens5hLimit  uint64     `json:"tokens_5h_limit"`
	Tokens7dLimit  uint64     `json:"tokens_7d_limit"`
	MaxInflight    uint32     `json:"max_inflight"`
	ExpiresAt      *time.Time `json:"expires_at,omitempty"`
	Enabled        *bool      `json:"enabled,omitempty"`
}

type AiKeySecretResponse struct {
	Key          AiKey  `json:"key"`
	PlaintextKey string `json:"plaintext_key"`
}
