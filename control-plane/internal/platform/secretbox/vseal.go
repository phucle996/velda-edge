package secretbox

import (
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"crypto/ecdh"
	"crypto/hkdf"
	"crypto/rand"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/klauspost/compress/zstd"
)

const (
	VSealPrefix      = "vseal:v1:"
	vsealVersionByte = byte(0x01)
	vsealKeyIDLen    = 8
	vsealX25519Len   = 32
	vsealNonceLen    = 12
	vsealGCMTagLen   = 16
	vsealHeaderLen   = 1 + vsealKeyIDLen + vsealX25519Len + vsealNonceLen
	vsealMinWireLen  = vsealHeaderLen + vsealGCMTagLen
	vsealHKDFInfo    = "velda:vseal:x25519-aes256gcm:v1"
)

func AADTLS(id string) string       { return "velda:v1:tls:" + id }
func AADUpstream(id string) string  { return "velda:v1:upstream:" + id }
func AADETP(id string) string       { return "velda:v1:etp:" + id }
func AADPlugin(id string) string    { return "velda:v1:plugin:" + id }
func AADContainer(id string) string   { return "velda:v1:container:" + id }
func AADLlmUpstream(id string) string { return "velda:v1:llm_upstream:" + id }

func IsVSealed(val string) bool {
	return strings.HasPrefix(val, VSealPrefix)
}

type DPSealer struct {
	pub   *ecdh.PublicKey
	raw   [vsealX25519Len]byte
	keyID [vsealKeyIDLen]byte
}

type DPUnsealer struct {
	priv  *ecdh.PrivateKey
	pub   [vsealX25519Len]byte
	keyID [vsealKeyIDLen]byte
}

func GenerateDPKeypairPEM() (publicPEM, privatePEM, keyIDHex string, err error) {
	priv, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		return "", "", "", err
	}
	pkcs8, err := x509.MarshalPKCS8PrivateKey(priv)
	if err != nil {
		return "", "", "", err
	}
	defer clear(pkcs8)
	spki, err := x509.MarshalPKIXPublicKey(priv.PublicKey())
	if err != nil {
		return "", "", "", err
	}
	sum := sha256.Sum256(priv.PublicKey().Bytes())
	pubBlock := pem.EncodeToMemory(&pem.Block{Type: "PUBLIC KEY", Bytes: spki})
	privBlock := pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: pkcs8})
	defer clear(privBlock)
	return string(pubBlock), string(privBlock), hex.EncodeToString(sum[:vsealKeyIDLen]), nil
}

func NewDPSealerFromPEM(pemText string) (*DPSealer, error) {
	block, _ := pem.Decode([]byte(strings.TrimSpace(pemText)))
	if block == nil || block.Type != "PUBLIC KEY" {
		return nil, errors.New("invalid X25519 PUBLIC KEY PEM")
	}
	parsed, err := x509.ParsePKIXPublicKey(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("parse X25519 public key: %w", err)
	}
	pub, ok := parsed.(*ecdh.PublicKey)
	if !ok || pub.Curve() != ecdh.X25519() {
		return nil, errors.New("public key is not X25519")
	}
	s := &DPSealer{pub: pub}
	copy(s.raw[:], pub.Bytes())
	sum := sha256.Sum256(s.raw[:])
	copy(s.keyID[:], sum[:vsealKeyIDLen])
	return s, nil
}

func NewDPSealerFromFile(path string) (*DPSealer, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	return NewDPSealerFromPEM(string(data))
}

func NewDPUnsealerFromPEM(pemText string) (*DPUnsealer, error) {
	block, _ := pem.Decode([]byte(strings.TrimSpace(pemText)))
	if block == nil || block.Type != "PRIVATE KEY" {
		return nil, errors.New("invalid X25519 PRIVATE KEY PEM")
	}
	parsed, err := x509.ParsePKCS8PrivateKey(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("parse X25519 private key: %w", err)
	}
	priv, ok := parsed.(*ecdh.PrivateKey)
	if !ok || priv.Curve() != ecdh.X25519() {
		return nil, errors.New("private key is not X25519")
	}
	u := &DPUnsealer{priv: priv}
	copy(u.pub[:], priv.PublicKey().Bytes())
	sum := sha256.Sum256(u.pub[:])
	copy(u.keyID[:], sum[:vsealKeyIDLen])
	return u, nil
}

