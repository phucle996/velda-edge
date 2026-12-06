package sync

import (
	"bytes"
	"compress/gzip"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

type WorkingDraft struct {
	Listeners []listener.Listener `json:"listeners"`
	Upstreams []upstream.Upstream `json:"upstreams"`
	TLS       []tlspkg.Profile    `json:"tls"`
	ETPs      []etp.ETP           `json:"etp"`
	Plugins   []plugin.Plugin     `json:"plugins"`
	Routes    []route.Route       `json:"routes"`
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
	usedAddr := make(map[string]string, len(draft.Listeners))
	for _, l := range draft.Listeners {
		if !l.Enabled {
			continue
		}
		key := l.TransportProtocol + "://" + l.Address
		if prev, dup := usedAddr[key]; dup {
			return httpx.Validation("listener_port_conflict", fmt.Sprintf("listeners %q and %q conflict on %s", prev, l.ID, key))
		}
		usedAddr[key] = l.ID
		listenerMap[l.ID] = l
	}

	upstreamMap := make(map[string]upstream.Upstream, len(draft.Upstreams))
	for _, u := range draft.Upstreams {
		if u.Enabled {
			upstreamMap[u.ID] = u
		}
	}

	etpMap := make(map[string]etp.ETP, len(draft.ETPs))
	for _, e := range draft.ETPs {
		if e.Enabled {
			etpMap[e.ID] = e
		}
	}

	pluginMap := make(map[string]plugin.Plugin, len(draft.Plugins))
	for _, p := range draft.Plugins {
		if !p.Enabled {
			continue
		}
		pluginMap[p.ID] = p

		var cfg map[string]any
		if len(p.Config) > 0 && json.Unmarshal(p.Config, &cfg) == nil {
			if p.Kind == "canary" {
				if target, ok := cfg["canary_upstream"].(string); ok && strings.TrimSpace(target) != "" {
					if _, exists := upstreamMap[strings.TrimSpace(target)]; !exists {
						return httpx.Validation("unknown_canary_upstream", fmt.Sprintf("plugin %q targets canary_upstream %q which does not exist", p.ID, target))
					}
				}
			}
			if p.Kind == "request_mirror" {
				if target, ok := cfg["mirror_upstream"].(string); ok && strings.TrimSpace(target) != "" {
					if _, exists := upstreamMap[strings.TrimSpace(target)]; !exists {
						return httpx.Validation("unknown_mirror_upstream", fmt.Sprintf("plugin %q targets mirror_upstream %q which does not exist", p.ID, target))
					}
				}
			}
			if etpID, ok := cfg["etp_id"].(string); ok && strings.TrimSpace(etpID) != "" {
				if _, exists := etpMap[strings.TrimSpace(etpID)]; !exists {
					return httpx.Validation("unknown_etp_reference", fmt.Sprintf("plugin %q references ETP %q which does not exist", p.ID, etpID))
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
			return httpx.Validation("unknown_route_listener", fmt.Sprintf("route %q references unknown or disabled listener %q", rt.ID, rt.ListenerID))
		}
		ups, ok := upstreamMap[rt.UpstreamID]
		if !ok {
			return httpx.Validation("unknown_route_upstream", fmt.Sprintf("route %q references unknown or disabled upstream %q", rt.ID, rt.UpstreamID))
		}

		// Streaming policy subset invariant: upstream streaming must be allowed by listener streaming.
		lClient, lServer := hasStreaming(lsn.Streaming)
		uClient, uServer := hasStreaming(ups.Streaming)
		if uClient && !lClient {
			return httpx.Validation("streaming_policy_violation", fmt.Sprintf("route %q: upstream %q requires client streaming, but listener %q disables it", rt.ID, ups.ID, lsn.ID))
		}
		if uServer && !lServer {
			return httpx.Validation("streaming_policy_violation", fmt.Sprintf("route %q: upstream %q requires server streaming, but listener %q disables it", rt.ID, ups.ID, lsn.ID))
		}

		allRoutePlugins := make([]string, 0, len(rt.Plugins.PreRoute)+len(rt.Plugins.PreUpstream)+len(rt.Plugins.PostResponse))
		allRoutePlugins = append(allRoutePlugins, rt.Plugins.PreRoute...)
		allRoutePlugins = append(allRoutePlugins, rt.Plugins.PreUpstream...)
		allRoutePlugins = append(allRoutePlugins, rt.Plugins.PostResponse...)
		for _, pid := range allRoutePlugins {
			plg, exists := pluginMap[pid]
			if !exists {
				return httpx.Validation("unknown_route_plugin", fmt.Sprintf("route %q references unknown or disabled plugin %q", rt.ID, pid))
			}
			if plg.Phase == "background" {
				return httpx.Validation("background_plugin_on_route", fmt.Sprintf("route %q cannot attach background plugin %q", rt.ID, pid))
			}
		}
	}

	return nil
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
		return nil, httpx.Internal("marshal listeners domain", err)
	}
	upstreamsDoc, err := buildUpstreamsDomain(draft.Upstreams)
	if err != nil {
		return nil, httpx.Internal("marshal upstreams domain", err)
	}
	tlsDoc, err := buildTLSDomain(draft.TLS)
	if err != nil {
		return nil, httpx.Internal("marshal tls domain", err)
	}
	etpDoc, err := buildETPDomain(draft.ETPs, revision)
	if err != nil {
		return nil, httpx.Internal("marshal etp domain", err)
	}
	pluginsDoc, err := buildPluginsDomain(draft.Plugins)
	if err != nil {
		return nil, httpx.Internal("marshal plugins domain", err)
	}
	routesDoc, err := buildRoutesDomain(draft.Routes)
	if err != nil {
		return nil, httpx.Internal("marshal routes domain", err)
	}

	domains := map[string]json.RawMessage{
		"listeners": listenersDoc,
		"upstreams": upstreamsDoc,
		"tls":       tlsDoc,
		"etp":       etpDoc,
		"plugins":   pluginsDoc,
		"routes":    routesDoc,
	}
	domainsBytes, err := json.Marshal(domains)
	if err != nil {
		return nil, httpx.Internal("marshal domains map", err)
	}
	contentSum := sha256.Sum256(domainsBytes)

	manifest := ManifestConfig{
		SchemaVersion: 1,
		Revision:      revision,
		Configuration: ManifestFiles{
			Files: []ManifestFileEntry{
				{Name: "listeners", Path: "listeners.json", Required: true},
				{Name: "upstreams", Path: "upstreams.json", Required: true},
				{Name: "tls", Path: "tls.json", Required: false},
				{Name: "etp", Path: "etp.json", Required: false},
				{Name: "routes", Path: "routes.json", Required: true},
				{Name: "plugins", Path: "plugins.json", Required: false},
			},
		},
	}
	manifestBytes, err := json.Marshal(manifest)
	if err != nil {
		return nil, httpx.Internal("marshal manifest", err)
	}

	env := SnapshotEnvelope{
		SchemaVersion: 1,
		Revision:      revision,
		Manifest:      manifestBytes,
		Domains:       domains,
	}
	bundleBytes, err := json.Marshal(env)
	if err != nil {
		return nil, httpx.Internal("marshal snapshot bundle", err)
	}
	bundleSum := sha256.Sum256(bundleBytes)

	zstdEnc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault))
	if err != nil {
		return nil, httpx.Internal("create zstd encoder", err)
	}
	zstdBytes := zstdEnc.EncodeAll(bundleBytes, make([]byte, 0, len(bundleBytes)/2))
	_ = zstdEnc.Close()

	var gzBuf bytes.Buffer
	gzW, err := gzip.NewWriterLevel(&gzBuf, gzip.DefaultCompression)
	if err != nil {
		return nil, httpx.Internal("create gzip encoder", err)
	}
	if _, err := gzW.Write(bundleBytes); err != nil {
		return nil, httpx.Internal("gzip write", err)
	}
	if err := gzW.Close(); err != nil {
		return nil, httpx.Internal("gzip close", err)
	}

	summary := fmt.Sprintf(
		"listeners=%d upstreams=%d routes=%d plugins=%d tls=%d etp=%d",
		countEnabledListeners(draft.Listeners),
		countEnabledUpstreams(draft.Upstreams),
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
			"protocol":  l.ApplicationProtocol,
			"streaming": l.Streaming,
		}
		if l.ApplicationVersion != nil && *l.ApplicationVersion != "" {
			app["version"] = *l.ApplicationVersion
		}
		entry := map[string]any{
			"id":          l.ID,
			"address":     l.Address,
			"transport":   map[string]any{"protocol": l.TransportProtocol},
			"application": app,
			"tls":         map[string]any{"enabled": l.TLSEnabled},
		}
		if len(l.TelemetrySampling) > 0 && string(l.TelemetrySampling) != "null" {
			entry["telemetry_sampling"] = l.TelemetrySampling
		}
		if len(l.ProtocolConfig) > 0 {
			var extra map[string]json.RawMessage
			if json.Unmarshal(l.ProtocolConfig, &extra) == nil {
				for _, k := range []string{"http1", "http2", "http3", "grpc", "raw"} {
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

func buildETPDomain(items []etp.ETP, revision uint64) (json.RawMessage, error) {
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
		if len(e.TLS) > 0 && string(e.TLS) != "null" {
			entry["tls"] = e.TLS
		}
		out = append(out, entry)
	}
	return json.Marshal(map[string]any{"schema_version": 1, "revision": revision, "etps": out})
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
			"upstream": rt.UpstreamID,
			"plugins":  rt.Plugins,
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
