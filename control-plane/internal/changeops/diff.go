package changeops

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
)

func computeDraftDiff(ctx context.Context, syncSvc *syncbranch.Service) (*DiffSummary, *syncbranch.CompiledBundle, error) {
	active, err := syncSvc.GetActiveRelease(ctx)
	if err != nil {
		return nil, nil, err
	}
	baseRev := uint64(0)
	var currentDomains map[string]json.RawMessage
	if active != nil {
		baseRev = active.Revision
		_ = json.Unmarshal(active.DomainsJSON, &currentDomains)
	}

	draft, err := syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		return nil, nil, err
	}
	compiled, err := syncbranch.Compile(draft, baseRev+1)
	if err != nil {
		return nil, nil, err
	}
	proposedJSON := secretbox.RedactJSON(compiled.DomainsJSON, secretbox.AllConfigSecretKeys())
	var proposedDomains map[string]json.RawMessage
	_ = json.Unmarshal(proposedJSON, &proposedDomains)

	diff := diffDomainMaps(baseRev, currentDomains, proposedDomains)
	if active != nil {
		diff.CurrentJSON = active.DomainsJSON
	} else {
		diff.CurrentJSON = json.RawMessage(`{}`)
	}
	diff.ProposedJSON = proposedJSON
	return &diff, compiled, nil
}

func computePayloadDiff(ctx context.Context, syncSvc *syncbranch.Service, mode string, payload json.RawMessage) (*DiffSummary, error) {
	payload = secretbox.RedactJSON(payload, secretbox.AllConfigSecretKeys())
	var parsed configops.ImportRequest
	if err := json.Unmarshal(payload, &parsed); err != nil {
		return nil, errx.Validation("invalid_payload", fmt.Sprintf("invalid declarative payload: %v", err))
	}
	active, err := syncSvc.GetActiveRelease(ctx)
	if err != nil {
		return nil, err
	}
	baseRev := uint64(0)
	var currentDomains map[string]json.RawMessage
	if active != nil {
		baseRev = active.Revision
		_ = json.Unmarshal(active.DomainsJSON, &currentDomains)
	}

	proposedDomains := map[string]json.RawMessage{}
	if mode != "replace" {
		for k, v := range currentDomains {
			proposedDomains[k] = v
		}
	}
	mergeRaw := func(domain, key string, items any, delIDs []string) {
		b, _ := json.Marshal(items)
		var arr []json.RawMessage
		_ = json.Unmarshal(b, &arr)
		if mode == "replace" {
			if len(arr) == 0 {
				proposedDomains[domain], _ = json.Marshal(map[string]any{key: []any{}})
			} else {
				proposedDomains[domain], _ = json.Marshal(map[string]any{key: arr})
			}
			return
		}
		if len(arr) == 0 && len(delIDs) == 0 {
			return
		}
		existing := indexDomainItems(proposedDomains[domain], key)
		for _, id := range delIDs {
			delete(existing, strings.TrimSpace(id))
		}
		for _, raw := range arr {
			var m struct {
				ID string `json:"id"`
			}
			_ = json.Unmarshal(raw, &m)
			if m.ID != "" {
				existing[m.ID] = raw
			}
		}
		merged := make([]json.RawMessage, 0, len(existing))
		keys := make([]string, 0, len(existing))
		for k := range existing {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			merged = append(merged, existing[k])
		}
		proposedDomains[domain], _ = json.Marshal(map[string]any{key: merged})
	}

	var delLsn, delUps, delCtr, delTLS, delETP, delPlg, delRt []string
	if parsed.Deletes != nil {
		delLsn = parsed.Deletes.Listeners
		delUps = parsed.Deletes.Upstreams
		delCtr = parsed.Deletes.Containers
		delTLS = parsed.Deletes.TLS
		delETP = parsed.Deletes.ETPs
		delPlg = parsed.Deletes.Plugins
		delRt = parsed.Deletes.Routes
	}
	mergeRaw("listeners", "listeners", parsed.Listeners, delLsn)
	mergeRaw("upstreams", "upstreams", parsed.Upstreams, delUps)
	mergeRaw("containers", "containers", parsed.Containers, delCtr)
	mergeRaw("tls", "tls", parsed.TLS, delTLS)
	mergeRaw("etp", "etps", parsed.ETPs, delETP)
	mergeRaw("plugins", "plugins", parsed.Plugins, delPlg)
	mergeRaw("routes", "routes", parsed.Routes, delRt)

	diff := diffDomainMaps(baseRev, currentDomains, proposedDomains)
	return &diff, nil
}

