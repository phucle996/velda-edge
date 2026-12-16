package sync

import (
	"bytes"
	"compress/gzip"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"slices"
	"sort"
	"strings"

	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/aigw"
	"github.com/phucle/velda-edge/control-plane/internal/container"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

type WorkingDraft struct {
	Listeners    []listener.Listener   `json:"listeners"`
	Upstreams    []upstream.Upstream   `json:"upstreams"`
	Containers   []container.Container `json:"containers"`
	AiModels     []aigw.AiModel        `json:"ai_models,omitempty"`
	LlmUpstreams []aigw.LlmUpstream    `json:"llm_upstreams,omitempty"`
	AiKeys       []aigw.AiKey          `json:"ai_keys,omitempty"`
	TLS          []tlspkg.Profile      `json:"tls"`
	ETPs         []etp.ETP             `json:"etp"`
	Plugins      []plugin.Plugin       `json:"plugins"`
	Routes       []route.Route         `json:"routes"`
}

type CompiledBundle struct {
	Revision     uint64
	ConfigHash   string
	ContentHash  string
	ManifestJSON json.RawMessage
	DomainsJSON  json.RawMessage
	BundleJSON   []byte
	ZstdPayload  []byte
	GzipPayload  []byte
	Summary      string
}

type ManifestConfig struct {
	SchemaVersion uint32        `json:"schema_version"`
	Revision      uint64        `json:"revision"`
	Configuration ManifestFiles `json:"configuration"`
}

type ManifestFiles struct {
	Files []ManifestFileEntry `json:"files"`
}

type ManifestFileEntry struct {
	Name     string  `json:"name"`
	Path     string  `json:"path"`
	Required bool    `json:"required"`
	Revision *uint64 `json:"revision,omitempty"`
}

type SnapshotEnvelope struct {
	SchemaVersion uint32                     `json:"schema_version"`
	Revision      uint64                     `json:"revision"`
	Manifest      json.RawMessage            `json:"manifest,omitempty"`
	Domains       map[string]json.RawMessage `json:"domains"`
}

func ValidateCrossDomain(draft WorkingDraft) error {
	listenerMap := make(map[string]listener.Listener, len(draft.Listeners))
	enabledListeners := make([]listener.Listener, 0, len(draft.Listeners))
	hasTLSListener := false
	for _, l := range draft.Listeners {
		if !l.Enabled {
			continue
		}
		if listener.IsQUIC(l.Protocol) && !l.TLSEnabled {
			return errx.Validation("missing_tls", fmt.Sprintf("listener %q: %s (QUIC) requires tls.enabled = true", l.ID, l.Protocol))
		}
		if l.TLSEnabled {
			hasTLSListener = true
		}
		for _, prev := range enabledListeners {
			if listener.SocketTransport(prev.Protocol) == listener.SocketTransport(l.Protocol) && listener.AddressesOverlap(prev.Address, l.Address) {
				return errx.Validation("listener_port_conflict", fmt.Sprintf("listeners %q (%s://%s) and %q (%s://%s) conflict on bind address", prev.ID, listener.SocketTransport(prev.Protocol), prev.Address, l.ID, listener.SocketTransport(l.Protocol), l.Address))
			}
		}
		enabledListeners = append(enabledListeners, l)
		listenerMap[l.ID] = l
	}

	enabledTLS := 0
	seenSNI := make(map[string]string, len(draft.TLS))
	for _, t := range draft.TLS {
		if !t.Enabled {
			continue
		}
		enabledTLS++
		certSNIs, err := tlspkg.ExtractSNIsFromPEM(t.CertPEM)
		if err != nil {
			return errx.Validation("invalid_cert", fmt.Sprintf("TLS profile %q: %v", t.ID, err))
		}
		if len(certSNIs) == 0 {
			return errx.Validation("missing_sni", fmt.Sprintf("TLS profile %q: certificate has no DNS SAN or Common Name", t.ID))
		}
		sniList := certSNIs
		if len(t.SNI) > 0 {
			sniList = append(append([]string(nil), certSNIs...), t.SNI...)
		}
		seenInProfile := make(map[string]bool, len(sniList))
		for _, rawSNI := range sniList {
			sni := strings.ToLower(strings.TrimSpace(rawSNI))
			if sni == "" || seenInProfile[sni] {
				continue
			}
			seenInProfile[sni] = true
			if prev, dup := seenSNI[sni]; dup {
				return errx.Validation("duplicate_tls_sni", fmt.Sprintf("TLS profiles %q and %q both declare SNI %q", prev, t.ID, sni))
			}
			seenSNI[sni] = t.ID
		}
	}
	if hasTLSListener && enabledTLS == 0 {
		return errx.Validation("missing_tls_profile", "at least one enabled TLS profile is required when a listener has tls.enabled = true")
	}

	const (
		maxUpstreamTargets  = 16384
		maxContainerTargets = 16384
		maxEtpTargets       = 16384
	)
	upstreamMap := make(map[string]upstream.Upstream, len(draft.Upstreams))
	for _, u := range draft.Upstreams {
		if u.Enabled {
			upstreamMap[u.ID] = u
		}
	}
	if len(upstreamMap) > maxUpstreamTargets {
		return errx.Validation("upstream_limit_exceeded", fmt.Sprintf("gateway declares more than %d enabled upstreams", maxUpstreamTargets))
	}

	containerMap := make(map[string]container.Container, len(draft.Containers))
	for _, c := range draft.Containers {
		if c.Enabled {
			containerMap[c.ID] = c
		}
	}
	if len(containerMap) > maxContainerTargets {
		return errx.Validation("container_limit_exceeded", fmt.Sprintf("gateway declares more than %d enabled containers", maxContainerTargets))
	}

	etpMap := make(map[string]etp.ETP, len(draft.ETPs))
	for _, e := range draft.ETPs {
		if e.Enabled {
			etpMap[e.ID] = e
		}
	}
	if len(etpMap) > maxEtpTargets {
		return errx.Validation("etp_limit_exceeded", fmt.Sprintf("gateway declares more than %d enabled ETPs", maxEtpTargets))
	}

	llmUpstreamMap := make(map[string]aigw.LlmUpstream, len(draft.LlmUpstreams))
	for _, u := range draft.LlmUpstreams {
		if u.Enabled {
			llmUpstreamMap[u.ID] = u
		}
	}

	aiModelMap := make(map[string]aigw.AiModel, len(draft.AiModels))
	for _, m := range draft.AiModels {
		if !m.Enabled {
			continue
		}
		if _, exists := llmUpstreamMap[strings.TrimSpace(m.LlmUpstreamID)]; !exists {
			return errx.Validation("unknown_llm_upstream", fmt.Sprintf("AI model %q references unknown or disabled llm_upstream %q", m.ID, m.LlmUpstreamID))
		}
		aiModelMap[m.ID] = m
	}
	for _, m := range aiModelMap {
		if m.Cache != nil && m.Cache.Enabled && m.Cache.SemanticEnabled {
			embModelID := strings.TrimSpace(m.Cache.EmbeddingModelID)
			if embModelID == m.ID {
				return errx.Validation("invalid_embedding_model", fmt.Sprintf("AI model %q semantic cache cannot reference itself as embedding_model_id", m.ID))
			}
			if _, exists := aiModelMap[embModelID]; !exists {
				return errx.Validation("unknown_embedding_model", fmt.Sprintf("AI model %q semantic cache references unknown or disabled embedding_model_id %q", m.ID, embModelID))
			}
			vecEtpID := strings.TrimSpace(m.Cache.VectorETPID)
			vecEtp, ok := etpMap[vecEtpID]
			if !ok {
				return errx.Validation("unknown_vector_etp", fmt.Sprintf("AI model %q semantic cache references unknown or disabled vector_etp_id %q", m.ID, vecEtpID))
			}
			if !aigw.AllowedQuotaETPKinds[strings.ToLower(strings.TrimSpace(vecEtp.Kind))] {
				return errx.Validation("unsupported_vector_etp_kind", fmt.Sprintf("AI model %q vector_etp_id %q has unsupported kind %q (must be KV or SQL storage ETP)", m.ID, vecEtp.ID, vecEtp.Kind))
			}
		}
	}
	if len(aiModelMap) > 64 {
		return errx.Validation("ai_model_limit_exceeded", "gateway declares more than 64 enabled AI models")
	}
	if len(draft.AiKeys) > 1048576 {
		return errx.Validation("ai_key_limit_exceeded", "gateway declares more than 1048576 AI keys")
	}

	for _, l := range enabledListeners {
		if l.Protocol != "ai" {
			continue
		}
		var pc listener.ProtocolConfig
		if len(l.ProtocolConfig) == 0 || json.Unmarshal(l.ProtocolConfig, &pc) != nil || pc.Ai == nil {
			return errx.Validation("missing_ai_config", fmt.Sprintf("AI listener %q requires protocol_config.ai with mandatory quota_etp_id", l.ID))
		}
		qEtp, ok := etpMap[strings.TrimSpace(pc.Ai.QuotaETPID)]
		if !ok {
			return errx.Validation("unknown_quota_etp", fmt.Sprintf("AI listener %q references quota_etp_id %q which does not exist or is disabled", l.ID, pc.Ai.QuotaETPID))
		}
		if !aigw.AllowedQuotaETPKinds[strings.ToLower(strings.TrimSpace(qEtp.Kind))] {
			return errx.Validation("unsupported_quota_etp_kind", fmt.Sprintf("AI listener %q quota_etp_id %q has unsupported kind %q (must be KV or SQL storage ETP)", l.ID, qEtp.ID, qEtp.Kind))
		}
		seenWireNames := make(map[string]string, len(pc.Ai.ModelIDs))
		for _, rawMid := range pc.Ai.ModelIDs {
			mid := strings.TrimSpace(rawMid)
			m, exists := aiModelMap[mid]
			if !exists {
				return errx.Validation("unknown_ai_model", fmt.Sprintf("AI listener %q references unknown or disabled AI model %q", l.ID, mid))
			}
			if prev, dup := seenWireNames[m.ModelName]; dup {
				return errx.Validation("duplicate_wire_model_name", fmt.Sprintf("AI listener %q exposes duplicate model_name %q via models %q and %q", l.ID, m.ModelName, prev, m.ID))
			}
			seenWireNames[m.ModelName] = m.ID
		}
	}

	for _, c := range containerMap {
		var cfg map[string]any
		if len(c.Config) > 0 && json.Unmarshal(c.Config, &cfg) == nil {
			if rawETPs, ok := cfg["etps"].([]any); ok {
				for _, item := range rawETPs {
					etpID, _ := item.(string)
					etpID = strings.TrimSpace(etpID)
					if etpID == "" {
						continue
					}
					if _, exists := etpMap[etpID]; !exists {
						return errx.Validation("unknown_container_etp", fmt.Sprintf("container %q references ETP %q which does not exist or is disabled", c.ID, etpID))
					}
				}
			}
		}
	}

	const (
		maxGatewayPlugins = 256
		maxPhasePlugins   = 64
	)

	pluginMap := make(map[string]plugin.Plugin, len(draft.Plugins))
	backgroundCount := 0
	cacheZoneKeys := make(map[string]struct {
		owner string
		keys  []string
	})
	for _, p := range draft.Plugins {
		if !p.Enabled {
			continue
		}
		pluginMap[p.ID] = p
		if len(pluginMap) > maxGatewayPlugins {
			return errx.Validation("plugin_limit_exceeded", fmt.Sprintf("gateway declares more than %d enabled plugins (hard u8 arena limit)", maxGatewayPlugins))
		}

		var cfg map[string]any
		if len(p.Config) > 0 && json.Unmarshal(p.Config, &cfg) == nil {
			if p.Phase == "background" {
				backgroundCount++
			} else if p.Phase == "custom" {
				rawW, hasW := cfg["task_weight"]
				if !hasW || rawW == nil {
					return errx.Validation("invalid_config", fmt.Sprintf("custom plugin %q requires mandatory 'task_weight' (0..=100)", p.ID))
				}
				wf, ok := rawW.(float64)
				if !ok || wf != float64(int(wf)) || wf < 0 || wf > 100 {
					return errx.Validation("invalid_config", fmt.Sprintf("custom plugin %q 'task_weight' must be an integer in 0..=100", p.ID))
				}
				if runBg, ok := cfg["run_in_background"].(bool); ok && runBg {
					backgroundCount++
					eff := plugin.CodeTaskWeight(p.Kind, cfg) + int(wf)
					if eff <= 0 || eff > 100 {
						return errx.Validation("invalid_config", fmt.Sprintf("custom plugin %q in background phase requires effective task_weight in 1..=100 (got %d)", p.ID, eff))
					}
				}
			}
			if backgroundCount > maxPhasePlugins {
				return errx.Validation("phase_plugin_limit_exceeded", fmt.Sprintf("background phase exceeds max %d plugins", maxPhasePlugins))
			}
			if p.Kind == "canary" {
				target, _ := cfg["canary_upstream"].(string)
				target = strings.TrimSpace(target)
				if target == "" {
					return errx.Validation("unknown_canary_upstream", fmt.Sprintf("plugin %q requires non-empty canary_upstream", p.ID))
				}
				ups, exists := upstreamMap[target]
				if !exists {
					return errx.Validation("unknown_canary_upstream", fmt.Sprintf("plugin %q targets canary_upstream %q which does not exist", p.ID, target))
				}
				upsApp := strings.ToLower(strings.TrimSpace(ups.ApplicationProtocol))
				if upsApp == "tcp" || upsApp == "udp" {
					return errx.Validation("protocol_mismatch", fmt.Sprintf("plugin %q cannot target L4 %s upstream %q as canary_upstream", p.ID, upsApp, target))
				}
			}
			if p.Kind == "request_mirror" {
				target, _ := cfg["mirror_upstream"].(string)
				target = strings.TrimSpace(target)
				if target == "" {
					return errx.Validation("unknown_mirror_upstream", fmt.Sprintf("plugin %q requires non-empty mirror_upstream", p.ID))
				}
				ups, exists := upstreamMap[target]
				if !exists {
					return errx.Validation("unknown_mirror_upstream", fmt.Sprintf("plugin %q targets mirror_upstream %q which does not exist", p.ID, target))
				}
				upsApp := strings.ToLower(strings.TrimSpace(ups.ApplicationProtocol))
				if upsApp == "tcp" || upsApp == "udp" {
					return errx.Validation("protocol_mismatch", fmt.Sprintf("plugin %q cannot target L4 %s upstream %q as mirror_upstream", p.ID, upsApp, target))
				}
			}
			if p.Kind == "http_cache_lookup" || p.Kind == "http_cache_store" {
				if zoneRaw, ok := cfg["zone"].(string); ok && strings.TrimSpace(zoneRaw) != "" {
					zone := strings.TrimSpace(zoneRaw)
					keys := normalizeCacheKeyHeaders(cfg["key_headers"])
					if prev, exists := cacheZoneKeys[zone]; exists {
						if !slices.Equal(prev.keys, keys) {
							return errx.Validation("cache_zone_mismatch", fmt.Sprintf("HTTP cache zone %q has mismatched key_headers between %s (%v) and %s (%v)", zone, prev.owner, prev.keys, p.ID, keys))
						}
					} else {
						cacheZoneKeys[zone] = struct {
							owner string
							keys  []string
						}{owner: p.ID, keys: keys}
					}
				}
			}
			if err := validatePluginEtpRef(p.ID, p.Kind, cfg, etpMap); err != nil {
				return err
			}
			if targets, ok := cfg["targets"].([]any); ok {
				for _, rawTarget := range targets {
					if targetObj, ok := rawTarget.(map[string]any); ok {
						if err := validatePluginEtpRef(p.ID, p.Kind, targetObj, etpMap); err != nil {
							return err
						}
					}
				}
			}
		}
	}

	for _, rt := range draft.Routes {
		if !rt.Enabled {
			continue
		}
		lsn, ok := listenerMap[rt.ListenerID]
		if !ok {
			return errx.Validation("unknown_route_listener", fmt.Sprintf("route %q references unknown or disabled listener %q", rt.ID, rt.ListenerID))
		}
		lsnProto := strings.ToLower(strings.TrimSpace(lsn.Protocol))

		if rt.ETPID != "" {
			if rt.UpstreamID != "" || rt.ContainerID != "" {
				return errx.Validation("invalid_target", fmt.Sprintf("route %q cannot combine etp_id with upstream_id or container_id", rt.ID))
			}
			if _, ok := etpMap[rt.ETPID]; !ok {
				return errx.Validation("unknown_route_etp", fmt.Sprintf("route %q references unknown or disabled ETP %q", rt.ID, rt.ETPID))
			}
			if rt.Kind != "l4" || lsnProto != "etp" {
				return errx.Validation("protocol_mismatch", fmt.Sprintf("route %q: ETP %q requires an L4 'etp' listener, got %s/%s", rt.ID, rt.ETPID, rt.Kind, lsnProto))
			}
		} else if rt.ContainerID != "" {
			if rt.UpstreamID != "" {
				return errx.Validation("invalid_target", fmt.Sprintf("route %q cannot specify both upstream_id and container_id", rt.ID))
			}
			if _, ok := containerMap[rt.ContainerID]; !ok {
				return errx.Validation("unknown_route_container", fmt.Sprintf("route %q references unknown or disabled container %q", rt.ID, rt.ContainerID))
			}
			if rt.Kind != "l7" || (lsnProto != "http" && lsnProto != "http3") {
				return errx.Validation("protocol_mismatch", fmt.Sprintf("route %q: container %q requires an L7 HTTP listener, got %s/%s", rt.ID, rt.ContainerID, rt.Kind, lsnProto))
			}
		} else {
			if lsnProto == "etp" {
				return errx.Validation("protocol_mismatch", fmt.Sprintf("route %q: etp listener %q requires an etp_id target", rt.ID, lsn.ID))
			}
			ups, ok := upstreamMap[rt.UpstreamID]
			if !ok {
				return errx.Validation("unknown_route_upstream", fmt.Sprintf("route %q references unknown or disabled upstream %q", rt.ID, rt.UpstreamID))
			}

			upsProto := strings.ToLower(strings.TrimSpace(ups.ApplicationProtocol))
			upsTrans := strings.ToLower(strings.TrimSpace(ups.TransportProtocol))

			switch lsnProto {
			case "http", "http3":
				if rt.Kind != "l7" {
					return errx.Validation("protocol_mismatch", fmt.Sprintf("route %q: HTTP listener %q requires route kind 'l7', got %q", rt.ID, lsn.ID, rt.Kind))
				}
				if upsProto != "http1" && upsProto != "http2" && upsProto != "http3" {
					return errx.Validation("protocol_mismatch", fmt.Sprintf("route %q: HTTP listener %q cannot route to %q upstream %q (must be http1, http2, or http3)", rt.ID, lsn.ID, upsProto, ups.ID))
				}
			case "grpc_h2", "grpc_h3":
				if rt.Kind != "l7" {
					return errx.Validation("protocol_mismatch", fmt.Sprintf("route %q: gRPC listener %q requires route kind 'l7', got %q", rt.ID, lsn.ID, rt.Kind))
				}
				if upsProto != "grpc_h2" && upsProto != "grpc_h3" {
					return errx.Validation("protocol_mismatch", fmt.Sprintf("route %q: gRPC listener %q cannot route to %q upstream %q (must be grpc_h2 or grpc_h3)", rt.ID, lsn.ID, upsProto, ups.ID))
				}
			case "tcp", "udp":
				if rt.Kind != "l4" {
					return errx.Validation("protocol_mismatch", fmt.Sprintf("route %q: L4 %s listener %q requires route kind 'l4', got %q", rt.ID, lsnProto, lsn.ID, rt.Kind))
				}
				if upsProto != lsnProto {
					return errx.Validation("protocol_mismatch", fmt.Sprintf("route %q: L4 %s listener %q cannot route to %q upstream %q (must be %s)", rt.ID, lsnProto, lsn.ID, upsProto, ups.ID, lsnProto))
				}
				if lsnProto != upsTrans && !(lsnProto == "tcp" && upsTrans == "rdma") {
					return errx.Validation("protocol_mismatch", fmt.Sprintf("route %q: L4 %s listener %q does not match upstream %q transport %q", rt.ID, lsnProto, lsn.ID, ups.ID, upsTrans))
				}
			}

			// Streaming policy subset invariant: upstream streaming must be allowed by listener streaming.
			lClient, lServer := hasStreaming(lsn.Streaming)
			uClient, uServer := hasStreaming(ups.Streaming)
			if uClient && !lClient {
				return errx.Validation("streaming_policy_violation", fmt.Sprintf("route %q: upstream %q requires client streaming, but listener %q disables it", rt.ID, ups.ID, lsn.ID))
			}
			if uServer && !lServer {
				return errx.Validation("streaming_policy_violation", fmt.Sprintf("route %q: upstream %q requires server streaming, but listener %q disables it", rt.ID, ups.ID, lsn.ID))
			}
		}

		if len(rt.Plugins.PreRoute) > maxPhasePlugins || len(rt.Plugins.PreUpstream) > maxPhasePlugins || len(rt.Plugins.PostResponse) > maxPhasePlugins {
			return errx.Validation("phase_plugin_limit_exceeded", fmt.Sprintf("route %q exceeds max %d plugins per phase", rt.ID, maxPhasePlugins))
		}
		allRoutePlugins := make([]string, 0, len(rt.Plugins.PreRoute)+len(rt.Plugins.PreUpstream)+len(rt.Plugins.PostResponse))
		allRoutePlugins = append(allRoutePlugins, rt.Plugins.PreRoute...)
		allRoutePlugins = append(allRoutePlugins, rt.Plugins.PreUpstream...)
		allRoutePlugins = append(allRoutePlugins, rt.Plugins.PostResponse...)
		for _, pid := range allRoutePlugins {
			plg, exists := pluginMap[pid]
			if !exists {
				return errx.Validation("unknown_route_plugin", fmt.Sprintf("route %q references unknown or disabled plugin %q", rt.ID, pid))
			}
			if plg.Phase == "background" {
				return errx.Validation("background_plugin_on_route", fmt.Sprintf("route %q cannot attach background plugin %q", rt.ID, pid))
			}
			if (lsnProto == "grpc_h2" || lsnProto == "grpc_h3") && isHTTPOnlyPlugin(plg.Kind) {
				return errx.Validation("unsupported_plugin_protocol", fmt.Sprintf("route %q on gRPC listener %q cannot attach HTTP-only plugin %q (kind %q)", rt.ID, lsn.ID, pid, plg.Kind))
			}
			if lsnProto == "ai" {
				return errx.Validation("ai_listener_no_routes", fmt.Sprintf("route %q cannot attach to AI listener %q (AI listeners route directly via model_ids)", rt.ID, lsn.ID))
			}
			if lsnProto == "tcp" || lsnProto == "udp" || lsnProto == "etp" {
				return errx.Validation("unsupported_plugin_protocol", fmt.Sprintf("route %q on L4 %s listener %q cannot attach L7 plugin %q", rt.ID, lsnProto, lsn.ID, pid))
			}
		}
	}

	return nil
}

func normalizeCacheKeyHeaders(raw any) []string {
	arr, ok := raw.([]any)
	if !ok || len(arr) == 0 {
		return nil
	}
	out := make([]string, 0, len(arr))
	for _, item := range arr {
		if s, ok := item.(string); ok {
			out = append(out, strings.ToLower(strings.TrimSpace(s)))
		}
	}
	sort.Strings(out)
	return slices.Compact(out)
}

func allowedEtpKindsForPlugin(pluginKind string) []string {
	switch pluginKind {
	case "api_metering":
		return []string{"redis", "valkey", "dragonfly", "aws_elasticache", "gcp_memorystore", "upstash", "postgres", "mysql", "dynamodb"}
	case "rate_limit":
		return []string{"redis", "valkey", "dragonfly", "aws_elasticache", "gcp_memorystore", "upstash", "memcached", "dynamodb", "postgres", "mysql", "nats", "clickhouse", "elasticsearch", "s3"}
	case "log_exporter":
		return []string{"clickhouse", "elasticsearch", "loki", "s3", "kafka", "otlp"}
	case "metrics_exporter":
		return []string{"otlp", "statsd"}
	case "trace_exporter":
		return []string{"otlp"}
	case "jwt_auth":
		return []string{"vault", "aws_secrets_manager", "s3", "keycloak", "hydra", "authelia", "okta", "auth0", "entra_id", "cognito", "oidc"}
	case "oauth2_introspection":
		return []string{"vault", "keycloak", "hydra", "authelia", "okta", "auth0", "entra_id", "cognito", "oidc"}
	case "api_key_auth":
		return []string{"redis", "valkey", "dragonfly", "aws_elasticache", "gcp_memorystore", "upstash", "dynamodb", "postgres", "mysql", "vault", "aws_secrets_manager", "s3"}
	case "serverless_invoke":
		return []string{
			"aws_lambda",
			"gcp_cloud_functions",
			"gcp_cloud_run",
			"azure_functions",
			"cloudflare_workers",
			"vercel_functions",
			"supabase_edge",
			"deno_deploy",
			"fastly_compute",
			"netlify_functions",
			"openwhisk",
			"openfaas",
			"knative",
			"alibaba_fc",
			"tencent_scf",
			"http_faas",
		}
	default:
		return nil
	}
}

func validatePluginEtpRef(pluginID, pluginKind string, obj map[string]any, etpMap map[string]etp.ETP) error {
	if mode, ok := obj["mode"].(string); ok && (mode == "local" || mode == "pull") {
		if v, exists := obj["etp_id"]; exists && v != nil {
			return errx.Validation("invalid_etp_reference", fmt.Sprintf("plugin %q target with mode %q must not reference 'etp_id'", pluginID, mode))
		}
		return nil
	}
	rawID, exists := obj["etp_id"]
	if !exists || rawID == nil {
		return nil
	}
	etpID, ok := rawID.(string)
	if !ok || strings.TrimSpace(etpID) == "" {
		return errx.Validation("invalid_etp_reference", fmt.Sprintf("plugin %q has empty or non-string 'etp_id'", pluginID))
	}
	etpID = strings.TrimSpace(etpID)
	target, found := etpMap[etpID]
	if !found {
		return errx.Validation("unknown_etp_reference", fmt.Sprintf("plugin %q references ETP %q which does not exist", pluginID, etpID))
	}
	if rawKind, hasKind := obj["etp_kind"]; hasKind && rawKind != nil {
		declaredKind, ok := rawKind.(string)
		if !ok || strings.TrimSpace(declaredKind) == "" {
			return errx.Validation("etp_kind_mismatch", fmt.Sprintf("plugin %q has empty or non-string 'etp_kind' for ETP %q", pluginID, etpID))
		}
		declaredKind = strings.ToLower(strings.TrimSpace(declaredKind))
		if !strings.EqualFold(target.Kind, declaredKind) {
			return errx.Validation("etp_kind_mismatch", fmt.Sprintf("plugin %q expects ETP %q to have kind %q, got %q", pluginID, etpID, declaredKind, target.Kind))
		}
	}
	allowed := allowedEtpKindsForPlugin(pluginKind)
	if len(allowed) == 0 {
		return errx.Validation("unsupported_etp_reference", fmt.Sprintf("plugin %q (kind %q) does not support 'etp_id' references", pluginID, pluginKind))
	}
	targetKind := strings.ToLower(strings.TrimSpace(target.Kind))
	if !slices.Contains(allowed, targetKind) {
		return errx.Validation("incompatible_etp_kind", fmt.Sprintf("plugin %q (kind %q) requires ETP kind in [%s], but ETP %q has kind %q", pluginID, pluginKind, strings.Join(allowed, ", "), etpID, targetKind))
	}
	if pluginKind == "log_exporter" && targetKind == "kafka" {
		topic, _ := obj["topic"].(string)
		if strings.TrimSpace(topic) == "" {
			return errx.Validation("invalid_config", fmt.Sprintf("plugin %q Kafka log_exporter target %q requires non-empty 'topic'", pluginID, etpID))
		}
	}
	return nil
}

func isHTTPOnlyPlugin(kind string) bool {
	switch kind {
	case "cors_preflight",
		"https_redirect",
		"resource_limit",
		"waf_lite",
		"method_filter",
		"hmac_auth",
		"csrf",
		"bot_detection",
		"url_rewrite",
		"http_cache_lookup",
		"request_termination",
		"serverless_invoke",
		"security_headers",
		"cors",
		"http_cache_store",
		"response_header_mutation",
		"response_compression",
		"custom_script":
		return true
	default:
		return false
	}
}

func hasStreaming(modes []string) (client, server bool) {
	for _, m := range modes {
		switch strings.ToLower(strings.TrimSpace(m)) {
		case "client":
			client = true
		case "server":
			server = true
		}
	}
	return client, server
}

func Compile(draft WorkingDraft, revision uint64) (*CompiledBundle, error) {
	if err := ValidateCrossDomain(draft); err != nil {
		return nil, err
	}

	listenersDoc, err := buildListenersDomain(draft.Listeners)
	if err != nil {
		return nil, errx.Internal("marshal listeners domain", err)
	}
	upstreamsDoc, err := buildUpstreamsDomain(draft.Upstreams)
	if err != nil {
		return nil, errx.Internal("marshal upstreams domain", err)
	}
	containersDoc, err := buildContainersDomain(draft.Containers)
	if err != nil {
		return nil, errx.Internal("marshal containers domain", err)
	}
	aiDoc, err := buildAIDomain(draft.AiModels, draft.LlmUpstreams, draft.AiKeys)
	if err != nil {
		return nil, errx.Internal("marshal ai domain", err)
	}
	tlsDoc, err := buildTLSDomain(draft.TLS)
	if err != nil {
		return nil, errx.Internal("marshal tls domain", err)
	}
	etpDoc, err := buildETPDomain(draft.ETPs)
	if err != nil {
		return nil, errx.Internal("marshal etp domain", err)
	}
	pluginsDoc, err := buildPluginsDomain(draft.Plugins)
	if err != nil {
		return nil, errx.Internal("marshal plugins domain", err)
	}
	routesDoc, err := buildRoutesDomain(draft.Routes)
	if err != nil {
		return nil, errx.Internal("marshal routes domain", err)
	}

	domains := map[string]json.RawMessage{
		"listeners":  listenersDoc,
		"upstreams":  upstreamsDoc,
		"containers": containersDoc,
		"ai":         aiDoc,
		"tls":        tlsDoc,
		"etp":        etpDoc,
		"plugins":    pluginsDoc,
		"routes":     routesDoc,
	}
	domainsBytes, err := json.Marshal(domains)
	if err != nil {
		return nil, errx.Internal("marshal domains map", err)
	}
	contentSum := sha256.Sum256(domainsBytes)

	manifest := ManifestConfig{
		SchemaVersion: 1,
		Revision:      revision,
		Configuration: ManifestFiles{
			Files: []ManifestFileEntry{
				{Name: "listeners", Path: "listeners.json", Required: true},
				{Name: "upstreams", Path: "upstreams.json", Required: true},
				{Name: "containers", Path: "containers.json", Required: false},
				{Name: "ai", Path: "ai.json", Required: false},
				{Name: "tls", Path: "tls.json", Required: false},
				{Name: "etp", Path: "etp.json", Required: false},
				{Name: "routes", Path: "routes.json", Required: true},
				{Name: "plugins", Path: "plugins.json", Required: false},
			},
		},
	}
	manifestBytes, err := json.Marshal(manifest)
	if err != nil {
		return nil, errx.Internal("marshal manifest", err)
	}

	env := SnapshotEnvelope{
		SchemaVersion: 1,
		Revision:      revision,
		Manifest:      manifestBytes,
		Domains:       domains,
	}
	bundleBytes, err := json.Marshal(env)
	if err != nil {
		return nil, errx.Internal("marshal snapshot bundle", err)
	}
	bundleSum := sha256.Sum256(bundleBytes)

	zstdEnc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault))
	if err != nil {
		return nil, errx.Internal("create zstd encoder", err)
	}
	zstdBytes := zstdEnc.EncodeAll(bundleBytes, make([]byte, 0, len(bundleBytes)/2))
	_ = zstdEnc.Close()

	var gzBuf bytes.Buffer
	gzW, err := gzip.NewWriterLevel(&gzBuf, gzip.DefaultCompression)
	if err != nil {
		return nil, errx.Internal("create gzip encoder", err)
	}
	if _, err := gzW.Write(bundleBytes); err != nil {
		return nil, errx.Internal("gzip write", err)
	}
	if err := gzW.Close(); err != nil {
		return nil, errx.Internal("gzip close", err)
	}

	summary := fmt.Sprintf(
		"listeners=%d upstreams=%d containers=%d routes=%d plugins=%d tls=%d etp=%d",
		countEnabledListeners(draft.Listeners),
		countEnabledUpstreams(draft.Upstreams),
		countEnabledContainers(draft.Containers),
		countEnabledRoutes(draft.Routes),
		countEnabledPlugins(draft.Plugins),
		countEnabledTLS(draft.TLS),
		countEnabledETPs(draft.ETPs),
	)

	return &CompiledBundle{
		Revision:     revision,
		ConfigHash:   hex.EncodeToString(bundleSum[:]),
		ContentHash:  hex.EncodeToString(contentSum[:]),
		ManifestJSON: manifestBytes,
		DomainsJSON:  domainsBytes,
		BundleJSON:   bundleBytes,
		ZstdPayload:  zstdBytes,
		GzipPayload:  gzBuf.Bytes(),
		Summary:      summary,
	}, nil
}

