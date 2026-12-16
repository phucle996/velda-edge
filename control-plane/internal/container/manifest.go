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

	minMemoryBytes     = 64 * 1024
	defaultMemoryBytes = 4 * 1024 * 1024
	maxMemoryBytes     = 64 * 1024 * 1024
	defaultLogBytes    = 16 * 1024
	maxLogBytes        = 64 * 1024
	defaultCallDepth   = 256
	maxCallDepth       = 1024
	defaultFuelLimit   = 50000000
	maxFuelLimit       = 100000000
	defaultCodeBytes   = 4 * 1024 * 1024
	maxCodeBytes       = 4 * 1024 * 1024
	maxETPBindings     = 64
)

func defaultContainerLimits() ContainerLimits {
	return ContainerLimits{
		MaxMemoryBytes: defaultMemoryBytes,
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
	if in.MaxMemoryBytes != 0 {
		d.MaxMemoryBytes = min(max(in.MaxMemoryBytes, minMemoryBytes), maxMemoryBytes)
	}
	if in.MaxLogBytes != 0 {
		d.MaxLogBytes = min(in.MaxLogBytes, maxLogBytes)
	}
	if in.MaxCallDepth != 0 {
		d.MaxCallDepth = min(in.MaxCallDepth, maxCallDepth)
	}
	if in.MaxFuel != 0 {
		d.MaxFuel = min(in.MaxFuel, maxFuelLimit)
	}
	if in.MaxCodeBytes != 0 {
		d.MaxCodeBytes = min(in.MaxCodeBytes, maxCodeBytes)
	}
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
	setDefault("env", map[string]any{})
	setDefault("etps", []any{})
	setDefault("max_memory_bytes", float64(defaultMemoryBytes))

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
		sv, ok := v.(string)
		if !ok {
			return errx.Validation("invalid_config", fmt.Sprintf("container env[%q] must be a string", k))
		}
		if !secretbox.IsSealed(sv) && len(sv) > 8192 {
			return errx.Validation("invalid_config", fmt.Sprintf("container env[%q] exceeds maximum of 8192 bytes", k))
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

	memRaw, okMem := cfg["max_memory_bytes"].(float64)
	memVal := int64(memRaw)
	if !okMem || float64(memVal) != memRaw || memVal < minMemoryBytes || memVal > maxMemoryBytes || memVal%65536 != 0 {
		return errx.Validation("invalid_config", fmt.Sprintf("container max_memory_bytes must be a 65536-byte multiple between %d and %d", minMemoryBytes, maxMemoryBytes))
	}

	normalized, err := json.Marshal(map[string]any{
		"env":              envMap,
		"etps":             cleanETPs,
		"max_memory_bytes": memVal,
	})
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