func (s *DPSealer) Enabled() bool {
	return s != nil && s.pub != nil
}

func (s *DPSealer) KeyIDHex() string {
	if !s.Enabled() {
		return ""
	}
	return hex.EncodeToString(s.keyID[:])
}

func deriveVSealKey(shared, ephPub, recipientPub []byte) ([]byte, error) {
	salt := make([]byte, vsealX25519Len*2)
	copy(salt[:vsealX25519Len], ephPub)
	copy(salt[vsealX25519Len:], recipientPub)
	return hkdf.Key(sha256.New, shared, salt, vsealHKDFInfo, 32)
}

func (s *DPSealer) SealBytes(plain []byte, aad string) (string, error) {
	if !s.Enabled() {
		return "", errors.New("dp sealer is not configured")
	}
	ephPriv, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		return "", err
	}
	ephPub := ephPriv.PublicKey().Bytes()
	shared, err := ephPriv.ECDH(s.pub)
	if err != nil {
		return "", err
	}
	aeadKey, err := deriveVSealKey(shared, ephPub, s.raw[:])
	clear(shared)
	if err != nil {
		return "", err
	}
	defer clear(aeadKey)

	enc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault))
	if err != nil {
		return "", err
	}
	compressed := enc.EncodeAll(plain, make([]byte, 0, len(plain)))
	_ = enc.Close()
	defer clear(compressed)

	block, err := aes.NewCipher(aeadKey)
	if err != nil {
		return "", err
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return "", err
	}
	nonce := make([]byte, vsealNonceLen)
	if _, err := rand.Read(nonce); err != nil {
		return "", err
	}
	ct := aead.Seal(nil, nonce, compressed, []byte(aad))

	wire := make([]byte, 0, vsealHeaderLen+len(ct))
	wire = append(wire, vsealVersionByte)
	wire = append(wire, s.keyID[:]...)
	wire = append(wire, ephPub...)
	wire = append(wire, nonce...)
	wire = append(wire, ct...)
	return VSealPrefix + base64.RawURLEncoding.EncodeToString(wire), nil
}

func (s *DPSealer) SealString(val, existing, aad string) (string, error) {
	if val == "" {
		return "", nil
	}
	if val == Mask {
		return existing, nil
	}
	if IsVSealed(val) {
		return val, nil
	}
	if !s.Enabled() {
		return val, nil
	}
	return s.SealBytes([]byte(val), aad)
}

func (s *DPSealer) SealJSON(raw, existing json.RawMessage, keys map[string]bool, aad string) (json.RawMessage, error) {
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
	sealed, changed, err := s.sealNode(cur, prev, keys, aad)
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

func (s *DPSealer) sealNode(cur, prev any, keys map[string]bool, aad string) (any, bool, error) {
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
						str, ok := sv.(string)
						if !ok || str == "" {
							continue
						}
						if str == Mask {
							if prevChild != nil {
								if ps, ok := prevChild[sk].(string); ok && ps != "" {
									m[sk] = ps
									changed = true
								}
							}
							continue
						}
						if IsVSealed(str) || !s.Enabled() {
							continue
						}
						enc, err := s.SealBytes([]byte(str), aad)
						if err != nil {
							return nil, false, err
						}
						m[sk] = enc
						changed = true
					}
					continue
				}
				str, ok := v.(string)
				if !ok || str == "" {
					continue
				}
				if str == Mask {
					if ps, ok := pv.(string); ok && ps != "" {
						node[k] = ps
						changed = true
					}
					continue
				}
				if IsVSealed(str) || !s.Enabled() {
					continue
				}
				enc, err := s.SealBytes([]byte(str), aad)
				if err != nil {
					return nil, false, err
				}
				node[k] = enc
				changed = true
				continue
			}
			next, subChanged, err := s.sealNode(v, pv, keys, aad)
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
			next, subChanged, err := s.sealNode(item, pv, keys, aad)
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

