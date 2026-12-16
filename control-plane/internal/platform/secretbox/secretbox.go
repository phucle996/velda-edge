package secretbox

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"strings"
)

const (
	encPrefix            = "enc:v1:"
	ETPKeyPrefix         = "vek_"
	ETPSecretPrefix      = "ves_"
	blobVersionV1   byte = 1
	blobDomainLabel      = "velda:blob-aead:v1"
	idxDomainLabel       = "velda:blind-index:v1"
)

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

type keyMaterial struct {
	aead     cipher.AEAD
	blobAEAD cipher.AEAD
	idxKey   []byte
}

type Box struct {
	aead     cipher.AEAD
	prev     []cipher.AEAD
	blobAEAD cipher.AEAD
	prevBlob []cipher.AEAD
	idxKey   []byte
	prevIdx  [][]byte
}

func deriveSubkey(rawKey, label string) []byte {
	mac := hmac.New(sha256.New, []byte(rawKey))
	mac.Write([]byte(label))
	return mac.Sum(nil)
}

func makeKeyMaterial(rawKey string) (keyMaterial, bool) {
	rawKey = strings.TrimSpace(rawKey)
	if rawKey == "" {
		return keyMaterial{}, false
	}
	legacyKey := sha256.Sum256([]byte(rawKey))
	defer clear(legacyKey[:])
	legacyBlock, err := aes.NewCipher(legacyKey[:])
	if err != nil {
		return keyMaterial{}, false
	}
	legacyAEAD, err := cipher.NewGCM(legacyBlock)
	if err != nil {
		return keyMaterial{}, false
	}
	blobKey := deriveSubkey(rawKey, blobDomainLabel)
	defer clear(blobKey)
	blobBlock, err := aes.NewCipher(blobKey)
	if err != nil {
		return keyMaterial{}, false
	}
	blobAEAD, err := cipher.NewGCM(blobBlock)
	if err != nil {
		return keyMaterial{}, false
	}
	return keyMaterial{
		aead:     legacyAEAD,
		blobAEAD: blobAEAD,
		idxKey:   deriveSubkey(rawKey, idxDomainLabel),
	}, true
}

func New(rawKey string) *Box {
	return NewWithFallbacks(rawKey, nil)
}

func NewWithFallbacks(primary string, fallbacks []string) *Box {
	b := &Box{}
	if km, ok := makeKeyMaterial(primary); ok {
		b.aead = km.aead
		b.blobAEAD = km.blobAEAD
		b.idxKey = km.idxKey
	}
	for _, k := range fallbacks {
		if km, ok := makeKeyMaterial(k); ok {
			b.prev = append(b.prev, km.aead)
			b.prevBlob = append(b.prevBlob, km.blobAEAD)
			b.prevIdx = append(b.prevIdx, km.idxKey)
		}
	}
	return b
}

func IsSealed(stored string) bool {
	return strings.HasPrefix(stored, encPrefix) || strings.HasPrefix(stored, VSealPrefix)
}

func (b *Box) Enabled() bool {
	return b != nil && b.aead != nil
}

func (b *Box) Seal(plain string) (string, error) {
	if plain == "" || !b.Enabled() || strings.HasPrefix(plain, encPrefix) || IsVSealed(plain) {
		return plain, nil
	}
	return b.sealFresh(plain)
}

func (b *Box) sealFresh(plain string) (string, error) {
	nonce := make([]byte, b.aead.NonceSize())
	if _, err := rand.Read(nonce); err != nil {
		return "", err
	}
	ct := b.aead.Seal(nonce, nonce, []byte(plain), nil)
	return encPrefix + base64.RawStdEncoding.EncodeToString(ct), nil
}

func (b *Box) ReSeal(stored string) (string, bool, error) {
	if stored == "" || !b.Enabled() || IsVSealed(stored) {
		return stored, false, nil
	}
	plain, err := b.Open(stored)
	if err != nil {
		return "", false, err
	}
	if strings.HasPrefix(stored, encPrefix) && b.canOpenPrimary(stored) {
		return stored, false, nil
	}
	sealed, err := b.sealFresh(plain)
	if err != nil {
		return "", false, err
	}
	return sealed, true, nil
}

func (b *Box) canOpenPrimary(stored string) bool {
	raw, err := base64.RawStdEncoding.DecodeString(strings.TrimPrefix(stored, encPrefix))
	if err != nil {
		return false
	}
	ns := b.aead.NonceSize()
	if len(raw) < ns {
		return false
	}
	_, err = b.aead.Open(nil, raw[:ns], raw[ns:], nil)
	return err == nil
}

