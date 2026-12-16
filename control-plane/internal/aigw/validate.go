package aigw

import (
	"fmt"
	"math"
	"net"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

var AllowedQuotaETPKinds = map[string]bool{
	"valkey":          true,
	"redis":           true,
	"dragonfly":       true,
	"aws_elasticache": true,
	"gcp_memorystore": true,
	"upstash":         true,
	"postgres":        true,
	"mysql":           true,
}

var forbiddenUpstreamHeaders = map[string]bool{
	"host":              true,
	"content-length":    true,
	"transfer-encoding": true,
	"connection":        true,
	"te":                true,
	"upgrade":           true,
	"keep-alive":        true,
	"proxy-connection":  true,
}

func isValidHeaderName(name string) bool {
	if len(name) == 0 || len(name) > 128 {
		return false
	}
	for i := 0; i < len(name); i++ {
		c := name[i]
		isAlphaNum := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9')
		if !isAlphaNum && !strings.ContainsRune("!#$%&'*+-.^_`|~", rune(c)) {
			return false
		}
	}
	return true
}

func ValidateLlmUpstream(id string, req *LlmUpstreamUpsert) error {
	if err := errx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Transport = strings.ToLower(strings.TrimSpace(req.Transport))
	switch req.Transport {
	case "http1", "http2", "rdma":
	default:
		return errx.Validation("invalid_transport", "transport is required and must be 'http1', 'http2', or 'rdma'")
	}
	req.BasePath = strings.TrimRight(strings.TrimSpace(req.BasePath), "/")
	if req.BasePath != "" && !strings.HasPrefix(req.BasePath, "/") {
		return errx.Validation("invalid_base_path", "base_path must start with '/'")
	}

	if len(req.Endpoints) == 0 {
		return errx.Validation("missing_endpoints", "llm_upstream requires at least one backend endpoint")
	}
	for i := range req.Endpoints {
		addr := strings.TrimSpace(req.Endpoints[i].Address)
		host, port, err := net.SplitHostPort(addr)
		if err != nil || host == "" || port == "" {
			return errx.Validation("invalid_endpoint", fmt.Sprintf("endpoint %q must be host:port", req.Endpoints[i].Address))
		}
		req.Endpoints[i].Address = addr
		if req.Endpoints[i].Weight == 0 {
			return errx.Validation("invalid_endpoint_weight", fmt.Sprintf("endpoint %q weight must be >= 1", addr))
		}
	}

	if len(req.Headers) > 32 {
		return errx.Validation("too_many_headers", "llm_upstream supports at most 32 custom headers")
	}
	seenHeaders := make(map[string]bool, len(req.Headers))
	cleanHeaders := make([]LlmHeaderInput, 0, len(req.Headers))
	for _, h := range req.Headers {
		name := strings.TrimSpace(h.Name)
		val := strings.TrimSpace(h.Value)
		if name == "" && val == "" {
			continue
		}
		if !isValidHeaderName(name) {
			return errx.Validation("invalid_header_name", fmt.Sprintf("invalid HTTP header name %q", h.Name))
		}
		low := strings.ToLower(name)
		if forbiddenUpstreamHeaders[low] {
			return errx.Validation("forbidden_header_name", fmt.Sprintf("header %q is managed by the gateway and cannot be overridden", name))
		}
		if seenHeaders[low] {
			return errx.Validation("duplicate_header_name", fmt.Sprintf("duplicate custom header %q", name))
		}
		if strings.ContainsAny(val, "\r\n") {
			return errx.Validation("invalid_header_value", fmt.Sprintf("header %q value must not contain CR or LF", name))
		}
		if len(val) > 8192 {
			return errx.Validation("invalid_header_value", fmt.Sprintf("header %q value exceeds 8192 bytes", name))
		}
		seenHeaders[low] = true
		cleanHeaders = append(cleanHeaders, LlmHeaderInput{Name: name, Value: val})
	}
	req.Headers = cleanHeaders

	if req.KVCacheAffinity == nil {
		return errx.Validation("missing_kv_cache_affinity", "kv_cache_affinity must be explicitly declared (true or false)")
	}
	if req.TTFTTimeoutMs < 500 || req.TTFTTimeoutMs > 600000 {
		return errx.Validation("invalid_ttft_timeout", "ttft_timeout_ms is required and must be between 500 and 600000")
	}
	return nil
}

func ValidateAiModel(id string, req *AiModelUpsert) error {
	if err := errx.ValidateSlugID(id); err != nil {
		return err
	}
	req.ModelName = strings.TrimSpace(req.ModelName)
	if req.ModelName == "" {
		return errx.Validation("missing_model_name", "model_name is required (exact OpenAI wire model ID)")
	}
	if len(req.ModelName) > 128 {
		return errx.Validation("invalid_model_name", "model_name must be <= 128 characters")
	}
	req.LlmUpstreamID = strings.TrimSpace(req.LlmUpstreamID)
	if req.LlmUpstreamID == "" {
		return errx.Validation("missing_llm_upstream_id", "llm_upstream_id is required")
	}
	if req.Guardrail != nil {
		action := strings.ToLower(strings.TrimSpace(req.Guardrail.Action))
		if action != "block" && action != "redact" {
			return errx.Validation("invalid_guardrail_action", "guardrail.action is required and must be 'block' or 'redact'")
		}
		req.Guardrail.Action = action
		seen := make(map[string]bool, len(req.Guardrail.BlockedTerms))
		clean := make([]string, 0, len(req.Guardrail.BlockedTerms))
		for _, raw := range req.Guardrail.BlockedTerms {
			t := strings.TrimSpace(raw)
			if t == "" {
				continue
			}
			if len(t) > 256 {
				return errx.Validation("invalid_guardrail_term", "each guardrail blocked_term must be <= 256 bytes")
			}
			low := strings.ToLower(t)
			if !seen[low] {
				seen[low] = true
				clean = append(clean, t)
			}
		}
		if len(clean) > 256 {
			return errx.Validation("too_many_guardrail_terms", "guardrail blocked_terms must contain <= 256 entries")
		}
		req.Guardrail.BlockedTerms = clean
	}
	if req.Cache != nil && req.Cache.Enabled {
		if req.Cache.ExactMaxBytes < 1024*1024 || req.Cache.ExactMaxBytes > 1024*1024*1024 {
			return errx.Validation("invalid_cache_size", "cache.exact_max_bytes is required and must be between 1 MiB and 1 GiB")
		}
		if req.Cache.TTLSecs == 0 || req.Cache.TTLSecs > 86400 {
			return errx.Validation("invalid_cache_ttl", "cache.ttl_secs is required and must be between 1 and 86400")
		}
		req.Cache.EmbeddingUpstreamID = strings.TrimSpace(req.Cache.EmbeddingUpstreamID)
		req.Cache.EmbeddingModel = strings.TrimSpace(req.Cache.EmbeddingModel)
		req.Cache.VectorETPID = strings.TrimSpace(req.Cache.VectorETPID)
		if req.Cache.SemanticEnabled {
			if req.Cache.EmbeddingUpstreamID == "" || req.Cache.EmbeddingModel == "" {
				return errx.Validation("missing_embedding_config", "semantic cache requires non-empty embedding_upstream_id and embedding_model")
			}
			if req.Cache.VectorETPID == "" {
				return errx.Validation("missing_vector_etp", "semantic cache requires non-empty vector_etp_id")
			}
			if req.Cache.SimilarityThreshold == nil || math.IsNaN(*req.Cache.SimilarityThreshold) || *req.Cache.SimilarityThreshold < 0.80 || *req.Cache.SimilarityThreshold > 0.9999 {
				return errx.Validation("invalid_cache_threshold", "semantic cache requires explicit similarity_threshold between 0.80 and 0.9999")
			}
			if req.Cache.MaxSemanticCandidates == nil || *req.Cache.MaxSemanticCandidates < 8 || *req.Cache.MaxSemanticCandidates > 1024 {
				return errx.Validation("invalid_cache_candidates", "semantic cache requires explicit max_semantic_candidates between 8 and 1024")
			}
		} else {
			req.Cache.EmbeddingUpstreamID = ""
			req.Cache.EmbeddingModel = ""
			req.Cache.VectorETPID = ""
			req.Cache.SimilarityThreshold = nil
			req.Cache.MaxSemanticCandidates = nil
		}
	}
	return nil
}

func ValidateAiKey(req *AiKeyCreate) error {
	req.Name = strings.TrimSpace(req.Name)
	if len(req.Name) > 128 {
		return errx.Validation("invalid_name", "name must be <= 128 characters")
	}
	if req.ExpiresAt == nil || req.ExpiresAt.IsZero() {
		return errx.Validation("missing_expires_at", "expires_at is required (permanent AI keys are forbidden)")
	}
	if !req.ExpiresAt.After(time.Now().UTC()) {
		return errx.Validation("invalid_expires_at", "expires_at must be in the future")
	}
	seen := make(map[string]bool, len(req.AllowedModels))
	clean := make([]string, 0, len(req.AllowedModels))
	for _, raw := range req.AllowedModels {
		m := strings.TrimSpace(raw)
		if m == "" {
			continue
		}
		if m == "*" {
			req.AllowedModels = []string{"*"}
			return nil
		}
		if !seen[m] {
			seen[m] = true
			clean = append(clean, m)
		}
	}
	req.AllowedModels = clean
	return nil
}
