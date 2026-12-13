package route

import (
	"encoding/json"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := errx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Kind = strings.ToLower(strings.TrimSpace(req.Kind))
	if req.Kind != "l7" && req.Kind != "l4" {
		return errx.Validation("invalid_kind", "route kind is required and must be 'l7' or 'l4'")
	}
	req.ListenerID = strings.TrimSpace(req.ListenerID)
	req.UpstreamID = strings.TrimSpace(req.UpstreamID)
	req.ContainerID = strings.TrimSpace(req.ContainerID)
	req.ETPID = strings.TrimSpace(req.ETPID)
	if req.ListenerID == "" {
		return errx.Validation("missing_target", "listener_id is required")
	}
	targetCount := 0
	if req.UpstreamID != "" {
		targetCount++
	}
	if req.ContainerID != "" {
		targetCount++
	}
	if req.ETPID != "" {
		targetCount++
	}
	if targetCount != 1 {
		return errx.Validation("missing_target", "route must specify exactly one target: upstream_id, container_id, or etp_id")
	}
	if req.ContainerID != "" && req.Kind == "l4" {
		return errx.Validation("invalid_target", "l4 routes cannot target a container; containers are strictly L7 HTTP targets")
	}
	if req.ETPID != "" && req.Kind != "l4" {
		return errx.Validation("invalid_target", "etp routes must use kind 'l4' on an ETP listener")
	}

	if req.Kind == "l7" {
		hasMatch := (req.Match.Host != nil && strings.TrimSpace(*req.Match.Host) != "") ||
			(req.Match.Path != nil && strings.TrimSpace(*req.Match.Path) != "") ||
			(req.Match.PathPrefix != nil && strings.TrimSpace(*req.Match.PathPrefix) != "")
		if !hasMatch {
			return errx.Validation("missing_match", "l7 route must declare host, path, or path_prefix")
		}
		if req.Match.Path != nil && *req.Match.Path != "" && !strings.HasPrefix(*req.Match.Path, "/") {
			return errx.Validation("invalid_path", "match.path must start with '/'")
		}
		if req.Match.PathPrefix != nil && *req.Match.PathPrefix != "" && !strings.HasPrefix(*req.Match.PathPrefix, "/") {
			return errx.Validation("invalid_path_prefix", "match.path_prefix must start with '/'")
		}
		if len(req.SessionAffinity) > 0 && string(req.SessionAffinity) != "null" {
			return errx.Validation("invalid_session_affinity", "session_affinity is supported for l4 UDP routes only")
		}
		req.SessionAffinity = nil
	} else {
		if req.Match.Protocol == nil || strings.TrimSpace(*req.Match.Protocol) == "" {
			return errx.Validation("missing_protocol", "l4 route requires match.protocol ('tcp' or 'udp')")
		}
		p := strings.ToLower(strings.TrimSpace(*req.Match.Protocol))
		if p != "tcp" && p != "udp" {
			return errx.Validation("invalid_protocol", "l4 match.protocol must be 'tcp' or 'udp'")
		}
		req.Match = MatchRule{Protocol: &p}
		req.Plugins = PhasedPlugins{}

		if p == "udp" {
			if len(req.SessionAffinity) == 0 || string(req.SessionAffinity) == "null" {
				return errx.Validation("missing_session_affinity", "l4 UDP route requires explicit session_affinity { type, offset, len }")
			}
			var aff SessionAffinityConfig
			if err := json.Unmarshal(req.SessionAffinity, &aff); err != nil {
				return errx.Validation("invalid_session_affinity", "session_affinity must be valid JSON")
			}
			aff.Type = strings.ToLower(strings.TrimSpace(aff.Type))
			switch aff.Type {
			case "client_ip":
			case "token":
				if aff.Len == 0 || aff.Len > 16 {
					return errx.Validation("invalid_session_affinity", "session_affinity.len must be between 1 and 16 bytes for token affinity")
				}
				if int(aff.Offset)+int(aff.Len) > 65535 {
					return errx.Validation("invalid_session_affinity", "session_affinity offset + len exceeds 65535")
				}
			default:
				return errx.Validation("invalid_session_affinity", "session_affinity.type must be 'client_ip' or 'token'")
			}
			req.SessionAffinity, _ = json.Marshal(aff)
		} else {
			if len(req.SessionAffinity) > 0 && string(req.SessionAffinity) != "null" {
				return errx.Validation("invalid_session_affinity", "session_affinity is supported for l4 UDP routes only")
			}
			req.SessionAffinity = nil
		}
	}

	if len(req.Timeouts) == 0 || string(req.Timeouts) == "null" {
		return errx.Validation("missing_timeouts", "timeouts.downstream_idle_ms must be explicitly declared (> 0)")
	}
	var to TimeoutsConfig
	if err := json.Unmarshal(req.Timeouts, &to); err != nil || to.DownstreamIdleMs == 0 {
		return errx.Validation("invalid_timeouts", "timeouts.downstream_idle_ms is mandatory and must be > 0")
	}
	req.Timeouts, _ = json.Marshal(to)
	return nil
}
