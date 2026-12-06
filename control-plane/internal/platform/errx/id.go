package errx

import (
	"crypto/rand"
	"encoding/hex"
	"fmt"
)

func NewID(prefix string) string {
	var buf [6]byte
	_, _ = rand.Read(buf[:])
	return prefix + "_" + hex.EncodeToString(buf[:])
}

func ValidateSlugID(id string) error {
	if id == "" || len(id) > 64 {
		return Validation("invalid_id", "id must be 1..64 characters matching ^[a-z0-9][a-z0-9._-]{0,63}$")
	}
	if !isSlugStart(id[0]) {
		return Validation("invalid_id", fmt.Sprintf("id %q must start with lowercase letter or digit", id))
	}
	for i := 1; i < len(id); i++ {
		if !isSlugChar(id[i]) {
			return Validation("invalid_id", fmt.Sprintf("id %q contains invalid character %q", id, id[i]))
		}
	}
	return nil
}

func isSlugStart(b byte) bool {
	return (b >= 'a' && b <= 'z') || (b >= '0' && b <= '9')
}

func isSlugChar(b byte) bool {
	return isSlugStart(b) || b == '-' || b == '_' || b == '.'
}
