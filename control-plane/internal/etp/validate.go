package etp

import (
	"bytes"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

var forbiddenURLSettingKeys = []string{
	"endpoint",
	"url",
	"addr",
	"address",
	"endpoints",
	"directory_url",
	"jwks_uri",
	"introspection_url",
}

func nonEmptyStr(v any) bool {
	s, ok := v.(string)
	return ok && strings.TrimSpace(s) != ""
}

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := errx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Kind = strings.ToLower(strings.TrimSpace(req.Kind))
	if !validKinds[req.Kind] {
		return errx.Validation("unknown_etp_kind", fmt.Sprintf("unknown ETP kind %q", req.Kind))
	}
	req.Security = strings.ToLower(strings.TrimSpace(req.Security))
	if req.Security == "" {
		req.Security = "plain"
	}
	switch req.Kind {
	case "statsd":
		if req.Security != "plain" {
			return errx.Validation("invalid_security", "statsd ETP only supports 'plain' security (UDP)")
		}
	case "postgres", "mysql", "nats":
		if req.Security != "plain" && req.Security != "start_tls" {
			return errx.Validation("invalid_security", fmt.Sprintf("%s ETP only supports 'plain' or 'start_tls' security", req.Kind))
		}
	default:
		if req.Security != "plain" && req.Security != "tls" && req.Security != "mtls" {
			return errx.Validation("invalid_security", fmt.Sprintf("%s ETP only supports 'plain', 'tls', or 'mtls' security", req.Kind))
		}
	}

	if len(bytes.TrimSpace(req.Pool)) == 0 || string(bytes.TrimSpace(req.Pool)) == "null" {
		req.Pool = json.RawMessage(`{"prewarm":0,"connect_timeout_ms":2000,"idle_timeout_ms":60000}`)
	} else {
		var rawPool map[string]any
		if err := json.Unmarshal(req.Pool, &rawPool); err != nil || rawPool == nil {
			return errx.Validation("invalid_pool", "pool must be a valid JSON object")
		}
		for k := range rawPool {
			switch k {
			case "prewarm", "connect_timeout_ms", "idle_timeout_ms":
			default:
				return errx.Validation("invalid_pool", fmt.Sprintf("unsupported pool field %q (allowed: prewarm, connect_timeout_ms, idle_timeout_ms)", k))
			}
		}
		var pool struct {
			Prewarm          *int `json:"prewarm"`
			ConnectTimeoutMs *int `json:"connect_timeout_ms"`
			IdleTimeoutMs    *int `json:"idle_timeout_ms"`
		}
		if err := json.Unmarshal(req.Pool, &pool); err != nil {
			return errx.Validation("invalid_pool", "pool must be a valid JSON object with integer fields")
		}
		if pool.Prewarm != nil && (*pool.Prewarm < 0 || *pool.Prewarm > 64) {
			return errx.Validation("invalid_pool", "pool.prewarm must be between 0 and 64 (per L3 lane 64-slot u64 arena)")
		}
		if pool.ConnectTimeoutMs != nil && *pool.ConnectTimeoutMs <= 0 {
			return errx.Validation("invalid_pool", "pool.connect_timeout_ms must be greater than 0")
		}
		if pool.IdleTimeoutMs != nil && *pool.IdleTimeoutMs < 0 {
			return errx.Validation("invalid_pool", "pool.idle_timeout_ms must be >= 0")
		}
	}

	trimmedTLS := bytes.TrimSpace(req.TLS)
	hasTLS := len(trimmedTLS) > 0 && string(trimmedTLS) != "null"
	if req.Security == "plain" && hasTLS {
		return errx.Validation("invalid_tls", "tls config must be null when security is 'plain'")
	}
	if req.Security == "mtls" && !hasTLS {
		return errx.Validation("invalid_tls", "security 'mtls' requires tls config with client_cert_pem and client_key_pem")
	}
	if hasTLS {
		var tlsObj map[string]any
		if err := json.Unmarshal(trimmedTLS, &tlsObj); err != nil || tlsObj == nil {
			return errx.Validation("invalid_tls", "tls must be a JSON object")
		}
		if ver, ok := tlsObj["tls_version"].(string); ok && strings.TrimSpace(ver) != "" {
			switch strings.ToLower(strings.TrimSpace(ver)) {
			case "auto", "1.2", "1.3":
			default:
				return errx.Validation("invalid_tls", fmt.Sprintf("invalid tls_version %q (expected 'auto', '1.2', or '1.3')", ver))
			}
		}
		hasCert := nonEmptyStr(tlsObj["client_cert_pem"])
		hasKey := nonEmptyStr(tlsObj["client_key_pem"])
		if req.Security == "tls" || req.Security == "start_tls" {
			if hasCert || hasKey {
				return errx.Validation("invalid_tls", fmt.Sprintf("security %q forbids client_cert_pem/client_key_pem; use 'mtls'", req.Security))
			}
		} else if req.Security == "mtls" && (!hasCert || !hasKey) {
			return errx.Validation("invalid_tls", "security 'mtls' requires both client_cert_pem and client_key_pem")
		}
	}

	trimmedSettings := bytes.TrimSpace(req.Settings)
	if len(trimmedSettings) == 0 || string(trimmedSettings) == "null" {
		req.Settings = json.RawMessage(`{}`)
		trimmedSettings = req.Settings
	} else if !json.Valid(trimmedSettings) {
		return errx.Validation("invalid_settings", "settings must be valid JSON")
	}
	var settingsObj map[string]any
	if err := json.Unmarshal(trimmedSettings, &settingsObj); err != nil || settingsObj == nil {
		return errx.Validation("invalid_settings", "settings must be a JSON object")
	}
	for _, forbidden := range forbiddenURLSettingKeys {
		if v, exists := settingsObj[forbidden]; exists && v != nil {
			return errx.Validation("invalid_settings", fmt.Sprintf("settings.%s is forbidden; configure structured host, port, and security fields instead", forbidden))
		}
	}
	if rawPort, exists := settingsObj["port"]; exists && rawPort != nil {
		f, ok := rawPort.(float64)
		p := int64(f)
		if !ok || float64(p) != f || p < 1 || p > 65535 {
			return errx.Validation("invalid_settings", "settings.port must be an integer between 1 and 65535")
		}
	}

	switch req.Kind {
	case "s3":
		if style, ok := settingsObj["addressing_style"].(string); ok && strings.TrimSpace(style) != "" {
			s := strings.ToLower(strings.TrimSpace(style))
			if s != "path" && s != "virtual_hosted" {
				return errx.Validation("invalid_settings", fmt.Sprintf("s3 addressing_style must be 'path' or 'virtual_hosted', got %q", style))
			}
		}
	case "statsd":
		if f, ok := settingsObj["flavor"].(string); ok && strings.TrimSpace(f) != "" {
			switch strings.ToLower(strings.TrimSpace(f)) {
			case "standard", "dogstatsd":
			default:
				return errx.Validation("invalid_settings", fmt.Sprintf("statsd flavor must be 'standard' or 'dogstatsd', got %q", f))
			}
		}
	case "aws_elasticache":
		if v, exists := settingsObj["password"]; exists && v != nil {
			if s, ok := v.(string); !ok || strings.TrimSpace(s) != "" {
				return errx.Validation("invalid_settings", "aws_elasticache uses IAM auth and rejects static 'password'")
			}
		}
		if mode, ok := settingsObj["mode"].(string); ok && strings.EqualFold(strings.TrimSpace(mode), "serverless") {
			return errx.Validation("invalid_settings", "aws_elasticache mode must be 'standalone' or 'cluster' (use serverless_cache_name for Serverless)")
		}
	case "gcp_memorystore":
		if v, exists := settingsObj["password"]; exists && v != nil {
			if s, ok := v.(string); !ok || strings.TrimSpace(s) != "" {
				return errx.Validation("invalid_settings", "gcp_memorystore uses GCP IAM auth and rejects static 'password'")
			}
		}
	case "vault":
		if v, exists := settingsObj["auth"]; exists && v != nil {
			if _, isObj := v.(map[string]any); !isObj {
				return errx.Validation("invalid_settings", "vault 'auth' must be a structured object or omitted in favor of flat 'token' / 'role_id'+'secret_id'")
			}
		}
	case "knative":
		if sh, _ := settingsObj["service_host"].(string); strings.TrimSpace(sh) == "" {
			return errx.Validation("invalid_settings", "knative requires non-empty 'service_host' (e.g. my-fn.default.example.com)")
		}
	}

	return nil
}