func (b *Box) Open(stored string) (string, error) {
	if !strings.HasPrefix(stored, encPrefix) {
		return stored, nil
	}
	if !b.Enabled() && len(b.prev) == 0 {
		return "", errors.New("VELDA_CP_SECRET_KEY is required to decrypt stored secrets")
	}
	raw, err := base64.RawStdEncoding.DecodeString(strings.TrimPrefix(stored, encPrefix))
	if err != nil {
		return "", err
	}
	if b.aead != nil {
		ns := b.aead.NonceSize()
		if len(raw) < ns {
			return "", errors.New("corrupted encrypted secret")
		}
		if plain, err := b.aead.Open(nil, raw[:ns], raw[ns:], nil); err == nil {
			return string(plain), nil
		}
	}
	for _, fb := range b.prev {
		ns := fb.NonceSize()
		if len(raw) >= ns {
			if plain, err := fb.Open(nil, raw[:ns], raw[ns:], nil); err == nil {
				return string(plain), nil
			}
		}
	}
	return "", errors.New("failed to decrypt secret with configured master keys")
}

func (b *Box) SealBlob(plain, aad []byte) ([]byte, error) {
	if b == nil || b.blobAEAD == nil {
		return nil, errors.New("VELDA_CP_SECRET_KEY is required to seal blobs")
	}
	ns := b.blobAEAD.NonceSize()
	out := make([]byte, 1+ns, 1+ns+len(plain)+b.blobAEAD.Overhead())
	out[0] = blobVersionV1
	if _, err := rand.Read(out[1 : 1+ns]); err != nil {
		return nil, err
	}
	return b.blobAEAD.Seal(out, out[1:1+ns], plain, aad), nil
}

func (b *Box) OpenBlob(blob, aad []byte) ([]byte, error) {
	if b == nil || (b.blobAEAD == nil && len(b.prevBlob) == 0) {
		return nil, errors.New("VELDA_CP_SECRET_KEY is required to open sealed blobs")
	}
	if len(blob) < 2 || blob[0] != blobVersionV1 {
		return nil, errors.New("corrupted sealed blob")
	}
	if b.blobAEAD != nil {
		ns := b.blobAEAD.NonceSize()
		if len(blob) >= 1+ns {
			if plain, err := b.blobAEAD.Open(nil, blob[1:1+ns], blob[1+ns:], aad); err == nil {
				return plain, nil
			}
		}
	}
	for _, fb := range b.prevBlob {
		ns := fb.NonceSize()
		if len(blob) >= 1+ns {
			if plain, err := fb.Open(nil, blob[1:1+ns], blob[1+ns:], aad); err == nil {
				return plain, nil
			}
		}
	}
	return nil, errors.New("failed to authenticate or decrypt sealed blob")
}

func (b *Box) ReSealBlob(blob, aad []byte) ([]byte, bool, error) {
	if len(blob) == 0 || b == nil || b.blobAEAD == nil {
		return blob, false, nil
	}
	if len(blob) >= 1+b.blobAEAD.NonceSize() && blob[0] == blobVersionV1 {
		ns := b.blobAEAD.NonceSize()
		if _, err := b.blobAEAD.Open(nil, blob[1:1+ns], blob[1+ns:], aad); err == nil {
			return blob, false, nil
		}
	}
	plain, err := b.OpenBlob(blob, aad)
	if err != nil {
		return nil, false, err
	}
	next, err := b.SealBlob(plain, aad)
	if err != nil {
		return nil, false, err
	}
	return next, true, nil
}

func computeBlindIndex(key []byte, domain, value string) string {
	mac := hmac.New(sha256.New, key)
	mac.Write([]byte(domain))
	mac.Write([]byte{0})
	mac.Write([]byte(strings.ToLower(strings.TrimSpace(value))))
	return hex.EncodeToString(mac.Sum(nil))
}

func (b *Box) BlindIndex(domain, value string) string {
	if b == nil || len(b.idxKey) == 0 {
		return ""
	}
	return computeBlindIndex(b.idxKey, domain, value)
}

func (b *Box) BlindIndexes(domain, value string) []string {
	if b == nil {
		return nil
	}
	out := make([]string, 0, 1+len(b.prevIdx))
	if len(b.idxKey) > 0 {
		out = append(out, computeBlindIndex(b.idxKey, domain, value))
	}
	for _, pk := range b.prevIdx {
		out = append(out, computeBlindIndex(pk, domain, value))
	}
	return out
}
