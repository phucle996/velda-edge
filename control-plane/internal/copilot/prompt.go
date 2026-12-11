package copilot

import (
	"encoding/json"
	"fmt"
	"regexp"
	"strings"

	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
)

var (
	fencedBlockRe      = regexp.MustCompile("(?s)```(?:velda-config|json)?\\s*\\n(\\{.*?\\})\\s*```")
	staticSystemPrompt = buildStaticSystemPrompt()
)

func buildStaticSystemPrompt() string {
	var sb strings.Builder
	sb.WriteString(`You are Velda Edge Copilot, a systems engineer assisting operators with Velda Edge Control Plane.
Reply concisely in the same language the user writes in (Vietnamese or English).

OUTPUT CONTRACT:
1. When proposing configuration changes, include ONE fenced JSON block tagged ` + "```velda-config" + ` matching ImportRequest:
   { "mode": "merge", "listeners": [...], "upstreams": [...], "tls": [...], "etp": [...], "plugins": [...], "routes": [...] }
   Only include domains you are creating or modifying. Never invent unknown fields.
2. TOKEN-EFFICIENT HARNESS LOOKUP:
   Do NOT guess fields for any domain, plugin, ETP, or existing draft resource whose full spec is NOT in "PRELOADED SPECS" inside the latest user turn context.
   Instead, reply ONLY with a fenced ` + "```velda-lookup" + ` JSON block listing the exact IDs you need from the Table of Contents:
   ` + "```velda-lookup" + `
   {"docs": ["domain:upstream", "plugin:jwt_auth", "etp:redis"], "draft": ["routes/api-route"]}
   ` + "```" + `
   The harness will immediately return those exact specs & examples, and then you produce the final answer.
3. Never fabricate real TLS private keys; use clear placeholder PEM markers.

`)
	sb.WriteString(buildHarnessTOC())
	return sb.String()
}

func buildTurnContextSuffix(draft *syncbranch.WorkingDraft, currentPath string, initialDocIDs []string) (string, map[string]bool) {
	var sb strings.Builder
	if p := strings.TrimSpace(currentPath); p != "" {
		fmt.Fprintf(&sb, "USER CONSOLE PAGE: %s\n", p)
	}
	if draft != nil {
		sb.WriteString(summarizeDraftInventory(draft))
	}

	loaded := make(map[string]bool, len(initialDocIDs))
	if len(initialDocIDs) > 0 {
		sb.WriteString("\nPRELOADED SPECS & EXAMPLES:\n")
		for _, id := range initialDocIDs {
			if body, ok := resolveDoc(id); ok {
				loaded[id] = true
				sb.WriteString(body)
				sb.WriteString("\n\n")
			}
		}
	}

	if sb.Len() == 0 {
		return "", loaded
	}
	return "\n\n<velda-turn-context>\n" + strings.TrimSpace(sb.String()) + "\n</velda-turn-context>", loaded
}

func extractConfigBundle(reply string) json.RawMessage {
	matches := fencedBlockRe.FindAllStringSubmatch(reply, -1)
	for i := len(matches) - 1; i >= 0; i-- {
		candidate := strings.TrimSpace(matches[i][1])
		var obj map[string]any
		if json.Unmarshal([]byte(candidate), &obj) != nil || obj == nil {
			continue
		}
		if hasAnyDomainKey(obj) {
			if _, hasMode := obj["mode"]; !hasMode {
				obj["mode"] = "merge"
			}
			if normalized, err := json.MarshalIndent(obj, "", "  "); err == nil {
				return json.RawMessage(normalized)
			}
			return json.RawMessage(candidate)
		}
	}
	return nil
}

func hasAnyDomainKey(obj map[string]any) bool {
	for _, k := range []string{"listeners", "upstreams", "tls", "etp", "plugins", "routes"} {
		if _, ok := obj[k]; ok {
			return true
		}
	}
	return false
}