func buildListenersDomain(items []listener.Listener) (json.RawMessage, error) {
	out := make([]map[string]any, 0, len(items))
	for _, l := range items {
		if !l.Enabled {
			continue
		}
		app := map[string]any{
			"protocol":  l.Protocol,
			"streaming": l.Streaming,
		}
		entry := map[string]any{
			"id":          l.ID,
			"address":     l.Address,
			"application": app,
			"tls":         map[string]any{"enabled": l.TLSEnabled},
		}
		if len(l.TelemetrySampling) > 0 && string(l.TelemetrySampling) != "null" {
			entry["telemetry_sampling"] = l.TelemetrySampling
		}
		if len(l.XDP) > 0 && string(l.XDP) != "null" {
			entry["xdp"] = l.XDP
		}
		if len(l.ProtocolConfig) > 0 {
			var extra map[string]json.RawMessage
			if json.Unmarshal(l.ProtocolConfig, &extra) == nil {
				for _, k := range []string{"http1", "http2", "http3", "grpc", "tcp", "ai"} {
					if v, ok := extra[k]; ok && len(v) > 0 && string(v) != "null" {
						entry[k] = v
					}
				}
			}
		}
		out = append(out, entry)
	}
	return json.Marshal(map[string]any{"schema_version": 1, "listeners": out})
}

