package auth

import "github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"

type secretBox = secretbox.Box

func newSecretBox(rawKey string) *secretBox {
	return secretbox.New(rawKey)
}
