package configops

import (
	"encoding/json"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type etpOwnerInfo struct {
	ownerID    string
	ownerLevel int
}

func buildETPOwnerMap(etps []etp.ETP) map[string]etpOwnerInfo {
	out := make(map[string]etpOwnerInfo, len(etps))
	for _, e := range etps {
		out[e.ID] = etpOwnerInfo{ownerID: e.OwnerID, ownerLevel: e.OwnerLevel}
	}
	return out
}

func canAccessETPOwner(actor user.Actor, id, ownerID string, ownerLevel *int, owners map[string]etpOwnerInfo) bool {
	if actor.EffectiveLevel() == user.RootLevel {
		return true
	}
	if info, ok := owners[strings.TrimSpace(id)]; ok {
		return etp.CanAccess(actor, info.ownerID, info.ownerLevel)
	}
	if ownerLevel == nil {
		return false
	}
	return etp.CanAccess(actor, strings.TrimSpace(ownerID), *ownerLevel)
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

func filterImportRequestETPs(actor user.Actor, req ImportRequest, owners map[string]etpOwnerInfo) (ImportRequest, bool, bool) {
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

func summarizeImportRequest(req ImportRequest) string {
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

func filterExportCommitsForActor(actor user.Actor, commits []ExportCommit, owners map[string]etpOwnerInfo) []ExportCommit {
	if actor.EffectiveLevel() == user.RootLevel {
		return commits
	}
	out := make([]ExportCommit, 0, len(commits))
	for _, c := range commits {
		var req ImportRequest
		if json.Unmarshal(c.Payload, &req) != nil {
			out = append(out, c)
			continue
		}
		filtered, hadHidden, hasVisible := filterImportRequestETPs(actor, req, owners)
		if hadHidden {
			if !hasVisible {
				continue
			}
			if b, err := json.Marshal(filtered); err == nil {
				c.Payload = secretbox.RedactJSON(b, secretbox.AllConfigSecretKeys())
			}
			c.Summary = summarizeImportRequest(filtered)
		}
		out = append(out, c)
	}
	return out
}

func filterExportPRDiff(actor user.Actor, raw json.RawMessage, owners map[string]etpOwnerInfo) (json.RawMessage, bool, bool) {
	if len(raw) == 0 {
		return raw, false, false
	}
	var ds map[string]json.RawMessage
	if json.Unmarshal(raw, &ds) != nil {
		return raw, false, true
	}
	hadHidden := false
	visibleItems := 0
	if itemsRaw, ok := ds["items"]; ok {
		var items []map[string]any
		if json.Unmarshal(itemsRaw, &items) == nil {
			kept := make([]map[string]any, 0, len(items))
			etpAdded, etpMod, etpRem := []string{}, []string{}, []string{}
			added, modified, removed := 0, 0, 0
			for _, it := range items {
				res, _ := it["resource"].(string)
				id, _ := it["id"].(string)
				act, _ := it["action"].(string)
				if res == "etp" {
					var m map[string]any
					if am, ok := it["after"].(map[string]any); ok {
						m = am
					} else if bm, ok := it["before"].(map[string]any); ok {
						m = bm
					}
					if !canAccessETPMap(actor, m, id, owners) {
						hadHidden = true
						continue
					}
					switch act {
					case "added":
						etpAdded = append(etpAdded, id)
					case "modified":
						etpMod = append(etpMod, id)
					case "removed":
						etpRem = append(etpRem, id)
					}
				}
				kept = append(kept, it)
				switch act {
				case "added":
					added++
				case "modified":
					modified++
				case "removed":
					removed++
				}
			}
			visibleItems = len(kept)
			if hadHidden {
				ds["items"], _ = json.Marshal(kept)
				ds["added"], _ = json.Marshal(added)
				ds["modified"], _ = json.Marshal(modified)
				ds["removed"], _ = json.Marshal(removed)
				ds["has_changes"], _ = json.Marshal(len(kept) > 0)
				if domRaw, ok := ds["domains"]; ok {
					var doms map[string]any
					if json.Unmarshal(domRaw, &doms) == nil {
						doms["etp"] = map[string]any{"added": etpAdded, "modified": etpMod, "removed": etpRem}
						ds["domains"], _ = json.Marshal(doms)
					}
				}
			}
		}
	}
	if curRaw, ok := ds["current_domains_json"]; ok {
		ds["current_domains_json"] = filterDomainsJSONETPs(actor, curRaw, owners)
	}
	if propRaw, ok := ds["proposed_domains_json"]; ok {
		ds["proposed_domains_json"] = filterDomainsJSONETPs(actor, propRaw, owners)
	}
	out, err := json.Marshal(ds)
	if err != nil {
		return raw, hadHidden, visibleItems > 0
	}
	return secretbox.RedactJSON(out, secretbox.AllConfigSecretKeys()), hadHidden, visibleItems > 0
}

func filterExportPRsForActor(actor user.Actor, prs []ExportPR, owners map[string]etpOwnerInfo) []ExportPR {
	if actor.EffectiveLevel() == user.RootLevel {
		return prs
	}
	out := make([]ExportPR, 0, len(prs))
	for _, pr := range prs {
		hadHiddenPayload := false
		hasVisiblePayload := false
		if pr.Kind == "draft_release" {
			var draft syncbranch.WorkingDraft
			if json.Unmarshal(pr.Payload, &draft) == nil {
				kept := make([]etp.ETP, 0, len(draft.ETPs))
				for _, e := range draft.ETPs {
					if canAccessETPOwner(actor, e.ID, e.OwnerID, &e.OwnerLevel, owners) {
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
			var req ImportRequest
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
			pr.Diff, hadHiddenDiff, hasVisibleDiff = filterExportPRDiff(actor, pr.Diff, owners)
		}
		if (hadHiddenPayload || hadHiddenDiff) && !hasVisiblePayload && !hasVisibleDiff {
			continue
		}
		out = append(out, pr)
	}
	return out
}
