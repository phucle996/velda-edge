package plugin

import (
	"encoding/json"
	"fmt"
	"net"
	"strconv"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

func ValidateAndNormalize(id string, req *UpsertRequest) (string, error) {
	if err := errx.ValidateSlugID(id); err != nil {
		return "", err
	}
	req.Kind = strings.ToLower(strings.TrimSpace(req.Kind))
	phase, ok := kindToPhase[req.Kind]
	if !ok {
		return "", errx.Validation("unknown_plugin_kind", fmt.Sprintf("unknown Velda plugin kind %q", req.Kind))
	}
	if len(req.Config) == 0 || string(req.Config) == "null" {
		req.Config = json.RawMessage(`{}`)
	} else if !json.Valid(req.Config) {
		return "", errx.Validation("invalid_config", "plugin config must be valid JSON")
	}
	var cfg map[string]any
	if err := json.Unmarshal(req.Config, &cfg); err != nil || cfg == nil {
		return "", errx.Validation("invalid_config", "plugin config must be a JSON object")
	}
	if err := validatePluginConfig(req.Kind, cfg); err != nil {
		return "", err
	}
	return phase, nil
}

func isValidSocketAddr(raw string) bool {
	host, portStr, err := net.SplitHostPort(strings.TrimSpace(raw))
	if err != nil || net.ParseIP(host) == nil {
		return false
	}
	port, err := strconv.Atoi(portStr)
	return err == nil && port >= 1 && port <= 65535
}

func hasNonNullField(m map[string]any, key string) bool {
	v, ok := m[key]
	return ok && v != nil
}

func nonEmptyString(m map[string]any, key string) bool {
	s, ok := m[key].(string)
	return ok && strings.TrimSpace(s) != ""
}

func validatePluginConfig(kind string, cfg map[string]any) error {
	switch kind {
	case "health_probe":
		if listen, ok := cfg["listen"].(string); ok {
			if !isValidSocketAddr(listen) {
				return errx.Validation("invalid_config", fmt.Sprintf("health_probe listen %q must be a valid IP:PORT SocketAddr", listen))
			}
		}
		liveness, hasLive := cfg["liveness_path"].(string)
		readiness, hasReady := cfg["readiness_path"].(string)
		if hasLive && (!strings.HasPrefix(strings.TrimSpace(liveness), "/") || strings.ContainsAny(strings.TrimSpace(liveness), " \t\r\n")) {
			return errx.Validation("invalid_config", fmt.Sprintf("health_probe liveness_path %q must start with '/' and contain no whitespace", liveness))
		}
		if hasReady && (!strings.HasPrefix(strings.TrimSpace(readiness), "/") || strings.ContainsAny(strings.TrimSpace(readiness), " \t\r\n")) {
			return errx.Validation("invalid_config", fmt.Sprintf("health_probe readiness_path %q must start with '/' and contain no whitespace", readiness))
		}
		if hasLive && hasReady && strings.TrimSpace(liveness) == strings.TrimSpace(readiness) {
			return errx.Validation("invalid_config", "health_probe liveness_path and readiness_path must be distinct")
		}
		ci, hasCI := cfg["check_interval_ms"].(float64)
		to, hasTO := cfg["timeout_ms"].(float64)
		if hasCI && (ci < 100 || ci > 60000) {
			return errx.Validation("invalid_config", "health_probe check_interval_ms must be between 100 and 60000")
		}
		if hasTO && (to < 100 || to > 30000) {
			return errx.Validation("invalid_config", "health_probe timeout_ms must be between 100 and 30000")
		}
		if hasCI && hasTO && to > ci {
			return errx.Validation("invalid_config", "health_probe timeout_ms cannot exceed check_interval_ms")
		}
	case "log_exporter":
		targets, ok := cfg["targets"].([]any)
		if !ok || len(targets) == 0 {
			return errx.Validation("invalid_config", "log_exporter requires a non-empty 'targets' array")
		}
		for i, raw := range targets {
			t, ok := raw.(map[string]any)
			if !ok {
				return errx.Validation("invalid_config", fmt.Sprintf("log_exporter targets[%d] must be an object", i))
			}
			mode, _ := t["mode"].(string)
			switch mode {
			case "local":
				if hasNonNullField(t, "etp_id") {
					return errx.Validation("invalid_config", fmt.Sprintf("log_exporter targets[%d] with mode 'local' must not set 'etp_id'", i))
				}
			case "etp":
				if !nonEmptyString(t, "etp_id") {
					return errx.Validation("invalid_config", fmt.Sprintf("log_exporter targets[%d] with mode 'etp' requires non-empty 'etp_id'", i))
				}
			default:
				return errx.Validation("invalid_config", fmt.Sprintf("log_exporter targets[%d].mode must be lowercase 'local' or 'etp', got %q", i, mode))
			}
		}
	case "metrics_exporter":
		targets, ok := cfg["targets"].([]any)
		if !ok || len(targets) == 0 {
			return errx.Validation("invalid_config", "metrics_exporter requires a non-empty 'targets' array")
		}
		for i, raw := range targets {
			t, ok := raw.(map[string]any)
			if !ok {
				return errx.Validation("invalid_config", fmt.Sprintf("metrics_exporter targets[%d] must be an object", i))
			}
			mode, _ := t["mode"].(string)
			switch mode {
			case "pull":
				if hasNonNullField(t, "etp_id") {
					return errx.Validation("invalid_config", fmt.Sprintf("metrics_exporter targets[%d] with mode 'pull' must not set 'etp_id'", i))
				}
				if listen, ok := t["listen"].(string); ok && !isValidSocketAddr(listen) {
					return errx.Validation("invalid_config", fmt.Sprintf("metrics_exporter targets[%d] listen %q must be a valid IP:PORT SocketAddr", i, listen))
				}
			case "push":
				if !nonEmptyString(t, "etp_id") {
					return errx.Validation("invalid_config", fmt.Sprintf("metrics_exporter targets[%d] with mode 'push' requires non-empty 'etp_id'", i))
				}
			default:
				return errx.Validation("invalid_config", fmt.Sprintf("metrics_exporter targets[%d].mode must be lowercase 'pull' or 'push', got %q", i, mode))
			}
		}
	case "trace_exporter":
		targets, ok := cfg["targets"].([]any)
		if !ok || len(targets) == 0 {
			return errx.Validation("invalid_config", "trace_exporter requires a non-empty 'targets' array")
		}
		for i, raw := range targets {
			t, ok := raw.(map[string]any)
			if !ok {
				return errx.Validation("invalid_config", fmt.Sprintf("trace_exporter targets[%d] must be an object", i))
			}
			if !nonEmptyString(t, "etp_id") {
				return errx.Validation("invalid_config", fmt.Sprintf("trace_exporter targets[%d] requires non-empty 'etp_id'", i))
			}
		}
	case "api_key_auth", "jwt_auth":
		mode, _ := cfg["mode"].(string)
		mode = strings.ToLower(strings.TrimSpace(mode))
		if mode == "external" {
			if !nonEmptyString(cfg, "etp_id") {
				return errx.Validation("invalid_config", fmt.Sprintf("%s mode 'external' requires non-empty 'etp_id'", kind))
			}
		} else if mode == "" || mode == "internal" {
			if hasNonNullField(cfg, "etp_id") {
				return errx.Validation("invalid_config", fmt.Sprintf("%s mode 'internal' must not set 'etp_id'", kind))
			}
		} else {
			return errx.Validation("invalid_config", fmt.Sprintf("%s mode must be 'internal' or 'external', got %q", kind, mode))
		}
	case "oauth2_introspection":
		if !nonEmptyString(cfg, "etp_id") {
			return errx.Validation("invalid_config", "oauth2_introspection requires non-empty 'etp_id'")
		}
	case "openai_token_quota":
		mode, _ := cfg["mode"].(string)
		mode = strings.ToLower(strings.TrimSpace(mode))
		if mode == "distributed" {
			if !nonEmptyString(cfg, "etp_id") {
				return errx.Validation("invalid_config", "openai_token_quota mode 'distributed' requires non-empty 'etp_id'")
			}
		} else if mode == "local" {
			if hasNonNullField(cfg, "etp_id") {
				return errx.Validation("invalid_config", "openai_token_quota mode 'local' must not set 'etp_id'")
			}
		} else if mode != "" {
			return errx.Validation("invalid_config", fmt.Sprintf("openai_token_quota mode must be 'local' or 'distributed', got %q", mode))
		}
	case "canary":
		if !nonEmptyString(cfg, "canary_upstream") {
			return errx.Validation("invalid_config", "canary requires non-empty 'canary_upstream'")
		}
	case "request_mirror":
		if !nonEmptyString(cfg, "mirror_upstream") {
			return errx.Validation("invalid_config", "request_mirror requires non-empty 'mirror_upstream'")
		}
	case "rate_limit":
		if algo, ok := cfg["algorithm"].(string); ok && strings.TrimSpace(algo) != "" {
			switch strings.ToLower(strings.TrimSpace(algo)) {
			case "token_bucket", "sliding_window", "fixed_window":
			default:
				return errx.Validation("invalid_config", fmt.Sprintf("rate_limit algorithm must be 'token_bucket', 'sliding_window', or 'fixed_window', got %q", algo))
			}
		}
		if strat, ok := cfg["key_strategy"].(string); ok && strings.TrimSpace(strat) != "" {
			switch strings.ToLower(strings.TrimSpace(strat)) {
			case "client_ip", "header", "route", "priority", "composite", "hierarchical":
			default:
				return errx.Validation("invalid_config", fmt.Sprintf("rate_limit key_strategy must be one of client_ip|header|route|priority|composite|hierarchical, got %q", strat))
			}
		}
		if fb, ok := cfg["fallback_behavior"].(string); ok && strings.TrimSpace(fb) != "" {
			switch strings.ToLower(strings.TrimSpace(fb)) {
			case "memory", "allow", "deny":
			default:
				return errx.Validation("invalid_config", fmt.Sprintf("rate_limit fallback_behavior must be 'memory', 'allow', or 'deny', got %q", fb))
			}
		}
	case "cors_preflight":
		if creds, _ := cfg["allow_credentials"].(bool); creds {
			if origins, ok := cfg["allowed_origins"].([]any); ok {
				for _, raw := range origins {
					if s, ok := raw.(string); ok {
						trimmed := strings.TrimSpace(s)
						if trimmed == "*" || strings.EqualFold(trimmed, "null") {
							return errx.Validation("invalid_config", "cors_preflight allowed_origins cannot contain '*' or 'null' when allow_credentials is true")
						}
					}
				}
			}
		}
	case "cors":
		if creds, _ := cfg["allow_credentials"].(bool); creds {
			if origins, ok := cfg["allow_origins"].([]any); ok {
				for _, raw := range origins {
					if s, ok := raw.(string); ok {
						trimmed := strings.TrimSpace(s)
						if trimmed == "*" || strings.EqualFold(trimmed, "null") {
							return errx.Validation("invalid_config", "cors allow_origins cannot contain '*' or 'null' when allow_credentials is true")
						}
					}
				}
			}
			if expose, ok := cfg["expose_headers"].([]any); ok {
				for _, raw := range expose {
					if s, ok := raw.(string); ok && strings.TrimSpace(s) == "*" {
						return errx.Validation("invalid_config", "cors expose_headers cannot contain '*' when allow_credentials is true")
					}
				}
			}
		}
	case "security_headers":
		if fo, ok := cfg["frame_options"].(string); ok && strings.TrimSpace(fo) != "" {
			upper := strings.ToUpper(strings.TrimSpace(fo))
			if upper != "DENY" && upper != "SAMEORIGIN" && upper != "NONE" {
				return errx.Validation("invalid_config", fmt.Sprintf("security_headers frame_options must be 'DENY', 'SAMEORIGIN', or 'none', got %q", fo))
			}
		}
	}
	return nil
}