func buildUpstreamsDomain(items []upstream.Upstream) (json.RawMessage, error) {
	out := make([]map[string]any, 0, len(items))
	for _, u := range items {
		if !u.Enabled {
			continue
		}
		entry := map[string]any{
			"id":   u.ID,
			"mode": u.Mode,
			"protocol": map[string]any{
				"transport":   u.TransportProtocol,
				"application": u.ApplicationProtocol,
				"streaming":   u.Streaming,
			},
			"endpoints":     u.Endpoints,
			"load_balancer": u.LoadBalancer,
			"timeouts":      u.Timeouts,
		}
		if len(u.Target) > 0 && string(u.Target) != "null" {
			entry["target"] = u.Target
		}
		if len(u.Resolver) > 0 && string(u.Resolver) != "null" {
			entry["resolver"] = u.Resolver
		}
		if len(u.HealthCheck) > 0 && string(u.HealthCheck) != "null" {
			entry["health_check"] = u.HealthCheck
		}
		if len(u.TLS) > 0 && string(u.TLS) != "null" {
			entry["tls"] = u.TLS
		}
		if len(u.Pool) > 0 && string(u.Pool) != "null" {
			entry["pool"] = u.Pool
		}
		if len(u.Buffer) > 0 && string(u.Buffer) != "null" {
			entry["buffer"] = u.Buffer
		}
		out = append(out, entry)
	}
	return json.Marshal(map[string]any{"schema_version": 1, "upstreams": out})
}

