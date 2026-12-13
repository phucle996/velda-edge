package secretbox

import (
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/klauspost/compress/zstd"
)

const (
	EdgeEncPrefix     = "edge:v1:"
	ETPEncPrefix      = "etp:v1:"
	ETPKeyPrefix      = "vek_"
	ETPSecretPrefix   = "ves_"
	edgeSealLabel     = "velda:edge-seal:v1"
	edgeAADPrefix     = "velda:edge-secret:v1:"
	etpBlobKeyLabel   = "velda:etp-blob-key:v1"
	etpBlobAADPrefix  = "velda:etp-blob:v1:"
	etpWrapNamePrefix = "etp:"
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

func IsETPSealed(stored string) bool {
	return strings.HasPrefix(stored, ETPEncPrefix)
}

func GenerateETPCredentials() (string, string, error) {
	var keyBytes [16]byte
	if _, err := rand.Read(keyBytes[:]); err != nil {
		return "", "", err
	}
	var secretBytes [32]byte
	if _, err := rand.Read(secretBytes[:]); err != nil {
		return "", "", err
	}
	return ETPKeyPrefix + hex.EncodeToString(keyBytes[:]),
		ETPSecretPrefix + base64.RawURLEncoding.EncodeToString(secretBytes[:]),
		nil
}

func (e *EdgeSealer) SealSecret(name, plain string) (string, error) {
	if plain == "" || IsEdgeSealed(plain) {
		return plain, nil
	}
	if !e.Enabled() {
		return "", errors.New("VELDA_EDGE_SEAL_KEY is required to seal secrets for edge sync")
	}
	nonce := make([]byte, e.aead.NonceSize())
	if _, err := rand.Read(nonce); err != nil {
		return "", err
	}
	aad := []byte(edgeAADPrefix + name)
	ct := e.aead.Seal(nonce, nonce, []byte(plain), aad)
	return EdgeEncPrefix + base64.RawURLEncoding.EncodeToString(ct), nil
}

func (e *EdgeSealer) OpenSecret(name, stored string) (string, error) {
	if !IsEdgeSealed(stored) {
		return stored, nil
	}
	if !e.Enabled() {
		return "", errors.New("VELDA_EDGE_SEAL_KEY is required to unseal edge secrets")
	}
	wire, err := base64.RawURLEncoding.DecodeString(strings.TrimPrefix(stored, EdgeEncPrefix))
	if err != nil {
		return "", err
	}
	ns := e.aead.NonceSize()
	if len(wire) < ns+e.aead.Overhead() {
		return "", errors.New("corrupted edge-sealed secret")
	}
	plain, err := e.aead.Open(nil, wire[:ns], wire[ns:], []byte(edgeAADPrefix+name))
	if err != nil {
		return "", err
	}
	return string(plain), nil
}

func (e *EdgeSealer) WrapETPSecret(etpID, connectionKey, connectionSecret string) (string, error) {
	if connectionSecret == "" {
		return "", errors.New("connection_secret is empty")
	}
	return e.SealSecret(etpWrapNamePrefix+etpID+":"+connectionKey, connectionSecret)
}

func (e *EdgeSealer) UnwrapETPSecret(etpID, connectionKey, wrapped string) (string, error) {
	return e.OpenSecret(etpWrapNamePrefix+etpID+":"+connectionKey, wrapped)
}

func SealETPBlob(etpID, connectionKey, connectionSecret string, plainJSON []byte) (string, error) {
	if strings.TrimSpace(connectionSecret) == "" {
		return "", errors.New("connection_secret is required to seal ETP blob")
	}
	enc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault))
	if err != nil {
		return "", err
	}
	compressed := enc.EncodeAll(plainJSON, nil)
	_ = enc.Close()

	subkey := deriveSubkey(connectionSecret, etpBlobKeyLabel)
	block, err := aes.NewCipher(subkey)
	if err != nil {
		return "", err
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return "", err
	}
	nonce := make([]byte, aead.NonceSize())
	if _, err := rand.Read(nonce); err != nil {
		return "", err
	}
	aad := []byte(etpBlobAADPrefix + etpID + ":" + connectionKey)
	ct := aead.Seal(nonce, nonce, compressed, aad)
	return ETPEncPrefix + base64.RawURLEncoding.EncodeToString(ct), nil
}

func UnsealETPBlob(etpID, connectionKey, connectionSecret, sealed string) ([]byte, error) {
	if !IsETPSealed(sealed) {
		return nil, errors.New("missing etp:v1: prefix")
	}
	wire, err := base64.RawURLEncoding.DecodeString(strings.TrimPrefix(sealed, ETPEncPrefix))
	if err != nil {
		return nil, err
	}
	subkey := deriveSubkey(connectionSecret, etpBlobKeyLabel)
	block, err := aes.NewCipher(subkey)
	if err != nil {
		return nil, err
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return nil, err
	}
	ns := aead.NonceSize()
	if len(wire) < ns+aead.Overhead() {
		return nil, errors.New("corrupted etp-sealed blob")
	}
	aad := []byte(etpBlobAADPrefix + etpID + ":" + connectionKey)
	compressed, err := aead.Open(nil, wire[:ns], wire[ns:], aad)
	if err != nil {
		return nil, err
	}
	dec, err := zstd.NewReader(nil)
	if err != nil {
		return nil, err
	}
	defer dec.Close()
	return dec.DecodeAll(compressed, nil)
}

func ComputeETPConnectSignature(connectionKey, connectionSecret, timestamp string) string {
	mac := hmac.New(sha256.New, []byte(connectionSecret))
	mac.Write([]byte(connectionKey))
	mac.Write([]byte(":"))
	mac.Write([]byte(timestamp))
	return hex.EncodeToString(mac.Sum(nil))
}

func VerifyETPConnectSignature(connectionKey, connectionSecret, timestamp, sigHex string) bool {
	expected := ComputeETPConnectSignature(connectionKey, connectionSecret, timestamp)
	gotBytes, err := hex.DecodeString(strings.TrimSpace(sigHex))
	if err != nil {
		return false
	}
	expBytes, err := hex.DecodeString(expected)
	if err != nil {
		return false
	}
	return hmac.Equal(gotBytes, expBytes)
}

func (e *EdgeSealer) SealContainerEnvJSON(raw json.RawMessage) (json.RawMessage, error) {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || bytes.Equal(trimmed, []byte("null")) {
		return raw, nil
	}
	var cfg map[string]any
	if err := json.Unmarshal(trimmed, &cfg); err != nil {
		return raw, nil
	}
	envRaw, ok := cfg["env"].(map[string]any)
	if !ok || len(envRaw) == 0 {
		return raw, nil
	}
	changed := false
	for k, v := range envRaw {
		s, ok := v.(string)
		if !ok || s == "" || IsEdgeSealed(s) {
			continue
		}
		enc, err := e.SealSecret(k, s)
		if err != nil {
			return nil, fmt.Errorf("seal container env %q: %w", k, err)
		}
		envRaw[k] = enc
		changed = true
	}
	if !changed {
		return raw, nil
	}
	cfg["env"] = envRaw
	out, err := json.Marshal(cfg)
	if err != nil {
		return nil, err
	}
	return json.RawMessage(out), nil
}
