package etp

import (
	"encoding/json"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := httpx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Kind = strings.ToLower(strings.TrimSpace(req.Kind))
	if !validKinds[req.Kind] {
		return httpx.Validation("unknown_etp_kind", fmt.Sprintf("unknown ETP kind %q", req.Kind))
	}
	req.Security = strings.ToLower(strings.TrimSpace(req.Security))
	if req.Security == "" {
		req.Security = "plain"
	}
	if req.Security != "plain" && req.Security != "tls" && req.Security != "mtls" {
		return httpx.Validation("invalid_security", "security must be 'plain', 'tls', or 'mtls'")
	}
	if len(req.Pool) == 0 || string(req.Pool) == "null" {
		req.Pool = json.RawMessage(`{"pool_size":4,"connect_timeout_ms":2000,"idle_timeout_ms":60000}`)
	}
	if len(req.Settings) == 0 || string(req.Settings) == "null" {
		req.Settings = json.RawMessage(`{}`)
	} else if !json.Valid(req.Settings) {
		return httpx.Validation("invalid_settings", "settings must be valid JSON")
	}
	return nil
}
