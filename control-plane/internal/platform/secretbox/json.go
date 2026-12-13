package secretbox

import (
	"bytes"
	"encoding/json"
	"strings"
)

const Mask = "••••••••"

var ETPSecretKeys = map[string]bool{
	"password":            true,
	"token":               true,
	"bearer_token":        true,
	"secret_access_key":   true,
	"private_key_pem":     true,
	"secret_id":           true,
	"client_secret":       true,
	"api_key":             true,
	"sasl_password":       true,
	"auth_token":          true,
	"basic_auth_password": true,
	"authorization":       true,
	"x-api-key":           true,
	"client_key_pem":      true,
	"hmac_secret":         true,
	"session_token":       true,
}

var TLSSecretKeys = map[string]bool{
	"client_key_pem": true,
	"key_pem":        true,
}

var ObsSecretKeys = map[string]bool{
	"token":          true,
	"password":       true,
	"api_key":        true,
	"client_key_pem": true,
}

var ContainerSecretKeys = map[string]bool{
	"env": true,
}

func PluginSecretKeys(kind string) map[string]bool {
	switch strings.ToLower(strings.TrimSpace(kind)) {
	case "jwt_auth", "hmac_auth":
		return map[string]bool{"secret_key": true}
	case "oauth2_introspection":
		return map[string]bool{"client_secret": true}
	case "api_key_auth":
		return map[string]bool{"key": true}
	case "metrics_exporter":
		return map[string]bool{"token": true, "password": true}
	case "custom_script":
		return map[string]bool{"env": true}
	default:
		return nil
	}
}

func AllConfigSecretKeys() map[string]bool {
	out := make(map[string]bool, len(ETPSecretKeys)+len(TLSSecretKeys)+6)
	for k := range ETPSecretKeys {
		out[k] = true
	}
	for k := range TLSSecretKeys {
		out[k] = true
	}
	out["secret_key"] = true
	out["env"] = true
	return out
}

func (b *Box) SealString(val, existing string) (string, error) {
	if val == "" {
		return "", nil
	}
	if val == Mask {
		return existing, nil
	}
	if b == nil {
		return val, nil
	}
	return b.Seal(val)
}

func (b *Box) SealJSON(raw, existing json.RawMessage, keys map[string]bool) (json.RawMessage, error) {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || bytes.Equal(trimmed, []byte("null")) || len(keys) == 0 {
		return raw, nil
	}
	var cur any
	if err := json.Unmarshal(trimmed, &cur); err != nil {
		return raw, nil
	}
	var prev any
	if prevTrimmed := bytes.TrimSpace(existing); len(prevTrimmed) > 0 && !bytes.Equal(prevTrimmed, []byte("null")) {
		_ = json.Unmarshal(prevTrimmed, &prev)
	}
	sealed, changed, err := b.sealNode(cur, prev, keys)
	if err != nil {
		return nil, err
	}
	if !changed {
		return raw, nil
	}
	out, err := json.Marshal(sealed)
	if err != nil {
		return nil, err
	}
	return json.RawMessage(out), nil
}

func (b *Box) sealNode(cur, prev any, keys map[string]bool) (any, bool, error) {
	switch node := cur.(type) {
	case map[string]any:
		prevMap, _ := prev.(map[string]any)
		changed := false
		for k, v := range node {
			lk := strings.ToLower(strings.TrimSpace(k))
			var pv any
			if prevMap != nil {
				pv = prevMap[k]
			}
			if keys[lk] {
				if m, ok := v.(map[string]any); ok {
					prevChild, _ := pv.(map[string]any)
					for sk, sv := range m {
						s, ok := sv.(string)
						if !ok || s == "" {
							continue
						}
						if s == Mask {
							if prevChild != nil {
								if ps, ok := prevChild[sk].(string); ok && ps != "" {
									m[sk] = ps
									changed = true
								}
							}
							continue
						}
						if b != nil {
							enc, err := b.Seal(s)
							if err != nil {
								return nil, false, err
							}
							if enc != s {
								m[sk] = enc
								changed = true
							}
						}
					}
					continue
				}
				s, ok := v.(string)
				if !ok || s == "" {
					continue
				}
				if s == Mask {
					if ps, ok := pv.(string); ok && ps != "" {
						node[k] = ps
						changed = true
					}
					continue
				}
				if b != nil {
					enc, err := b.Seal(s)
					if err != nil {
						return nil, false, err
					}
					if enc != s {
						node[k] = enc
						changed = true
					}
				}
				continue
			}
			next, subChanged, err := b.sealNode(v, pv, keys)
			if err != nil {
				return nil, false, err
			}
			if subChanged {
				node[k] = next
				changed = true
			}
		}
		return node, changed, nil
	case []any:
		prevArr, _ := prev.([]any)
		changed := false
		for i, item := range node {
			var pv any
			if i < len(prevArr) {
				pv = prevArr[i]
			}
			next, subChanged, err := b.sealNode(item, pv, keys)
			if err != nil {
				return nil, false, err
			}
			if subChanged {
				node[i] = next
				changed = true
			}
		}
		return node, changed, nil
	default:
		return cur, false, nil
	}
}

func (b *Box) OpenJSON(raw json.RawMessage) (json.RawMessage, error) {
	if b == nil || len(raw) == 0 || !bytes.Contains(raw, []byte(encPrefix)) {
		return raw, nil
	}
	var cur any
	if err := json.Unmarshal(raw, &cur); err != nil {
		return raw, nil
	}
	opened, changed, err := b.openNode(cur)
	if err != nil {
		return nil, err
	}
	if !changed {
		return raw, nil
	}
	out, err := json.Marshal(opened)
	if err != nil {
		return nil, err
	}
	return json.RawMessage(out), nil
}