func buildTLSDomain(items []tlspkg.Profile) (json.RawMessage, error) {
	out := make([]map[string]any, 0, len(items))
	for _, t := range items {
		if !t.Enabled {
			continue
		}
		entry := map[string]any{
			"id":       t.ID,
			"sni":      t.SNI,
			"cert_pem": t.CertPEM,
			"key_pem":  t.KeyPEM,
			"versions": t.Versions,
			"alpn":     t.ALPN,
		}
		if t.ClientCAPEM != nil && *t.ClientCAPEM != "" {
			entry["client_ca_pem"] = *t.ClientCAPEM
		}
		out = append(out, entry)
	}
	return json.Marshal(map[string]any{"schema_version": 1, "tls": out})
}

func buildETPDomain(items []etp.ETP) (json.RawMessage, error) {
	out := make([]map[string]any, 0, len(items))
	for _, e := range items {
		if !e.Enabled {
			continue
		}
		entry := map[string]any{
			"id":       e.ID,
			"kind":     e.Kind,
			"security": e.Security,
			"pool":     e.Pool,
			"settings": e.Settings,
		}
		if e.ConnectionKey != "" {
			entry["connection_key"] = e.ConnectionKey
		}
		if e.ConnectionSecret != "" {
			entry["connection_secret"] = e.ConnectionSecret
		}
		if len(e.TLS) > 0 && string(e.TLS) != "null" {
			entry["tls"] = e.TLS
		}
		out = append(out, entry)
	}
	return json.Marshal(map[string]any{"schema_version": 1, "etps": out})
}

