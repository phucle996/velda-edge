package copilot

import (
	"encoding/json"
	"time"
)

const defaultSettingsID = "default"

type EnvDefaults struct {
	Provider string
	Endpoint string
	Model    string
	APIKey   string
}

type Settings struct {
	Provider    string    `json:"provider"`
	Endpoint    string    `json:"endpoint"`
	Model       string    `json:"model"`
	APIKey      string    `json:"api_key"`
	HasAPIKey   bool      `json:"has_api_key"`
	Temperature float64   `json:"temperature"`
	MaxTokens   int       `json:"max_tokens"`
	Enabled     bool      `json:"enabled"`
	Source      string    `json:"source"`
	UpdatedAt   time.Time `json:"updated_at,omitempty"`
}

type UpdateSettingsRequest struct {
	Provider    string   `json:"provider"`
	Endpoint    string   `json:"endpoint"`
	Model       string   `json:"model"`
	APIKey      string   `json:"api_key"`
	Temperature *float64 `json:"temperature,omitempty"`
	MaxTokens   *int     `json:"max_tokens,omitempty"`
	Enabled     *bool    `json:"enabled,omitempty"`
}

type ChatMessage struct {
	Role    string `json:"role"`
	Content string `json:"content"`
}

type ChatRequest struct {
	Messages            []ChatMessage `json:"messages"`
	IncludeDraftContext *bool         `json:"include_draft_context,omitempty"`
	AutoFix             *bool         `json:"auto_fix,omitempty"`
	CurrentPath         string        `json:"current_path,omitempty"`
}

type ValidationReport struct {
	Valid     bool   `json:"valid"`
	Mode      string `json:"mode,omitempty"`
	Listeners int    `json:"listeners,omitempty"`
	Upstreams int    `json:"upstreams,omitempty"`
	TLS       int    `json:"tls,omitempty"`
	ETPs      int    `json:"etp,omitempty"`
	Plugins   int    `json:"plugins,omitempty"`
	Routes    int    `json:"routes,omitempty"`
	Summary   string `json:"summary,omitempty"`
	Error     string `json:"error,omitempty"`
}

type ChatResponse struct {
	MessageID    int64             `json:"message_id,omitempty"`
	Reply        string            `json:"reply"`
	Bundle       json.RawMessage   `json:"bundle,omitempty"`
	Validation   *ValidationReport `json:"validation,omitempty"`
	Repaired     bool              `json:"repaired,omitempty"`
	LoadedDocs   []string          `json:"loaded_docs,omitempty"`
	LookupRounds int               `json:"lookup_rounds,omitempty"`
	Provider     string            `json:"provider"`
	Model        string            `json:"model"`
}

type StoredMessage struct {
	ID           int64             `json:"id"`
	Role         string            `json:"role"`
	Content      string            `json:"content"`
	Bundle       json.RawMessage   `json:"bundle,omitempty"`
	Validation   *ValidationReport `json:"validation,omitempty"`
	Repaired     bool              `json:"repaired,omitempty"`
	LoadedDocs   []string          `json:"loaded_docs,omitempty"`
	LookupRounds int               `json:"lookup_rounds,omitempty"`
	Applied      bool              `json:"applied,omitempty"`
	Provider     string            `json:"provider,omitempty"`
	Model        string            `json:"model,omitempty"`
	CreatedAt    time.Time         `json:"created_at"`
}

type TestResult struct {
	OK        bool   `json:"ok"`
	Provider  string `json:"provider"`
	Model     string `json:"model"`
	LatencyMs int64  `json:"latency_ms"`
	Reply     string `json:"reply,omitempty"`
	Error     string `json:"error,omitempty"`
}