func (b *Box) openNode(cur any) (any, bool, error) {
	switch node := cur.(type) {
	case string:
		if !strings.HasPrefix(node, encPrefix) {
			return node, false, nil
		}
		plain, err := b.Open(node)
		if err != nil {
			return nil, false, err
		}
		return plain, plain != node, nil
	case map[string]any:
		changed := false
		for k, v := range node {
			next, subChanged, err := b.openNode(v)
			if err != nil {
				return nil, false, err
			}
			if subChanged {
				node[k] = next
				changed = true
			}
		}
		return node, changed, nil
	case []any:
		changed := false
		for i, item := range node {
			next, subChanged, err := b.openNode(item)
			if err != nil {
				return nil, false, err
			}
			if subChanged {
				node[i] = next
				changed = true
			}
		}
		return node, changed, nil
	default:
		return cur, false, nil
	}
}

func RedactJSON(raw json.RawMessage, keys map[string]bool) json.RawMessage {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || bytes.Equal(trimmed, []byte("null")) {
		return raw
	}
	var cur any
	if err := json.Unmarshal(trimmed, &cur); err != nil {
		return raw
	}
	redacted, changed := redactNode(cur, keys)
	if !changed {
		return raw
	}
	out, err := json.Marshal(redacted)
	if err != nil {
		return raw
	}
	return json.RawMessage(out)
}

func redactNode(cur any, keys map[string]bool) (any, bool) {
	switch node := cur.(type) {
	case string:
		if strings.HasPrefix(node, encPrefix) || strings.HasPrefix(node, EdgeEncPrefix) || strings.HasPrefix(node, VSealPrefix) {
			return Mask, true
		}
		return node, false
	case map[string]any:
		changed := false
		var pluginKindKeys map[string]bool
		if kindStr, ok := node["kind"].(string); ok && kindStr != "" {
			if extra := PluginSecretKeys(kindStr); len(extra) > 0 {
				pluginKindKeys = make(map[string]bool, len(keys)+len(extra))
				for k, v := range keys {
					pluginKindKeys[k] = v
				}
				for k, v := range extra {
					pluginKindKeys[k] = v
				}
			}
		}
		for k, v := range node {
			lk := strings.ToLower(strings.TrimSpace(k))
			if keys[lk] {
				if m, ok := v.(map[string]any); ok {
					for sk, sv := range m {
						if s, ok := sv.(string); ok && s != "" && s != Mask {
							m[sk] = Mask
							changed = true
						}
					}
					continue
				}
				if s, ok := v.(string); ok && s != "" {
					if s != Mask {
						node[k] = Mask
						changed = true
					}
					continue
				}
			}
			childKeys := keys
			if lk == "config" && pluginKindKeys != nil {
				childKeys = pluginKindKeys
			}
			next, subChanged := redactNode(v, childKeys)
			if subChanged {
				node[k] = next
				changed = true
			}
		}
		return node, changed
	case []any:
		changed := false
		for i, item := range node {
			next, subChanged := redactNode(item, keys)
			if subChanged {
				node[i] = next
				changed = true
			}
		}
		return node, changed
	default:
		return cur, false
	}
}

func (b *Box) ReSealJSON(raw json.RawMessage, keys map[string]bool) (json.RawMessage, bool, error) {
	trimmed := bytes.TrimSpace(raw)
	if !b.Enabled() || len(trimmed) == 0 || bytes.Equal(trimmed, []byte("null")) || len(keys) == 0 {
		return raw, false, nil
	}
	var cur any
	if err := json.Unmarshal(trimmed, &cur); err != nil {
		return raw, false, nil
	}
	next, changed, err := b.reSealNode(cur, keys)
	if err != nil || !changed {
		return raw, false, err
	}
	out, err := json.Marshal(next)
	if err != nil {
		return nil, false, err
	}
	return json.RawMessage(out), true, nil
}

func (b *Box) reSealNode(cur any, keys map[string]bool) (any, bool, error) {
	switch node := cur.(type) {
	case map[string]any:
		changed := false
		for k, v := range node {
			lk := strings.ToLower(strings.TrimSpace(k))
			if keys[lk] {
				if m, ok := v.(map[string]any); ok {
					for sk, sv := range m {
						if s, ok := sv.(string); ok && s != "" {
							next, c, err := b.ReSeal(s)
							if err != nil {
								return nil, false, err
							}
							if c {
								m[sk] = next
								changed = true
							}
						}
					}
					continue
				}
				if s, ok := v.(string); ok && s != "" {
					next, c, err := b.ReSeal(s)
					if err != nil {
						return nil, false, err
					}
					if c {
						node[k] = next
						changed = true
					}
					continue
				}
			}
			next, c, err := b.reSealNode(v, keys)
			if err != nil {
				return nil, false, err
			}
			if c {
				node[k] = next
				changed = true
			}
		}
		return node, changed, nil
	case []any:
		changed := false
		for i, item := range node {
			next, c, err := b.reSealNode(item, keys)
			if err != nil {
				return nil, false, err
			}
			if c {
				node[i] = next
				changed = true
			}
		}
		return node, changed, nil
	default:
		return cur, false, nil
	}
}