func buildPluginsDomain(items []plugin.Plugin) (json.RawMessage, error) {
	out := make([]map[string]any, 0, len(items))
	for _, p := range items {
		if !p.Enabled {
			continue
		}
		out = append(out, map[string]any{
			"id":     p.ID,
			"kind":   p.Kind,
			"config": p.Config,
		})
	}
	return json.Marshal(map[string]any{"schema_version": 1, "plugins": out})
}

func buildContainersDomain(items []container.Container) (json.RawMessage, error) {
	out := make([]map[string]any, 0, len(items))
	for _, c := range items {
		if !c.Enabled {
			continue
		}
		entry := map[string]any{
			"id":              c.ID,
			"artifact_sha256": c.ArtifactSHA256,
		}
		var cfg map[string]any
		if len(c.Config) > 0 && json.Unmarshal(c.Config, &cfg) == nil {
			for _, k := range []string{"env", "etps", "max_memory_bytes"} {
				if v, ok := cfg[k]; ok {
					entry[k] = v
				}
			}
		}
		out = append(out, entry)
	}
	return json.Marshal(map[string]any{"schema_version": 1, "containers": out})
}

func buildRoutesDomain(items []route.Route) (json.RawMessage, error) {
	out := make([]map[string]any, 0, len(items))
	for _, rt := range items {
		if !rt.Enabled {
			continue
		}
		entry := map[string]any{
			"id":       rt.ID,
			"kind":     rt.Kind,
			"listener": rt.ListenerID,
			"match":    rt.Match,
			"plugins":  rt.Plugins,
		}
		if rt.ETPID != "" {
			entry["etp"] = rt.ETPID
		} else if rt.ContainerID != "" {
			entry["container"] = rt.ContainerID
		} else {
			entry["upstream"] = rt.UpstreamID
		}
		if len(rt.Timeouts) > 0 && string(rt.Timeouts) != "{}" && string(rt.Timeouts) != "null" {
			entry["timeouts"] = rt.Timeouts
		}
		if len(rt.SessionAffinity) > 0 && string(rt.SessionAffinity) != "null" {
			entry["session_affinity"] = rt.SessionAffinity
		}
		out = append(out, entry)
	}
	return json.Marshal(map[string]any{"schema_version": 1, "routes": out})
}

