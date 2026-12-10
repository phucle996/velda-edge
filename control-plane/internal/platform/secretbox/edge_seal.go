package secretbox

import (
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
)

const (
	EdgeEncPrefix = "edge:v1:"
	edgeSealLabel = "velda:edge-seal:v1"
	edgeAADPrefix = "velda:edge-secret:v1:"
)

type EdgeSealer struct {
	aead cipher.AEAD
}

func NewEdgeSealer(rawKey string) *EdgeSealer {
	rawKey = strings.TrimSpace(rawKey)
	if rawKey == "" {
		return &EdgeSealer{}
	}
	subkey := deriveSubkey(rawKey, edgeSealLabel)
	block, err := aes.NewCipher(subkey)
	if err != nil {
		return &EdgeSealer{}
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return &EdgeSealer{}
	}
	return &EdgeSealer{aead: aead}
}

func (e *EdgeSealer) Enabled() bool {
	return e != nil && e.aead != nil
}

func IsEdgeSealed(stored string) bool {
	return strings.HasPrefix(stored, EdgeEncPrefix)
}

func (e *EdgeSealer) SealSecret(name, plain string) (string, error) {
	if plain == "" || IsEdgeSealed(plain) {
		return plain, nil
	}
	if !e.Enabled() {
		return "", errors.New("VELDA_EDGE_SEAL_KEY is required to seal container secrets for edge sync")
	}
	nonce := make([]byte, e.aead.NonceSize())
	if _, err := rand.Read(nonce); err != nil {
		return "", err
	}
	aad := []byte(edgeAADPrefix + name)
	ct := e.aead.Seal(nonce, nonce, []byte(plain), aad)
	return EdgeEncPrefix + base64.RawURLEncoding.EncodeToString(ct), nil
}

func (e *EdgeSealer) OpenSecret(name, sealed string) (string, error) {
	if !IsEdgeSealed(sealed) {
		return sealed, nil
	}
	if !e.Enabled() {
		return "", errors.New("VELDA_EDGE_SEAL_KEY is required to open edge-sealed secrets")
	}
	raw, err := base64.RawURLEncoding.DecodeString(strings.TrimPrefix(sealed, EdgeEncPrefix))
	if err != nil {
		return "", err
	}
	ns := e.aead.NonceSize()
	if len(raw) < ns+e.aead.Overhead() {
		return "", errors.New("corrupted edge-sealed secret")
	}
	aad := []byte(edgeAADPrefix + name)
	plain, err := e.aead.Open(nil, raw[:ns], raw[ns:], aad)
	if err != nil {
		return "", err
	}
	return string(plain), nil
}

func (e *EdgeSealer) SealContainerSecretsJSON(raw json.RawMessage) (json.RawMessage, error) {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || bytes.Equal(trimmed, []byte("null")) {
		return raw, nil
	}
	var cfg map[string]any
	if err := json.Unmarshal(trimmed, &cfg); err != nil {
		return raw, nil
	}
	secRaw, ok := cfg["secrets"].(map[string]any)
	if !ok || len(secRaw) == 0 {
		return raw, nil
	}
	changed := false
	for k, v := range secRaw {
		s, ok := v.(string)
		if !ok || s == "" || IsEdgeSealed(s) {
			continue
		}
		enc, err := e.SealSecret(k, s)
		if err != nil {
			return nil, fmt.Errorf("seal container secret %q: %w", k, err)
		}
		secRaw[k] = enc
		changed = true
	}
	if !changed {
		return raw, nil
	}
	cfg["secrets"] = secRaw
	out, err := json.Marshal(cfg)
	if err != nil {
		return nil, err
	}
	return json.RawMessage(out), nil
}