func (u *DPUnsealer) UnsealBytes(envelope, aad string) ([]byte, error) {
	if !strings.HasPrefix(envelope, VSealPrefix) {
		return nil, errors.New("missing vseal:v1: prefix")
	}
	wire, err := base64.RawURLEncoding.DecodeString(strings.TrimPrefix(envelope, VSealPrefix))
	if err != nil || len(wire) < vsealMinWireLen || wire[0] != vsealVersionByte {
		return nil, errors.New("corrupted vseal:v1 envelope")
	}
	if !bytes.Equal(wire[1:1+vsealKeyIDLen], u.keyID[:]) {
		return nil, errors.New("vseal recipient key_id mismatch")
	}
	ephPubRaw := wire[1+vsealKeyIDLen : 1+vsealKeyIDLen+vsealX25519Len]
	nonce := wire[1+vsealKeyIDLen+vsealX25519Len : vsealHeaderLen]
	ct := wire[vsealHeaderLen:]

	ephPub, err := ecdh.X25519().NewPublicKey(ephPubRaw)
	if err != nil {
		return nil, err
	}
	shared, err := u.priv.ECDH(ephPub)
	if err != nil {
		return nil, err
	}
	aeadKey, err := deriveVSealKey(shared, ephPubRaw, u.pub[:])
	clear(shared)
	if err != nil {
		return nil, err
	}
	defer clear(aeadKey)

	block, err := aes.NewCipher(aeadKey)
	if err != nil {
		return nil, err
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return nil, err
	}
	compressed, err := aead.Open(nil, nonce, ct, []byte(aad))
	if err != nil {
		return nil, err
	}
	defer clear(compressed)
	dec, err := zstd.NewReader(nil, zstd.WithDecoderMaxMemory(16*1024*1024))
	if err != nil {
		return nil, err
	}
	defer dec.Close()
	return dec.DecodeAll(compressed, nil)
}

func LoadLocalKeyFromFile(path string) (string, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return "", err
	}
	key := strings.TrimSpace(string(data))
	if key == "" {
		return "", errors.New("local key file is empty")
	}
	return key, nil
}

func SealDPString(dp *DPSealer, fallback *Box, val, existing, aad string) (string, error) {
	if dp != nil && dp.Enabled() {
		return dp.SealString(val, existing, aad)
	}
	if fallback != nil {
		return fallback.SealString(val, existing)
	}
	if val == Mask {
		return existing, nil
	}
	return val, nil
}

func SealDPJSON(dp *DPSealer, fallback *Box, raw, existing json.RawMessage, keys map[string]bool, aad string) (json.RawMessage, error) {
	if dp != nil && dp.Enabled() {
		return dp.SealJSON(raw, existing, keys, aad)
	}
	if fallback != nil {
		return fallback.SealJSON(raw, existing, keys)
	}
	return raw, nil
}

func MigrateStringToDP(dp *DPSealer, legacy *Box, stored, aad string) (string, error) {
	if stored == "" || IsVSealed(stored) {
		return stored, nil
	}
	plain := stored
	if IsSealed(stored) && legacy != nil {
		opened, err := legacy.Open(stored)
		if err != nil {
			return "", err
		}
		plain = opened
	}
	if dp != nil && dp.Enabled() {
		return dp.SealBytes([]byte(plain), aad)
	}
	return plain, nil
}

func MigrateJSONToDP(dp *DPSealer, legacy *Box, raw json.RawMessage, keys map[string]bool, aad string) (json.RawMessage, error) {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || bytes.Equal(trimmed, []byte("null")) || len(keys) == 0 {
		return raw, nil
	}
	cur := raw
	if legacy != nil && bytes.Contains(cur, []byte(encPrefix)) {
		opened, err := legacy.OpenJSON(cur)
		if err != nil {
			return nil, err
		}
		cur = opened
	}
	if dp != nil && dp.Enabled() {
		return dp.SealJSON(cur, nil, keys, aad)
	}
	return cur, nil
}