func diffDomainMaps(baseRev uint64, cur, prop map[string]json.RawMessage) DiffSummary {
	out := DiffSummary{
		BaseRevision: baseRev,
		Domains:      make(map[string]DomainDiff, 6),
		Items:        []DiffItem{},
	}
	domainOrder := []struct {
		domain   string
		arrayKey string
	}{
		{"listeners", "listeners"},
		{"upstreams", "upstreams"},
		{"containers", "containers"},
		{"routes", "routes"},
		{"plugins", "plugins"},
		{"etp", "etps"},
		{"tls", "tls"},
	}

	for _, entry := range domainOrder {
		curMap := indexDomainItems(cur[entry.domain], entry.arrayKey)
		propMap := indexDomainItems(prop[entry.domain], entry.arrayKey)
		dd := DomainDiff{Added: []string{}, Modified: []string{}, Removed: []string{}}

		propIDs := make([]string, 0, len(propMap))
		for id := range propMap {
			propIDs = append(propIDs, id)
		}
		sort.Strings(propIDs)

		for _, id := range propIDs {
			pBytes := propMap[id]
			cBytes, ok := curMap[id]
			if !ok {
				dd.Added = append(dd.Added, id)
				out.Added++
				out.HasChanges = true
				out.Items = append(out.Items, DiffItem{
					Resource: entry.domain,
					ID:       id,
					Action:   "added",
					After:    decodeAny(pBytes),
				})
			} else if !bytes.Equal(canonicalJSON(cBytes), canonicalJSON(pBytes)) {
				dd.Modified = append(dd.Modified, id)
				out.Modified++
				out.HasChanges = true
				out.Items = append(out.Items, DiffItem{
					Resource: entry.domain,
					ID:       id,
					Action:   "modified",
					Before:   decodeAny(cBytes),
					After:    decodeAny(pBytes),
				})
			}
		}

		curIDs := make([]string, 0, len(curMap))
		for id := range curMap {
			curIDs = append(curIDs, id)
		}
		sort.Strings(curIDs)

		for _, id := range curIDs {
			if _, ok := propMap[id]; !ok {
				dd.Removed = append(dd.Removed, id)
				out.Removed++
				out.HasChanges = true
				out.Items = append(out.Items, DiffItem{
					Resource: entry.domain,
					ID:       id,
					Action:   "removed",
					Before:   decodeAny(curMap[id]),
				})
			}
		}
		out.Domains[entry.domain] = dd
	}
	return out
}

func canonicalJSON(raw []byte) []byte {
	var v any
	if json.Unmarshal(raw, &v) != nil {
		return raw
	}
	b, err := json.Marshal(v)
	if err != nil {
		return raw
	}
	return b
}

func decodeAny(raw []byte) any {
	var v any
	if err := json.Unmarshal(raw, &v); err != nil {
		return string(raw)
	}
	return v
}

func indexDomainItems(raw json.RawMessage, arrayKey string) map[string][]byte {
	res := map[string][]byte{}
	if len(raw) == 0 {
		return res
	}
	var wrapper map[string]json.RawMessage
	if json.Unmarshal(raw, &wrapper) != nil {
		return res
	}
	var items []json.RawMessage
	if json.Unmarshal(wrapper[arrayKey], &items) != nil {
		return res
	}
	for i, item := range items {
		var meta struct {
			ID  string   `json:"id"`
			SNI []string `json:"sni"`
		}
		_ = json.Unmarshal(item, &meta)
		key := meta.ID
		if key == "" && len(meta.SNI) > 0 {
			key = strings.Join(meta.SNI, ",")
		}
		if key == "" {
			key = fmt.Sprintf("item-%d", i)
		}
		res[key] = item
	}
	return res
}
