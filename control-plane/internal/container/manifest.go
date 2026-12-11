package container

import (
	"bytes"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

const (
	maxWasmUploadBytes = 16 * 1024 * 1024

	defaultMaxRequestBodyBytes = 64 * 1024
	maxRequestBodyBytesLimit   = 1024 * 1024
	defaultRodataBytes         = 256 * 1024
	defaultStackBytes          = 64 * 1024
	defaultHeapBytes           = 1024 * 1024
	defaultLogBytes            = 4 * 1024
	defaultCallDepth           = 64
	defaultFuelLimit           = 100000
	defaultSliceFuel           = 50000
	defaultMaxConcurrency      = 8
	defaultIdleTTLMs           = 60000
	defaultCodeBytes           = 1024 * 1024
	maxETPCallsLimit           = 256
	maxETPBindings             = 64
)

func defaultContainerLimits() ContainerLimits {
	return ContainerLimits{
		MaxRodataBytes: defaultRodataBytes,
		MaxStackBytes:  defaultStackBytes,
		MaxHeapBytes:   defaultHeapBytes,
		MaxLogBytes:    defaultLogBytes,
		MaxCallDepth:   defaultCallDepth,
		MaxFuel:        defaultFuelLimit,
		MaxCodeBytes:   defaultCodeBytes,
	}
}

func normalizeContainerLimits(in *ContainerLimits) ContainerLimits {
	d := defaultContainerLimits()
	if in == nil {
		return d
	}
	if in.MaxRodataBytes != 0 {
		d.MaxRodataBytes = in.MaxRodataBytes
	}
	if in.MaxStackBytes != 0 {
		d.MaxStackBytes = in.MaxStackBytes
	}
	if in.MaxHeapBytes != 0 {
		d.MaxHeapBytes = in.MaxHeapBytes
	}
	d.MaxLogBytes = in.MaxLogBytes
	if in.MaxCallDepth != 0 {
		d.MaxCallDepth = in.MaxCallDepth
	}
	if in.MaxFuel != 0 {
		d.MaxFuel = in.MaxFuel
	}
	if in.MaxCodeBytes != 0 {
		d.MaxCodeBytes = in.MaxCodeBytes
	}
	d.MaxETPCalls = in.MaxETPCalls
	return d
}

func isWasmMagic(raw []byte) bool {
	return len(raw) >= 8 && bytes.Equal(raw[:4], []byte{0x00, 0x61, 0x73, 0x6d})
}

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := errx.ValidateSlugID(id); err != nil {
		return err
	}
	sha, err := validateSHA256Hex(req.ArtifactSHA256)
	if err != nil {
		return errx.Validation("invalid_artifact_sha256", "container requires a 64-char lowercase hex artifact_sha256")
	}
	req.ArtifactSHA256 = sha

	cfg := map[string]any{}
	if len(bytes.TrimSpace(req.Config)) > 0 && string(bytes.TrimSpace(req.Config)) != "null" {
		if err := json.Unmarshal(req.Config, &cfg); err != nil {
			return errx.Validation("invalid_config", "container config must be a JSON object")
		}
	}

	setDefault := func(k string, v any) {
		if cur, ok := cfg[k]; !ok || cur == nil {
			cfg[k] = v
		}
	}
	setDefault("fail_mode", "fail_closed")
	setDefault("env", map[string]any{})
	setDefault("etps", []any{})
	setDefault("max_request_body_bytes", float64(defaultMaxRequestBodyBytes))
	setDefault("max_rodata_bytes", float64(defaultRodataBytes))
	setDefault("max_stack_bytes", float64(defaultStackBytes))
	setDefault("max_heap_bytes", float64(defaultHeapBytes))
	setDefault("max_log_bytes", float64(defaultLogBytes))
	setDefault("max_call_depth", float64(defaultCallDepth))
	setDefault("max_fuel", float64(defaultFuelLimit))
	setDefault("slice_fuel", float64(defaultSliceFuel))
	setDefault("max_concurrency_per_core", float64(defaultMaxConcurrency))
	setDefault("idle_ttl_ms", float64(defaultIdleTTLMs))
	setDefault("max_code_bytes", float64(defaultCodeBytes))

	fm, okFM := cfg["fail_mode"].(string)
	fm = strings.ToLower(strings.TrimSpace(fm))
	if !okFM || (fm != "fail_closed" && fm != "fail_open") {
		return errx.Validation("invalid_config", fmt.Sprintf("container fail_mode must be 'fail_closed' or 'fail_open', got %q", fm))
	}
	cfg["fail_mode"] = fm

	envMap, okEnv := cfg["env"].(map[string]any)
	if !okEnv {
		return errx.Validation("invalid_config", "container env must be a JSON object")
	}
	if len(envMap) > 64 {
		return errx.Validation("invalid_config", "container env exceeds maximum of 64 entries")
	}
	for k, v := range envMap {
		if strings.TrimSpace(k) == "" || len(k) > 128 {
			return errx.Validation("invalid_config", fmt.Sprintf("container env key %q must be 1..=128 chars", k))
		}
		if _, ok := v.(string); !ok {
			return errx.Validation("invalid_config", fmt.Sprintf("container env[%q] must be a string", k))
		}
	}

	rawETPs, okETPs := cfg["etps"].([]any)
	if !okETPs {
		return errx.Validation("invalid_config", "container etps must be an array of ETP IDs")
	}
	if len(rawETPs) > maxETPBindings {
		return errx.Validation("invalid_config", fmt.Sprintf("container etps exceeds maximum of %d bindings", maxETPBindings))
	}
	cleanETPs := make([]string, 0, len(rawETPs))
	seenETPs := make(map[string]struct{}, len(rawETPs))
	for _, item := range rawETPs {
		etpID, ok := item.(string)
		etpID = strings.TrimSpace(etpID)
		if !ok || etpID == "" {
			return errx.Validation("invalid_config", "container etps must contain non-empty string ETP IDs")
		}
		if _, dup := seenETPs[etpID]; dup {
			return errx.Validation("invalid_config", fmt.Sprintf("container etps contains duplicate ETP ID %q", etpID))
		}
		seenETPs[etpID] = struct{}{}
		cleanETPs = append(cleanETPs, etpID)
	}
	cfg["etps"] = cleanETPs

	if bodyF, ok := cfg["max_request_body_bytes"].(float64); !ok || float64(int64(bodyF)) != bodyF || bodyF < 0 || bodyF > maxRequestBodyBytesLimit {
		return errx.Validation("invalid_config", fmt.Sprintf("container max_request_body_bytes must be between 0 and %d", maxRequestBodyBytesLimit))
	}

	checkPageBound := func(field string, minV, maxV int64) error {
		f, ok := cfg[field].(float64)
		v := int64(f)
		if !ok || float64(v) != f || v < minV || v > maxV || v%4096 != 0 {
			return errx.Validation("invalid_config", fmt.Sprintf("container %s must be a 4096-byte multiple between %d and %d", field, minV, maxV))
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

	if cd, ok := cfg["max_call_depth"].(float64); !ok || cd < 4 || cd > 256 {
		return errx.Validation("invalid_config", "container max_call_depth must be between 4 and 256")
	}
	if mf, ok := cfg["max_fuel"].(float64); !ok || mf < 1000 || mf > 50000000 {
		return errx.Validation("invalid_config", "container max_fuel must be between 1000 and 50000000")
	}
	if sf, ok := cfg["slice_fuel"].(float64); !ok || sf < 1000 || sf > 50000000 {
		return errx.Validation("invalid_config", "container slice_fuel must be between 1000 and 50000000")
	}
	if mc, ok := cfg["max_concurrency_per_core"].(float64); !ok || mc < 1 || mc > 64 {
		return errx.Validation("invalid_config", "container max_concurrency_per_core must be between 1 and 64")
	}
	if ttl, ok := cfg["idle_ttl_ms"].(float64); !ok || ttl < 0 || ttl > 86400000 {
		return errx.Validation("invalid_config", "container idle_ttl_ms must be between 0 and 86400000")
	}
	rawMaxETP, hasMaxETP := cfg["max_etp_calls"]
	if !hasMaxETP || rawMaxETP == nil {
		if len(cleanETPs) > 0 {
			return errx.Validation("invalid_config", fmt.Sprintf("container with ETP bindings must explicitly set max_etp_calls (1..=%d)", maxETPCallsLimit))
		}
		cfg["max_etp_calls"] = float64(0)
	} else {
		ec, ok := rawMaxETP.(float64)
		if !ok || float64(int64(ec)) != ec || ec < 0 || ec > maxETPCallsLimit {
			return errx.Validation("invalid_config", fmt.Sprintf("container max_etp_calls must be an integer between 0 and %d", maxETPCallsLimit))
		}
		if len(cleanETPs) > 0 && ec == 0 {
			return errx.Validation("invalid_config", fmt.Sprintf("container with ETP bindings requires max_etp_calls >= 1 (ceiling %d)", maxETPCallsLimit))
		}
	}

	normalized, err := json.Marshal(cfg)
	if err != nil {
		return errx.Internal("marshal container config", err)
	}
	req.Config = normalized
	return nil
}

func Redact(c Container) Container {
	c.Config = secretbox.RedactJSON(c.Config, secretbox.ContainerSecretKeys)
	return c
}
