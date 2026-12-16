package aigw

import "time"

type LlmEndpoint struct {
	Address string `json:"address"`
	Weight  uint32 `json:"weight"`
}

type LlmHeader struct {
	Name string `json:"name"`
}

type LlmHeaderInput struct {
	Name  string `json:"name"`
	Value string `json:"value"`
}

type LlmSealedHeader struct {
	Name     string `json:"name"`
	ValueEnc string `json:"value_enc"`
}

type LlmUpstream struct {
	ID                     string            `json:"id"`
	Transport              string            `json:"transport"`
	BasePath               string            `json:"base_path,omitempty"`
	Endpoints              []LlmEndpoint     `json:"endpoints"`
	Headers                []LlmHeader       `json:"headers"`
	SealedHeaders          []LlmSealedHeader `json:"-"`
	KVCacheAffinity        bool              `json:"kv_cache_affinity"`
	MaxInflightPerEndpoint uint32            `json:"max_inflight_per_endpoint"`
	TTFTTimeoutMs          uint64            `json:"ttft_timeout_ms"`
	OwnerID                string            `json:"owner_id"`
	OwnerLevel             int               `json:"owner_level"`
	Enabled                bool              `json:"enabled"`
	Version                int64             `json:"version"`
	CreatedAt              time.Time         `json:"created_at"`
	UpdatedAt              time.Time         `json:"updated_at"`
}

type LlmUpstreamUpsert struct {
	ID                     string           `json:"id,omitempty"`
	Transport              string           `json:"transport"`
	BasePath               string           `json:"base_path,omitempty"`
	Endpoints              []LlmEndpoint    `json:"endpoints"`
	Headers                []LlmHeaderInput `json:"headers,omitempty"`
	KVCacheAffinity        *bool            `json:"kv_cache_affinity,omitempty"`
	MaxInflightPerEndpoint uint32           `json:"max_inflight_per_endpoint"`
	TTFTTimeoutMs          uint64           `json:"ttft_timeout_ms"`
	Enabled                *bool            `json:"enabled,omitempty"`
}

type AiGuardrailConfig struct {
	Enabled               bool     `json:"enabled"`
	Action                string   `json:"action,omitempty"`
	ScanOutput            bool     `json:"scan_output"`
	DetectSecrets         bool     `json:"detect_secrets"`
	DetectPII             bool     `json:"detect_pii"`
	DetectPromptInjection bool     `json:"detect_prompt_injection"`
	BlockedTerms          []string `json:"blocked_terms,omitempty"`
}

type AiCacheConfig struct {
	Enabled               bool    `json:"enabled"`
	ExactMaxBytes         uint64  `json:"exact_max_bytes,omitempty"`
	TTLSecs               uint64  `json:"ttl_secs,omitempty"`
	SemanticEnabled       bool    `json:"semantic_enabled"`
	EmbeddingUpstreamID   string  `json:"embedding_upstream_id,omitempty"`
	EmbeddingModel        string  `json:"embedding_model,omitempty"`
	VectorETPID           string  `json:"vector_etp_id,omitempty"`
	SimilarityThreshold   float64 `json:"similarity_threshold,omitempty"`
	MaxSemanticCandidates uint32  `json:"max_semantic_candidates,omitempty"`
	ChargeQuotaOnHit      bool    `json:"charge_quota_on_hit"`
}

type AiModel struct {
	ID            string             `json:"id"`
	ModelName     string             `json:"model_name"`
	LlmUpstreamID string             `json:"llm_upstream_id"`
	Guardrail     *AiGuardrailConfig `json:"guardrail,omitempty"`
	Cache         *AiCacheConfig     `json:"cache,omitempty"`
	Tokens5hLimit uint64             `json:"tokens_5h_limit"`
	Tokens7dLimit uint64             `json:"tokens_7d_limit"`
	MaxInflight   uint32             `json:"max_inflight"`
	OwnerID       string             `json:"owner_id"`
	OwnerLevel    int                `json:"owner_level"`
	Enabled       bool               `json:"enabled"`
	Version       int64              `json:"version"`
	CreatedAt     time.Time          `json:"created_at"`
	UpdatedAt     time.Time          `json:"updated_at"`
}

type AiModelUpsert struct {
	ID            string             `json:"id,omitempty"`
	ModelName     string             `json:"model_name"`
	LlmUpstreamID string             `json:"llm_upstream_id"`
	Guardrail     *AiGuardrailConfig `json:"guardrail,omitempty"`
	Cache         *AiCacheConfig     `json:"cache,omitempty"`
	Tokens5hLimit uint64             `json:"tokens_5h_limit"`
	Tokens7dLimit uint64             `json:"tokens_7d_limit"`
	MaxInflight   uint32             `json:"max_inflight"`
	Enabled       *bool              `json:"enabled,omitempty"`
}

type AiKey struct {
	KeyHash       string     `json:"key_hash"`
	Name          string     `json:"name"`
	KeyPrefix     string     `json:"key_prefix"`
	AllowedModels []string   `json:"allowed_models"`
	Tokens5hLimit uint64     `json:"tokens_5h_limit"`
	Tokens7dLimit uint64     `json:"tokens_7d_limit"`
	MaxInflight   uint32     `json:"max_inflight"`
	ExpiresAt     *time.Time `json:"expires_at,omitempty"`
	OwnerID       string     `json:"owner_id"`
	OwnerLevel    int        `json:"owner_level"`
	CreatedAt     time.Time  `json:"created_at"`
}

type AiKeyCreate struct {
	Name          string     `json:"name"`
	AllowedModels []string   `json:"allowed_models"`
	Tokens5hLimit uint64     `json:"tokens_5h_limit"`
	Tokens7dLimit uint64     `json:"tokens_7d_limit"`
	MaxInflight   uint32     `json:"max_inflight"`
	ExpiresAt     *time.Time `json:"expires_at,omitempty"`
}

type AiKeySecretResponse struct {
	Key          AiKey  `json:"key"`
	PlaintextKey string `json:"plaintext_key"`
}
