package errx

import (
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"time"
)

func NewID(prefix string) string {
	var buf [6]byte
	_, _ = rand.Read(buf[:])
	return prefix + "_" + hex.EncodeToString(buf[:])
}

func NewUUIDv7() string {
	var u [16]byte
	ms := uint64(time.Now().UnixMilli())
	u[0] = byte(ms >> 40)
	u[1] = byte(ms >> 32)
	u[2] = byte(ms >> 24)
	u[3] = byte(ms >> 16)
	u[4] = byte(ms >> 8)
	u[5] = byte(ms)
	_, _ = rand.Read(u[6:])
	u[6] = (u[6] & 0x0f) | 0x70
	u[8] = (u[8] & 0x3f) | 0x80
	var out [36]byte
	hex.Encode(out[0:8], u[0:4])
	out[8] = '-'
	hex.Encode(out[9:13], u[4:6])
	out[13] = '-'
	hex.Encode(out[14:18], u[6:8])
	out[18] = '-'
	hex.Encode(out[19:23], u[8:10])
	out[23] = '-'
	hex.Encode(out[24:36], u[10:16])
	return string(out[:])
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