func countEnabledListeners(items []listener.Listener) int {
	n := 0
	for _, x := range items {
		if x.Enabled {
			n++
		}
	}
	return n
}
func countEnabledUpstreams(items []upstream.Upstream) int {
	n := 0
	for _, x := range items {
		if x.Enabled {
			n++
		}
	}
	return n
}
func countEnabledRoutes(items []route.Route) int {
	n := 0
	for _, x := range items {
		if x.Enabled {
			n++
		}
	}
	return n
}
func countEnabledPlugins(items []plugin.Plugin) int {
	n := 0
	for _, x := range items {
		if x.Enabled {
			n++
		}
	}
	return n
}
func countEnabledTLS(items []tlspkg.Profile) int {
	n := 0
	for _, x := range items {
		if x.Enabled {
			n++
		}
	}
	return n
}
func countEnabledETPs(items []etp.ETP) int {
	n := 0
	for _, x := range items {
		if x.Enabled {
			n++
		}
	}
	return n
}
func countEnabledContainers(items []container.Container) int {
	n := 0
	for _, x := range items {
		if x.Enabled {
			n++
		}
	}
	return n
}

func buildAIDomain(models []aigw.AiModel, upstreams []aigw.LlmUpstream, keys []aigw.AiKey) (json.RawMessage, error) {
	outModels := make([]map[string]any, 0, len(models))
	for _, m := range models {
		if !m.Enabled {
			continue
		}
		entry := map[string]any{
			"id":              m.ID,
			"model_name":      m.ModelName,
			"llm_upstream_id": m.LlmUpstreamID,
			"tokens_5h_limit": m.Tokens5hLimit,
			"tokens_7d_limit": m.Tokens7dLimit,
			"max_inflight":    m.MaxInflight,
		}
		if m.Guardrail != nil {
			entry["guardrail"] = m.Guardrail
		}
		if m.Cache != nil {
			entry["cache"] = m.Cache
		}
		outModels = append(outModels, entry)
	}

	outUpstreams := make([]map[string]any, 0, len(upstreams))
	for _, u := range upstreams {
		if !u.Enabled {
			continue
		}
		hdrs := make([]map[string]string, 0, len(u.SealedHeaders))
		for _, h := range u.SealedHeaders {
			hdrs = append(hdrs, map[string]string{
				"name":  h.Name,
				"value": h.ValueEnc,
			})
		}
		entry := map[string]any{
			"id":                        u.ID,
			"transport":                 u.Transport,
			"base_path":                 u.BasePath,
			"endpoints":                 u.Endpoints,
			"headers":                   hdrs,
			"kv_cache_affinity":         u.KVCacheAffinity,
			"max_inflight_per_endpoint": u.MaxInflightPerEndpoint,
			"ttft_timeout_ms":           u.TTFTTimeoutMs,
		}
		outUpstreams = append(outUpstreams, entry)
	}

	outKeys := make([]map[string]any, 0, len(keys))
	for _, k := range keys {
		if k.ExpiresAt == nil || k.ExpiresAt.IsZero() || k.ExpiresAt.Unix() <= 0 {
			continue
		}
		allowed := k.AllowedModels
		if allowed == nil {
			allowed = []string{}
		}
		outKeys = append(outKeys, map[string]any{
			"key_hash_hex":    k.KeyHash,
			"expires_at_unix": uint64(k.ExpiresAt.Unix()),
			"allowed_models":  allowed,
			"tokens_5h_limit": k.Tokens5hLimit,
			"tokens_7d_limit": k.Tokens7dLimit,
			"max_inflight":    k.MaxInflight,
		})
	}

	return json.Marshal(map[string]any{
		"schema_version": 1,
		"ai_models":      outModels,
		"llm_upstreams":  outUpstreams,
		"ai_keys":        outKeys,
	})
}
