package aigw

import (
	"fmt"
	"net"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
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

func CanAccess(actor user.Actor, ownerID string, ownerLevel int) bool {
	eff := actor.EffectiveLevel()
	if eff == user.RootLevel {
		return true
	}
	if eff < ownerLevel {
		return true
	}
	return ownerID != "" && actor.ID == ownerID && eff <= ownerLevel
}

func ValidateLlmUpstream(id string, req *LlmUpstreamUpsert) error {
	if err := errx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Transport = strings.ToLower(strings.TrimSpace(req.Transport))
	if req.Transport == "" {
		req.Transport = "http1"
	}
	switch req.Transport {
	case "http1", "http2", "rdma":
	default:
		return errx.Validation("invalid_transport", "transport must be 'http1', 'http2', or 'rdma'")
	}
	req.TLSSNI = strings.TrimSpace(req.TLSSNI)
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
			req.Endpoints[i].Weight = 1
		}
	}

	if req.TTFTTimeoutMs == 0 {
		req.TTFTTimeoutMs = 30000
	}
	if req.TTFTTimeoutMs < 500 || req.TTFTTimeoutMs > 600000 {
		return errx.Validation("invalid_ttft_timeout", "ttft_timeout_ms must be between 500 and 600000")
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
		if action == "" {
			action = "block"
		}
		if action != "block" && action != "redact" {
			return errx.Validation("invalid_guardrail_action", "guardrail.action must be 'block' or 'redact'")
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
	return nil
}

func ValidateAiKey(req *AiKeyCreate) error {
	req.Name = strings.TrimSpace(req.Name)
	if len(req.Name) > 128 {
		return errx.Validation("invalid_name", "name must be <= 128 characters")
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
