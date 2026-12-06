package auth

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

type secretBox struct {
	aead cipher.AEAD
}

func newSecretBox(rawKey string) *secretBox {
	rawKey = strings.TrimSpace(rawKey)
	if rawKey == "" {
		return &secretBox{}
	}
	key := sha256.Sum256([]byte(rawKey))
	block, err := aes.NewCipher(key[:])
	if err != nil {
		return &secretBox{}
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return &secretBox{}
	}
	return &secretBox{aead: aead}
}

func (b *secretBox) enabled() bool {
	return b != nil && b.aead != nil
}

func (b *secretBox) seal(plain string) (string, error) {
	if plain == "" || !b.enabled() {
		return plain, nil
	}
	nonce := make([]byte, b.aead.NonceSize())
	if _, err := rand.Read(nonce); err != nil {
		return "", err
	}
	ct := b.aead.Seal(nonce, nonce, []byte(plain), nil)
	return encPrefix + base64.RawStdEncoding.EncodeToString(ct), nil
}

func (b *secretBox) open(stored string) (string, error) {
	if !strings.HasPrefix(stored, encPrefix) {
		return stored, nil
	}
	if !b.enabled() {
		return "", errors.New("VELDA_CP_SECRET_KEY is required to decrypt stored secrets")
	}
	raw, err := base64.RawStdEncoding.DecodeString(strings.TrimPrefix(stored, encPrefix))
	if err != nil {
		return "", err
	}
	ns := b.aead.NonceSize()
	if len(raw) < ns {
		return "", errors.New("corrupted encrypted secret")
	}
	plain, err := b.aead.Open(nil, raw[:ns], raw[ns:], nil)
	if err != nil {
		return "", err
	}
	return string(plain), nil
}
