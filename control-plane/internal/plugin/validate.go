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
	if phase == "custom" {
		if err := validateCustomGenericConfig(req.Kind, cfg); err != nil {
			return "", err
		}
	}
	if err := validatePluginConfig(req.Kind, cfg); err != nil {
		return "", err
	}
	return phase, nil
}

func CodeTaskWeight(kind string, cfg map[string]any) int {
	switch kind {
	case "health_probe":
		return 1
	case "metrics_exporter":
		return 40
	case "trace_exporter":
		return 50
	case "log_exporter":
		return 80
	case "serverless_invoke":
		if mode, ok := cfg["invocation_mode"].(string); ok && strings.EqualFold(strings.TrimSpace(mode), "async") {
			return 10
		}
		return 0
	default:
		return 0
	}
}

func validateCustomGenericConfig(kind string, cfg map[string]any) error {
	rawW, exists := cfg["task_weight"]
	if !exists || rawW == nil {
		return errx.Validation("invalid_config", "custom plugin requires mandatory 'task_weight' (0..=100)")
	}
	wf, ok := rawW.(float64)
	if !ok || wf != float64(int(wf)) || wf < 0 || wf > 100 {
		return errx.Validation("invalid_config", "custom plugin 'task_weight' must be an integer between 0 and 100")
	}
	wInput := int(wf)

	rawBg, hasBg := cfg["run_in_background"]
	if !hasBg || rawBg == nil {
		return errx.Validation("invalid_config", "custom plugin requires mandatory boolean 'run_in_background'")
	}
	runBg, ok := rawBg.(bool)
	if !ok {
		return errx.Validation("invalid_config", "custom plugin 'run_in_background' must be a boolean")
	}
	if runBg {
		wCode := CodeTaskWeight(kind, cfg)
		effective := wCode + wInput
		if effective <= 0 {
			return errx.Validation("invalid_config", fmt.Sprintf("custom plugin attached to background phase requires effective task_weight > 0 (got 0 + %d + %d)", wCode, wInput))
		}
		if effective > 100 {
			return errx.Validation("invalid_config", fmt.Sprintf("custom plugin effective task_weight (%d = 0 + %d + %d) exceeds max 100", effective, wCode, wInput))
		}
	}
	return nil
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
	case "api_key_auth":
		mode, _ := cfg["mode"].(string)
		mode = strings.ToLower(strings.TrimSpace(mode))
		if mode == "external" {
			if !nonEmptyString(cfg, "etp_id") {
				return errx.Validation("invalid_config", "api_key_auth mode 'external' requires non-empty 'etp_id'")
			}
		} else if mode == "" || mode == "local" {
			if hasNonNullField(cfg, "etp_id") {
				return errx.Validation("invalid_config", "api_key_auth mode 'local' must not set 'etp_id'")
			}
		} else {
			return errx.Validation("invalid_config", fmt.Sprintf("api_key_auth mode must be 'local' or 'external', got %q", mode))
		}
	case "jwt_auth":
		mode, _ := cfg["mode"].(string)
		mode = strings.ToLower(strings.TrimSpace(mode))
		if mode == "external" {
			if !nonEmptyString(cfg, "etp_id") {
				return errx.Validation("invalid_config", "jwt_auth mode 'external' requires non-empty 'etp_id'")
			}
		} else if mode == "" || mode == "internal" {
			if hasNonNullField(cfg, "etp_id") {
				return errx.Validation("invalid_config", "jwt_auth mode 'internal' must not set 'etp_id'")
			}
		} else {
			return errx.Validation("invalid_config", fmt.Sprintf("jwt_auth mode must be 'internal' or 'external', got %q", mode))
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
	case "https_redirect":
		sc, okSC := cfg["status_code"].(float64)
		if okSC && sc != 301 && sc != 308 {
			return errx.Validation("invalid_config", "https_redirect status_code must be 301 or 308")
		}
		if port, okP := cfg["https_port"].(float64); okP && (port < 1 || port > 65535) {
			return errx.Validation("invalid_config", "https_redirect https_port must be between 1 and 65535")
		}
	case "method_filter":
		methods, ok := cfg["allowed_methods"].([]any)
		if !ok || len(methods) == 0 {
			return errx.Validation("invalid_config", "method_filter allowed_methods must be a non-empty array")
		}
		for _, m := range methods {
			s, ok := m.(string)
			if !ok || strings.TrimSpace(s) == "" || strings.ContainsAny(strings.TrimSpace(s), " \t\r\n") {
				return errx.Validation("invalid_config", "method_filter allowed_methods contains invalid HTTP method token")
			}
		}
	case "waf_lite":
		if pats, ok := cfg["patterns"].([]any); ok {
			for _, raw := range pats {
				s, ok := raw.(string)
				if !ok || strings.TrimSpace(s) == "" {
					return errx.Validation("invalid_config", "waf_lite patterns cannot contain empty or whitespace-only entries")
				}
			}
		}
	case "ip_filter":
		mode, _ := cfg["mode"].(string)
		mode = strings.ToLower(strings.TrimSpace(mode))
		if mode != "allow" && mode != "deny" {
			return errx.Validation("invalid_config", fmt.Sprintf("ip_filter mode must be 'allow' or 'deny', got %q", mode))
		}
		for _, field := range []string{"allow_cidrs", "deny_cidrs"} {
			if list, ok := cfg[field].([]any); ok {
				for _, raw := range list {
					s, ok := raw.(string)
					if !ok || strings.TrimSpace(s) == "" {
						return errx.Validation("invalid_config", fmt.Sprintf("ip_filter %s contains empty CIDR entry", field))
					}
					trimmed := strings.TrimSpace(s)
					if _, _, err := net.ParseCIDR(trimmed); err != nil && net.ParseIP(trimmed) == nil {
						return errx.Validation("invalid_config", fmt.Sprintf("ip_filter %s has invalid IP/CIDR %q", field, trimmed))
					}
				}
			}
		}
	case "hmac_auth":
		if algo, ok := cfg["signature_algorithm"].(string); ok && strings.TrimSpace(algo) != "" {
			a := strings.ToLower(strings.TrimSpace(algo))
			if a != "hmac-sha256" && a != "hmac-sha512" {
				return errx.Validation("invalid_config", fmt.Sprintf("hmac_auth signature_algorithm must be 'hmac-sha256' or 'hmac-sha512', got %q", algo))
			}
		}
		if enc, ok := cfg["signature_encoding"].(string); ok && strings.TrimSpace(enc) != "" {
			e := strings.ToLower(strings.TrimSpace(enc))
			if e != "hex" && e != "base64" {
				return errx.Validation("invalid_config", fmt.Sprintf("hmac_auth signature_encoding must be 'hex' or 'base64', got %q", enc))
			}
		}
		if skew, ok := cfg["clock_skew_seconds"].(float64); ok && (skew < 1 || skew > 86400) {
			return errx.Validation("invalid_config", "hmac_auth clock_skew_seconds must be between 1 and 86400")
		}
		if sh, ok := cfg["signed_headers"].([]any); ok && len(sh) == 0 {
			return errx.Validation("invalid_config", "hmac_auth signed_headers cannot be empty")
		}
	case "csrf":
		if sm, ok := cfg["safe_methods"].([]any); ok {
			for _, raw := range sm {
				if s, ok := raw.(string); ok {
					switch strings.ToUpper(strings.TrimSpace(s)) {
					case "GET", "HEAD", "OPTIONS", "TRACE":
					default:
						return errx.Validation("invalid_config", fmt.Sprintf("csrf non-idempotent method %q cannot be in safe_methods", s))
					}
				}
			}
		}
	case "bot_detection":
		if mode, ok := cfg["mode"].(string); ok && strings.TrimSpace(mode) != "" {
			switch strings.ToLower(strings.TrimSpace(mode)) {
			case "monitor", "enforce", "off":
			default:
				return errx.Validation("invalid_config", fmt.Sprintf("bot_detection mode must be 'monitor', 'enforce', or 'off', got %q", mode))
			}
		}
		if th, ok := cfg["thresholds"].(map[string]any); ok {
			d, okD := th["delay_score"].(float64)
			b, okB := th["block_score"].(float64)
			if okD && okB && d > b {
				return errx.Validation("invalid_config", "bot_detection thresholds.delay_score cannot exceed block_score")
			}
		}
	case "fault_injection":
		for _, sec := range []string{"delay", "abort"} {
			if obj, ok := cfg[sec].(map[string]any); ok {
				if pct, okP := obj["percentage"].(float64); okP && (pct < 0 || pct > 100) {
					return errx.Validation("invalid_config", fmt.Sprintf("fault_injection %s.percentage must be between 0 and 100", sec))
				}
			}
		}
	case "resource_limit":
		uriLen, okURI := cfg["max_uri_length"].(float64)
		hdrCnt, okCnt := cfg["max_headers_count"].(float64)
		hdrBytes, okBytes := cfg["max_header_bytes"].(float64)
		singleBytes, okSingle := cfg["max_single_header_bytes"].(float64)
		if !okURI || uriLen < 64 || uriLen > 65536 {
			return errx.Validation("invalid_config", "resource_limit max_uri_length must be between 64 and 65536 bytes")
		}
		if !okCnt || hdrCnt < 8 || hdrCnt > 1024 {
			return errx.Validation("invalid_config", "resource_limit max_headers_count must be between 8 and 1024")
		}
		if !okBytes || hdrBytes < 512 || hdrBytes > 1048576 {
			return errx.Validation("invalid_config", "resource_limit max_header_bytes must be between 512 and 1048576 bytes")
		}
		if !okSingle || singleBytes < 64 || singleBytes > hdrBytes {
			return errx.Validation("invalid_config", "resource_limit max_single_header_bytes must be between 64 and max_header_bytes")
		}
	case "security_headers":
		if fo, ok := cfg["frame_options"].(string); ok && strings.TrimSpace(fo) != "" {
			upper := strings.ToUpper(strings.TrimSpace(fo))
			if upper != "DENY" && upper != "SAMEORIGIN" && upper != "NONE" {
				return errx.Validation("invalid_config", fmt.Sprintf("security_headers frame_options must be 'DENY', 'SAMEORIGIN', or 'none', got %q", fo))
			}
		}
	case "serverless_invoke":
		for _, k := range []string{
			"etp_id", "task_weight", "run_in_background",
			"function_name", "qualifier", "path_override",
			"invocation_mode", "payload_format", "timeout_ms",
			"max_request_body_bytes", "max_response_body_bytes",
			"forward_request_body", "forward_headers", "strip_headers",
			"extra_headers", "fallback_behavior", "async_queue_capacity",
		} {
			if _, ok := cfg[k]; !ok {
				return errx.Validation("invalid_config", fmt.Sprintf("serverless_invoke is missing required field %q", k))
			}
		}
		etpID, _ := cfg["etp_id"].(string)
		if strings.TrimSpace(etpID) == "" {
			return errx.Validation("invalid_config", "serverless_invoke requires non-empty 'etp_id'")
		}
		mode, okMode := cfg["invocation_mode"].(string)
		if !okMode || (strings.ToLower(strings.TrimSpace(mode)) != "sync" && strings.ToLower(strings.TrimSpace(mode)) != "async") {
			return errx.Validation("invalid_config", fmt.Sprintf("serverless_invoke invocation_mode must be 'sync' or 'async', got %q", mode))
		}
		fmtVal, okFmt := cfg["payload_format"].(string)
		switch strings.ToLower(strings.TrimSpace(fmtVal)) {
		case "raw_http", "api_gateway_v2", "json_envelope":
			if !okFmt {
				return errx.Validation("invalid_config", "serverless_invoke requires 'payload_format'")
			}
		default:
			return errx.Validation("invalid_config", fmt.Sprintf("serverless_invoke payload_format must be 'raw_http', 'api_gateway_v2', or 'json_envelope', got %q", fmtVal))
		}
		fb, okFB := cfg["fallback_behavior"].(string)
		if !okFB || (strings.ToLower(strings.TrimSpace(fb)) != "fail_closed" && strings.ToLower(strings.TrimSpace(fb)) != "fail_open") {
			return errx.Validation("invalid_config", fmt.Sprintf("serverless_invoke fallback_behavior must be 'fail_closed' or 'fail_open', got %q", fb))
		}
		t, okT := cfg["timeout_ms"].(float64)
		if !okT || t < 50 || t > 120000 {
			return errx.Validation("invalid_config", "serverless_invoke timeout_ms must be between 50 and 120000")
		}
		reqMax, okReq := cfg["max_request_body_bytes"].(float64)
		if !okReq || reqMax < 0 || reqMax > 16777216 {
			return errx.Validation("invalid_config", "serverless_invoke max_request_body_bytes must be between 0 and 16777216")
		}
		respMax, okResp := cfg["max_response_body_bytes"].(float64)
		if !okResp || respMax < 1024 || respMax > 16777216 {
			return errx.Validation("invalid_config", "serverless_invoke max_response_body_bytes must be between 1024 and 16777216")
		}
		if _, ok := cfg["forward_request_body"].(bool); !ok {
			return errx.Validation("invalid_config", "serverless_invoke forward_request_body must be a boolean")
		}
		qCap, okQ := cfg["async_queue_capacity"].(float64)
		if !okQ || qCap < 1 || qCap > 65536 {
			return errx.Validation("invalid_config", "serverless_invoke async_queue_capacity must be between 1 and 65536")
		}
		if p, ok := cfg["path_override"].(string); ok && strings.TrimSpace(p) != "" && !strings.HasPrefix(strings.TrimSpace(p), "/") {
			return errx.Validation("invalid_config", "serverless_invoke path_override must start with '/'")
		}
	case "custom_container":
		for _, k := range []string{
			"artifact_sha256", "task_weight", "run_in_background",
			"fail_mode", "params",
			"max_rodata_bytes", "max_stack_bytes", "max_heap_bytes", "max_log_bytes",
			"max_call_depth", "max_fuel", "max_code_bytes",
		} {
			if _, ok := cfg[k]; !ok {
				return errx.Validation("invalid_config", fmt.Sprintf("custom_container is missing required field %q", k))
			}
		}
		sha, _ := cfg["artifact_sha256"].(string)
		sha = strings.ToLower(strings.TrimSpace(sha))
		if len(sha) != 64 {
			return errx.Validation("invalid_config", "custom_container requires a 64-char hex 'artifact_sha256'")
		}
		for i := 0; i < len(sha); i++ {
			c := sha[i]
			if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')) {
				return errx.Validation("invalid_config", "custom_container 'artifact_sha256' must be lowercase hex")
			}
		}
		fm, okFM := cfg["fail_mode"].(string)
		if !okFM || (strings.ToLower(strings.TrimSpace(fm)) != "fail_closed" && strings.ToLower(strings.TrimSpace(fm)) != "fail_open") {
			return errx.Validation("invalid_config", fmt.Sprintf("custom_container fail_mode must be 'fail_closed' or 'fail_open', got %q", fm))
		}
		if _, ok := cfg["params"].(map[string]any); !ok {
			return errx.Validation("invalid_config", "custom_container params must be a JSON object")
		}
		if rawEnv, exists := cfg["env"]; exists && rawEnv != nil {
			envMap, ok := rawEnv.(map[string]any)
			if !ok {
				return errx.Validation("invalid_config", "custom_container env must be a JSON object")
			}
			for k, v := range envMap {
				if strings.TrimSpace(k) == "" || len(k) > 128 {
					return errx.Validation("invalid_config", fmt.Sprintf("custom_container env key %q must be 1..=128 chars", k))
				}
				if _, ok := v.(string); !ok {
					return errx.Validation("invalid_config", fmt.Sprintf("custom_container env[%q] must be a string", k))
				}
			}
		}
		if rawSec, exists := cfg["secrets"]; exists && rawSec != nil {
			secMap, ok := rawSec.(map[string]any)
			if !ok {
				return errx.Validation("invalid_config", "custom_container secrets must be a JSON object")
			}
			for k, v := range secMap {
				if strings.TrimSpace(k) == "" || len(k) > 128 {
					return errx.Validation("invalid_config", fmt.Sprintf("custom_container secret key %q must be 1..=128 chars", k))
				}
				if _, ok := v.(string); !ok {
					return errx.Validation("invalid_config", fmt.Sprintf("custom_container secrets[%q] must be a string", k))
				}
			}
		}
		if rawSlice, exists := cfg["slice_fuel"]; exists && rawSlice != nil {
			sf, ok := rawSlice.(float64)
			if !ok || sf < 1000 || sf > 50000000 {
				return errx.Validation("invalid_config", "custom_container slice_fuel must be between 1000 and 50000000")
			}
		}
		if rawConc, exists := cfg["max_concurrency_per_core"]; exists && rawConc != nil {
			mc, ok := rawConc.(float64)
			if !ok || mc < 1 || mc > 64 {
				return errx.Validation("invalid_config", "custom_container max_concurrency_per_core must be between 1 and 64")
			}
		}
		if rawTTL, exists := cfg["idle_ttl_ms"]; exists && rawTTL != nil {
			ttl, ok := rawTTL.(float64)
			if !ok || ttl < 0 || ttl > 86400000 {
				return errx.Validation("invalid_config", "custom_container idle_ttl_ms must be between 0 and 86400000")
			}
		}
		checkPageBound := func(field string, minV, maxV int64) error {
			f, ok := cfg[field].(float64)
			v := int64(f)
			if !ok || float64(v) != f || v < minV || v > maxV || v%4096 != 0 {
				return errx.Validation("invalid_config", fmt.Sprintf("custom_container %s must be a 4096-byte multiple between %d and %d", field, minV, maxV))
			}
			return nil
		}
		if err := checkPageBound("max_rodata_bytes", 4096, 4*1024*1024); err != nil {
			return err
		}
		if err := checkPageBound("max_stack_bytes", 4096, 1024*1024); err != nil {
			return err
		}
		if err := checkPageBound("max_heap_bytes", 4096, 16*1024*1024); err != nil {
			return err
		}
		if err := checkPageBound("max_log_bytes", 0, 64*1024); err != nil {
			return err
		}
		if err := checkPageBound("max_code_bytes", 4096, 4*1024*1024); err != nil {
			return err
		}
		cd, okCD := cfg["max_call_depth"].(float64)
		if !okCD || cd < 4 || cd > 256 {
			return errx.Validation("invalid_config", "custom_container max_call_depth must be between 4 and 256")
		}
		mf, okMF := cfg["max_fuel"].(float64)
		if !okMF || mf < 1000 || mf > 50000000 {
			return errx.Validation("invalid_config", "custom_container max_fuel must be between 1000 and 50000000")
		}
	}
	return nil
}
