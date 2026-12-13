package changeops

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type etpOwnerInfo struct {
	ownerID    string
	ownerLevel int
}

func (s *Service) loadETPOwnerMap(ctx context.Context) map[string]etpOwnerInfo {
	out := map[string]etpOwnerInfo{}
	draft, err := s.syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		return out
	}
	for _, e := range draft.ETPs {
		out[e.ID] = etpOwnerInfo{ownerID: e.OwnerID, ownerLevel: e.OwnerLevel}
	}
	return out
}

func canAccessETPOwner(actor user.Actor, id, ownerID string, ownerLevel *int, owners map[string]etpOwnerInfo) bool {
	if actor.EffectiveLevel() == user.RootLevel {
		return true
	}
	oid := strings.TrimSpace(ownerID)
	olvl := 0
	hasLvl := false
	if ownerLevel != nil {
		olvl = *ownerLevel
		hasLvl = true
	}
	if info, ok := owners[strings.TrimSpace(id)]; ok {
		if oid == "" {
			oid = info.ownerID
		}
		if !hasLvl {
			olvl = info.ownerLevel
			hasLvl = true
		}
	}
	if !hasLvl {
		return false
	}
	return etp.CanAccess(actor, oid, olvl)
}

func canAccessETPMap(actor user.Actor, m map[string]any, fallbackID string, owners map[string]etpOwnerInfo) bool {
	id := strings.TrimSpace(fallbackID)
	if s, ok := m["id"].(string); ok && strings.TrimSpace(s) != "" {
		id = strings.TrimSpace(s)
	}
	oid, _ := m["owner_id"].(string)
	var olvl *int
	if n, ok := m["owner_level"].(float64); ok {
		v := int(n)
		olvl = &v
	}
	return canAccessETPOwner(actor, id, oid, olvl, owners)
}

func filterImportRequestETPs(actor user.Actor, req configops.ImportRequest, owners map[string]etpOwnerInfo) (configops.ImportRequest, bool, bool) {
	hadHidden := false
	if len(req.ETPs) > 0 {
		kept := make([]etp.UpsertRequest, 0, len(req.ETPs))
		for _, item := range req.ETPs {
			if canAccessETPOwner(actor, item.ID, item.OwnerID, item.OwnerLevel, owners) {
				kept = append(kept, item)
			} else {
				hadHidden = true
			}
		}
		req.ETPs = kept
	}
	if req.Deletes != nil && len(req.Deletes.ETPs) > 0 {
		keptDel := make([]string, 0, len(req.Deletes.ETPs))
		for _, id := range req.Deletes.ETPs {
			if canAccessETPOwner(actor, id, "", nil, owners) {
				keptDel = append(keptDel, id)
			} else {
				hadHidden = true
			}
		}
		req.Deletes.ETPs = keptDel
	}
	hasVisible := len(req.Listeners) > 0 || len(req.Upstreams) > 0 || len(req.Containers) > 0 ||
		len(req.Routes) > 0 || len(req.Plugins) > 0 || len(req.TLS) > 0 || len(req.ETPs) > 0
	if req.Deletes != nil {
		if len(req.Deletes.Listeners) > 0 || len(req.Deletes.Upstreams) > 0 || len(req.Deletes.Containers) > 0 ||
			len(req.Deletes.Routes) > 0 || len(req.Deletes.Plugins) > 0 || len(req.Deletes.TLS) > 0 || len(req.Deletes.ETPs) > 0 {
			hasVisible = true
		}
	}
	return req, hadHidden, hasVisible
}

func summarizeImport(req configops.ImportRequest) string {
	delCount := 0
	if req.Deletes != nil {
		delCount = len(req.Deletes.Listeners) + len(req.Deletes.Upstreams) + len(req.Deletes.Containers) + len(req.Deletes.Routes) +
			len(req.Deletes.Plugins) + len(req.Deletes.TLS) + len(req.Deletes.ETPs)
	}
	summary := fmt.Sprintf("listeners=%d upstreams=%d containers=%d routes=%d plugins=%d tls=%d etp=%d",
		len(req.Listeners), len(req.Upstreams), len(req.Containers), len(req.Routes),
		len(req.Plugins), len(req.TLS), len(req.ETPs))
	if delCount > 0 {
		summary += fmt.Sprintf(" deletes=%d", delCount)
	}
	return summary
}

func filterCommitForActor(actor user.Actor, c Commit, owners map[string]etpOwnerInfo) (Commit, bool) {
	if actor.EffectiveLevel() == user.RootLevel {
		return c, true
	}
	var req configops.ImportRequest
	if err := json.Unmarshal(c.Payload, &req); err != nil {
		return c, true
	}
	filtered, hadHidden, hasVisible := filterImportRequestETPs(actor, req, owners)
	if !hadHidden {
		return c, true
	}
	if !hasVisible {
		return Commit{}, false
	}
	b, err := json.Marshal(filtered)
	if err == nil {
		c.Payload = secretbox.RedactJSON(b, secretbox.AllConfigSecretKeys())
	}
	c.Summary = summarizeImport(filtered)
	return c, true
}

