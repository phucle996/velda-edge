package secretbox

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"errors"
	"strings"
)

const encPrefix = "enc:v1:"

type Box struct {
	aead cipher.AEAD
	prev []cipher.AEAD
}

func makeAEAD(rawKey string) cipher.AEAD {
	rawKey = strings.TrimSpace(rawKey)
	if rawKey == "" {
		return nil
	}
	key := sha256.Sum256([]byte(rawKey))
	block, err := aes.NewCipher(key[:])
	if err != nil {
		return nil
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return nil
	}
	return aead
}

func New(rawKey string) *Box {
	return &Box{aead: makeAEAD(rawKey)}
}

func NewWithFallbacks(primary string, fallbacks []string) *Box {
	b := &Box{aead: makeAEAD(primary)}
	for _, k := range fallbacks {
		if a := makeAEAD(k); a != nil {
			b.prev = append(b.prev, a)
		}
	}
	return b
}

func (b *Box) Enabled() bool {
	return b != nil && b.aead != nil
}

func (b *Box) Seal(plain string) (string, error) {
	if plain == "" || !b.Enabled() || strings.HasPrefix(plain, encPrefix) {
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
	if stored == "" || !b.Enabled() {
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
