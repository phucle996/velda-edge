package changeops

import (
	"encoding/json"
	"sort"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/container"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

type commitPayloadPart struct {
	Mode      string
	Payload   json.RawMessage
	CreatedAt time.Time
}

func mergeCommitPayloads(parts []commitPayloadPart) configops.ImportRequest {
	mode := "merge"
	lsns := map[string]listener.UpsertRequest{}
	ups := map[string]upstream.UpsertRequest{}
	ctrs := map[string]container.UpsertRequest{}
	tlsMap := map[string]tlspkg.UpsertRequest{}
	etpMap := map[string]etp.UpsertRequest{}
	plgMap := map[string]plugin.UpsertRequest{}
	rtMap := map[string]route.UpsertRequest{}

	delLsn := map[string]bool{}
	delUps := map[string]bool{}
	delCtr := map[string]bool{}
	delTLS := map[string]bool{}
	delETP := map[string]bool{}
	delPlg := map[string]bool{}
	delRt := map[string]bool{}

	for _, p := range parts {
		var req configops.ImportRequest
		if json.Unmarshal(p.Payload, &req) != nil {
			continue
		}
		if strings.EqualFold(strings.TrimSpace(p.Mode), "replace") {
			mode = "replace"
			clear(lsns)
			clear(ups)
			clear(ctrs)
			clear(tlsMap)
			clear(etpMap)
			clear(plgMap)
			clear(rtMap)
			clear(delLsn)
			clear(delUps)
			clear(delCtr)
			clear(delTLS)
			clear(delETP)
			clear(delPlg)
			clear(delRt)
		}
		if req.Deletes != nil {
			for _, id := range req.Deletes.Listeners {
				if id = strings.TrimSpace(id); id != "" {
					delete(lsns, id)
					delLsn[id] = true
				}
			}
			for _, id := range req.Deletes.Upstreams {
				if id = strings.TrimSpace(id); id != "" {
					delete(ups, id)
					delUps[id] = true
				}
			}
			for _, id := range req.Deletes.Containers {
				if id = strings.TrimSpace(id); id != "" {
					delete(ctrs, id)
					delCtr[id] = true
				}
			}
			for _, id := range req.Deletes.TLS {
				if id = strings.TrimSpace(id); id != "" {
					delete(tlsMap, id)
					delTLS[id] = true
				}
			}
			for _, id := range req.Deletes.ETPs {
				if id = strings.TrimSpace(id); id != "" {
					delete(etpMap, id)
					delETP[id] = true
				}
			}
			for _, id := range req.Deletes.Plugins {
				if id = strings.TrimSpace(id); id != "" {
					delete(plgMap, id)
					delPlg[id] = true
				}
			}
			for _, id := range req.Deletes.Routes {
				if id = strings.TrimSpace(id); id != "" {
					delete(rtMap, id)
					delRt[id] = true
				}
			}
		}
		for _, item := range req.Listeners {
			if id := strings.TrimSpace(item.ID); id != "" {
				item.ID = id
				lsns[id] = item
				delete(delLsn, id)
			}
		}
		for _, item := range req.Upstreams {
			if id := strings.TrimSpace(item.ID); id != "" {
				item.ID = id
				ups[id] = item
				delete(delUps, id)
			}
		}
		for _, item := range req.Containers {
			if id := strings.TrimSpace(item.ID); id != "" {
				item.ID = id
				ctrs[id] = item
				delete(delCtr, id)
			}
		}
		for _, item := range req.TLS {
			if id := strings.TrimSpace(item.ID); id != "" {
				item.ID = id
				tlsMap[id] = item
				delete(delTLS, id)
			}
		}
		for _, item := range req.ETPs {
			if id := strings.TrimSpace(item.ID); id != "" {
				item.ID = id
				etpMap[id] = item
				delete(delETP, id)
			}
		}
		for _, item := range req.Plugins {
			if id := strings.TrimSpace(item.ID); id != "" {
				item.ID = id
				plgMap[id] = item
				delete(delPlg, id)
			}
		}
		for _, item := range req.Routes {
			if id := strings.TrimSpace(item.ID); id != "" {
				item.ID = id
				rtMap[id] = item
				delete(delRt, id)
			}
		}
	}

	out := configops.ImportRequest{Mode: mode}
	for _, id := range sortedKeys(lsns) {
		out.Listeners = append(out.Listeners, lsns[id])
	}
	for _, id := range sortedKeys(ups) {
		out.Upstreams = append(out.Upstreams, ups[id])
	}
	for _, id := range sortedKeys(ctrs) {
		out.Containers = append(out.Containers, ctrs[id])
	}
	for _, id := range sortedKeys(tlsMap) {
		out.TLS = append(out.TLS, tlsMap[id])
	}
	for _, id := range sortedKeys(etpMap) {
		out.ETPs = append(out.ETPs, etpMap[id])
	}
	for _, id := range sortedKeys(plgMap) {
		out.Plugins = append(out.Plugins, plgMap[id])
	}
	for _, id := range sortedKeys(rtMap) {
		out.Routes = append(out.Routes, rtMap[id])
	}
	dels := &configops.ResourceDeletes{
		Listeners:  sortedBoolKeys(delLsn),
		Upstreams:  sortedBoolKeys(delUps),
		Containers: sortedBoolKeys(delCtr),
		TLS:        sortedBoolKeys(delTLS),
		ETPs:       sortedBoolKeys(delETP),
		Plugins:    sortedBoolKeys(delPlg),
		Routes:     sortedBoolKeys(delRt),
	}
	if len(dels.Listeners)+len(dels.Upstreams)+len(dels.Containers)+len(dels.TLS)+len(dels.ETPs)+len(dels.Plugins)+len(dels.Routes) > 0 {
		out.Deletes = dels
	}
	return out
}

func applyImportToWorkingDraft(base syncbranch.WorkingDraft, req configops.ImportRequest, dpSealer *secretbox.DPSealer, secrets *secretbox.Box, appliedAt ...time.Time) (syncbranch.WorkingDraft, error) {
	replace := strings.EqualFold(strings.TrimSpace(req.Mode), "replace")
	now := time.Now().UTC()
	if len(appliedAt) > 0 && !appliedAt[0].IsZero() {
		now = appliedAt[0].UTC()
	}

	lsns := map[string]listener.Listener{}
	ups := map[string]upstream.Upstream{}
	ctrs := map[string]container.Container{}
	tlsMap := map[string]tlspkg.Profile{}
	etpMap := map[string]etp.ETP{}
	plgMap := map[string]plugin.Plugin{}
	rtMap := map[string]route.Route{}

	if !replace {
		for _, v := range base.Listeners {
			lsns[v.ID] = v
		}
		for _, v := range base.Upstreams {
			ups[v.ID] = v
		}
		for _, v := range base.Containers {
			ctrs[v.ID] = v
		}
		for _, v := range base.TLS {
			tlsMap[v.ID] = v
		}
		for _, v := range base.ETPs {
			etpMap[v.ID] = v
		}
		for _, v := range base.Plugins {
			plgMap[v.ID] = v
		}
		for _, v := range base.Routes {
			rtMap[v.ID] = v
		}
		if req.Deletes != nil {
			for _, id := range req.Deletes.Listeners {
				delete(lsns, strings.TrimSpace(id))
			}
			for _, id := range req.Deletes.Upstreams {
				delete(ups, strings.TrimSpace(id))
			}
			for _, id := range req.Deletes.Containers {
				delete(ctrs, strings.TrimSpace(id))
			}
			for _, id := range req.Deletes.TLS {
				delete(tlsMap, strings.TrimSpace(id))
			}
			for _, id := range req.Deletes.ETPs {
				delete(etpMap, strings.TrimSpace(id))
			}
			for _, id := range req.Deletes.Plugins {
				delete(plgMap, strings.TrimSpace(id))
			}
			for _, id := range req.Deletes.Routes {
				delete(rtMap, strings.TrimSpace(id))
			}
		}
	}

	for _, item := range req.Listeners {
		id := strings.TrimSpace(item.ID)
		if err := listener.ValidateAndNormalize(id, &item); err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		prev, existed := lsns[id]
		ver := int64(1)
		createdAt := now
		if existed {
			ver = prev.Version + 1
			createdAt = prev.CreatedAt
		}
		enabled := item.Enabled == nil || *item.Enabled
		lsns[id] = listener.Listener{
			ID:                  id,
			Address:             item.Address,
			TransportProtocol:   item.TransportProtocol,
			ApplicationProtocol: item.ApplicationProtocol,
			Streaming:           item.Streaming,
			TLSEnabled:          item.TLSEnabled,
			TelemetrySampling:   item.TelemetrySampling,
			XDP:                 item.XDP,
			ProtocolConfig:      item.ProtocolConfig,
			Enabled:             enabled,
			Version:             ver,
			CreatedAt:           createdAt,
			UpdatedAt:           now,
		}
	}

	for _, item := range req.Upstreams {
		id := strings.TrimSpace(item.ID)
		if err := upstream.ValidateAndNormalize(id, &item); err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		prev, existed := ups[id]
		ver := int64(1)
		createdAt := now
		var existingTLS json.RawMessage
		if existed {
			ver = prev.Version + 1
			createdAt = prev.CreatedAt
			existingTLS = prev.TLS
		}
		tlsRaw, err := secretbox.SealDPJSON(dpSealer, secrets, item.TLS, existingTLS, secretbox.TLSSecretKeys, secretbox.AADUpstream(id))
		if err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		enabled := item.Enabled == nil || *item.Enabled
		ups[id] = upstream.Upstream{
			ID:                  id,
			Mode:                item.Mode,
			TransportProtocol:   item.TransportProtocol,
			ApplicationProtocol: item.ApplicationProtocol,
			Streaming:           item.Streaming,
			Target:              item.Target,
			Resolver:            item.Resolver,
			Endpoints:           item.Endpoints,
			LoadBalancer:        item.LoadBalancer,
			Timeouts:            item.Timeouts,
			HealthCheck:         item.HealthCheck,
			TLS:                 tlsRaw,
			Pool:                item.Pool,
			Buffer:              item.Buffer,
			Enabled:             enabled,
			Version:             ver,
			CreatedAt:           createdAt,
			UpdatedAt:           now,
		}
	}

	for _, item := range req.TLS {
		id := strings.TrimSpace(item.ID)
		if err := tlspkg.ValidateAndNormalize(id, &item); err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		prev, existed := tlsMap[id]
		ver := int64(1)
		createdAt := now
		var existingKey string
		if existed {
			ver = prev.Version + 1
			createdAt = prev.CreatedAt
			existingKey = prev.KeyPEM
		}
		sealedKey, err := secretbox.SealDPString(dpSealer, secrets, item.KeyPEM, existingKey, secretbox.AADTLS(id))
		if err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		enabled := item.Enabled == nil || *item.Enabled
		tlsMap[id] = tlspkg.Profile{
			ID:          id,
			SNI:         item.SNI,
			CertPEM:     item.CertPEM,
			KeyPEM:      sealedKey,
			ClientCAPEM: item.ClientCAPEM,
			Versions:    item.Versions,
			ALPN:        item.ALPN,
			Enabled:     enabled,
			Version:     ver,
			CertInfo:    tlspkg.ParseCertInfo(item.CertPEM),
			CreatedAt:   createdAt,
			UpdatedAt:   now,
		}
	}

	for _, item := range req.ETPs {
		id := strings.TrimSpace(item.ID)
		if err := etp.ValidateAndNormalize(id, &item); err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		prev, existed := etpMap[id]
		ver := int64(1)
		createdAt := now
		var existingTLS, existingSettings json.RawMessage
		var existingConnKey, existingConnSecret, existingOwnerID string
		var existingOwnerLevel int
		if existed {
			ver = prev.Version + 1
			createdAt = prev.CreatedAt
			existingTLS = prev.TLS
			existingSettings = prev.Settings
			existingConnKey = prev.ConnectionKey
			existingConnSecret = prev.ConnectionSecret
			existingOwnerID = prev.OwnerID
			existingOwnerLevel = prev.OwnerLevel
		}
		aad := secretbox.AADETP(id)
		tlsRaw, err := secretbox.SealDPJSON(dpSealer, secrets, item.TLS, existingTLS, secretbox.TLSSecretKeys, aad)
		if err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		settingsRaw, err := secretbox.SealDPJSON(dpSealer, secrets, item.Settings, existingSettings, secretbox.ETPSecretKeys, aad)
		if err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		connKey := strings.TrimSpace(item.ConnectionKey)
		if connKey == "" {
			connKey = existingConnKey
		}
		connSecret, err := secretbox.SealDPString(dpSealer, secrets, item.ConnectionSecret, existingConnSecret, aad)
		if err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		ownerID := strings.TrimSpace(item.OwnerID)
		ownerLevel := existingOwnerLevel
		if ownerID == "" {
			ownerID = existingOwnerID
		}
		if item.OwnerLevel != nil {
			ownerLevel = *item.OwnerLevel
		}
		enabled := item.Enabled == nil || *item.Enabled
		etpMap[id] = etp.ETP{
			ID:               id,
			Kind:             item.Kind,
			Security:         item.Security,
			Pool:             item.Pool,
			TLS:              tlsRaw,
			Settings:         settingsRaw,
			ConnectionKey:    connKey,
			ConnectionSecret: connSecret,
			OwnerID:          ownerID,
			OwnerLevel:       ownerLevel,
			Staged:           !existed,
			Enabled:          enabled,
			Version:          ver,
			CreatedAt:        createdAt,
			UpdatedAt:        now,
		}
	}

	for _, item := range req.Plugins {
		id := strings.TrimSpace(item.ID)
		phase, err := plugin.ValidateAndNormalize(id, &item)
		if err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		prev, existed := plgMap[id]
		ver := int64(1)
		createdAt := now
		var existingCfg json.RawMessage
		if existed {
			ver = prev.Version + 1
			createdAt = prev.CreatedAt
			existingCfg = prev.Config
		}
		cfgRaw, err := secretbox.SealDPJSON(dpSealer, secrets, item.Config, existingCfg, secretbox.PluginSecretKeys(item.Kind), secretbox.AADPlugin(id))
		if err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		enabled := item.Enabled == nil || *item.Enabled
		plgMap[id] = plugin.Plugin{
			ID:        id,
			Kind:      item.Kind,
			Phase:     phase,
			Config:    cfgRaw,
			Enabled:   enabled,
			Version:   ver,
			CreatedAt: createdAt,
			UpdatedAt: now,
		}
	}

	for _, item := range req.Containers {
		id := strings.TrimSpace(item.ID)
		if err := container.ValidateAndNormalize(id, &item); err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		prev, existed := ctrs[id]
		ver := int64(1)
		createdAt := now
		var existingCfg json.RawMessage
		if existed {
			ver = prev.Version + 1
			createdAt = prev.CreatedAt
			existingCfg = prev.Config
		}
		cfgRaw, err := secretbox.SealDPJSON(dpSealer, secrets, item.Config, existingCfg, secretbox.ContainerSecretKeys, secretbox.AADContainer(id))
		if err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		enabled := item.Enabled == nil || *item.Enabled
		ctrs[id] = container.Container{
			ID:             id,
			ArtifactSHA256: item.ArtifactSHA256,
			Config:         cfgRaw,
			Enabled:        enabled,
			Version:        ver,
			CreatedAt:      createdAt,
			UpdatedAt:      now,
		}
	}

	for _, item := range req.Routes {
		id := strings.TrimSpace(item.ID)
		if err := route.ValidateAndNormalize(id, &item); err != nil {
			return syncbranch.WorkingDraft{}, err
		}
		prev, existed := rtMap[id]
		ver := int64(1)
		createdAt := now
		if existed {
			ver = prev.Version + 1
			createdAt = prev.CreatedAt
		}
		enabled := item.Enabled == nil || *item.Enabled
		rtMap[id] = route.Route{
			ID:              id,
			Kind:            item.Kind,
			ListenerID:      item.ListenerID,
			UpstreamID:      item.UpstreamID,
			ContainerID:     item.ContainerID,
			ETPID:           item.ETPID,
			Match:           item.Match,
			Timeouts:        item.Timeouts,
			SessionAffinity: item.SessionAffinity,
			Plugins:         item.Plugins,
			Enabled:         enabled,
			Version:         ver,
			CreatedAt:       createdAt,
			UpdatedAt:       now,
		}
	}

	out := syncbranch.WorkingDraft{
		Listeners:    make([]listener.Listener, 0, len(lsns)),
		Upstreams:    make([]upstream.Upstream, 0, len(ups)),
		Containers:   make([]container.Container, 0, len(ctrs)),
		LlmUpstreams: base.LlmUpstreams,
		AiKeys:       base.AiKeys,
		TLS:          make([]tlspkg.Profile, 0, len(tlsMap)),
		ETPs:         make([]etp.ETP, 0, len(etpMap)),
		Plugins:      make([]plugin.Plugin, 0, len(plgMap)),
		Routes:       make([]route.Route, 0, len(rtMap)),
	}
	for _, id := range sortedKeys(lsns) {
		out.Listeners = append(out.Listeners, lsns[id])
	}
	for _, id := range sortedKeys(ups) {
		out.Upstreams = append(out.Upstreams, ups[id])
	}
	for _, id := range sortedKeys(ctrs) {
		out.Containers = append(out.Containers, ctrs[id])
	}
	for _, id := range sortedKeys(tlsMap) {
		out.TLS = append(out.TLS, tlsMap[id])
	}
	for _, id := range sortedKeys(etpMap) {
		out.ETPs = append(out.ETPs, etpMap[id])
	}
	for _, id := range sortedKeys(plgMap) {
		out.Plugins = append(out.Plugins, plgMap[id])
	}
	for _, id := range sortedKeys(rtMap) {
		out.Routes = append(out.Routes, rtMap[id])
	}
	return out, nil
}

func sortedKeys[V any](m map[string]V) []string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	return keys
}

func sortedBoolKeys(m map[string]bool) []string {
	if len(m) == 0 {
		return nil
	}
	keys := make([]string, 0, len(m))
	for k, v := range m {
		if v {
			keys = append(keys, k)
		}
	}
	sort.Strings(keys)
	return keys
}