func filterDomainsJSONETPs(actor user.Actor, raw json.RawMessage, owners map[string]etpOwnerInfo) json.RawMessage {
	if len(raw) == 0 || actor.EffectiveLevel() == user.RootLevel {
		return raw
	}
	var domains map[string]json.RawMessage
	if json.Unmarshal(raw, &domains) != nil {
		return raw
	}
	etpDomainRaw, ok := domains["etp"]
	if !ok || len(etpDomainRaw) == 0 {
		return raw
	}
	var wrapper map[string]json.RawMessage
	if json.Unmarshal(etpDomainRaw, &wrapper) != nil {
		return raw
	}
	var items []json.RawMessage
	if json.Unmarshal(wrapper["etps"], &items) != nil {
		return raw
	}
	kept := make([]json.RawMessage, 0, len(items))
	for _, it := range items {
		var m map[string]any
		if json.Unmarshal(it, &m) == nil && canAccessETPMap(actor, m, "", owners) {
			kept = append(kept, it)
		}
	}
	wrapper["etps"], _ = json.Marshal(kept)
	domains["etp"], _ = json.Marshal(wrapper)
	out, err := json.Marshal(domains)
	if err != nil {
		return raw
	}
	return out
}

func filterDiffSummaryForActor(actor user.Actor, ds *DiffSummary, owners map[string]etpOwnerInfo) (hadHidden bool, hasVisible bool) {
	if ds == nil {
		return false, false
	}
	if actor.EffectiveLevel() == user.RootLevel {
		return false, len(ds.Items) > 0
	}
	kept := make([]DiffItem, 0, len(ds.Items))
	etpDD := DomainDiff{Added: []string{}, Modified: []string{}, Removed: []string{}}
	added, modified, removed := 0, 0, 0
	for _, item := range ds.Items {
		if item.Resource == "etp" {
			var m map[string]any
			if am, ok := item.After.(map[string]any); ok {
				m = am
			} else if bm, ok := item.Before.(map[string]any); ok {
				m = bm
			}
			if !canAccessETPMap(actor, m, item.ID, owners) {
				hadHidden = true
				continue
			}
			switch item.Action {
			case "added":
				etpDD.Added = append(etpDD.Added, item.ID)
			case "modified":
				etpDD.Modified = append(etpDD.Modified, item.ID)
			case "removed":
				etpDD.Removed = append(etpDD.Removed, item.ID)
			}
		}
		kept = append(kept, item)
		switch item.Action {
		case "added":
			added++
		case "modified":
			modified++
		case "removed":
			removed++
		}
	}
	if hadHidden {
		ds.Items = kept
		ds.Added = added
		ds.Modified = modified
		ds.Removed = removed
		ds.HasChanges = len(kept) > 0
		if ds.Domains != nil {
			ds.Domains["etp"] = etpDD
		}
	}
	ds.CurrentJSON = filterDomainsJSONETPs(actor, ds.CurrentJSON, owners)
	ds.ProposedJSON = filterDomainsJSONETPs(actor, ds.ProposedJSON, owners)
	return hadHidden, len(ds.Items) > 0
}

func filterPRForActor(actor user.Actor, pr ChangeRequest, owners map[string]etpOwnerInfo) (ChangeRequest, bool) {
	if actor.EffectiveLevel() == user.RootLevel {
		return pr, true
	}
	hadHiddenPayload := false
	hasVisiblePayload := false
	if pr.Kind == "draft_release" {
		var draft syncbranch.WorkingDraft
		if json.Unmarshal(pr.Payload, &draft) == nil {
			kept := make([]etp.ETP, 0, len(draft.ETPs))
			for _, e := range draft.ETPs {
				if etp.CanAccess(actor, e.OwnerID, e.OwnerLevel) {
					kept = append(kept, e)
				} else {
					hadHiddenPayload = true
				}
			}
			draft.ETPs = kept
			hasVisiblePayload = len(draft.Listeners)+len(draft.Upstreams)+len(draft.Containers)+len(draft.Routes)+len(draft.Plugins)+len(draft.TLS)+len(draft.ETPs) > 0
			if hadHiddenPayload {
				if b, err := json.Marshal(draft); err == nil {
					pr.Payload = secretbox.RedactJSON(b, secretbox.AllConfigSecretKeys())
				}
			}
		}
	} else {
		var req configops.ImportRequest
		if json.Unmarshal(pr.Payload, &req) == nil {
			filtered, hh, hv := filterImportRequestETPs(actor, req, owners)
			hadHiddenPayload, hasVisiblePayload = hh, hv
			if hh {
				if b, err := json.Marshal(filtered); err == nil {
					pr.Payload = secretbox.RedactJSON(b, secretbox.AllConfigSecretKeys())
				}
			}
		}
	}

	hadHiddenDiff := false
	hasVisibleDiff := false
	if len(pr.Diff) > 0 {
		var ds DiffSummary
		if json.Unmarshal(pr.Diff, &ds) == nil {
			hadHiddenDiff, hasVisibleDiff = filterDiffSummaryForActor(actor, &ds, owners)
			if hadHiddenDiff {
				if b, err := json.Marshal(ds); err == nil {
					pr.Diff = secretbox.RedactJSON(b, secretbox.AllConfigSecretKeys())
				}
			}
		}
	}

	if (hadHiddenPayload || hadHiddenDiff) && !hasVisiblePayload && !hasVisibleDiff {
		return ChangeRequest{}, false
	}
	return pr, true
}
