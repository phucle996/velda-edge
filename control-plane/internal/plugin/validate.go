package plugin

import (
	"encoding/json"
	"fmt"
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
	return phase, nil
}
