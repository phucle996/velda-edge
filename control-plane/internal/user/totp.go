package user

import (
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha1"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base32"
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"net/url"
	"strings"
	"sync"
	"time"
)

const (
	totpDigits          = 6
	totpPeriod          = 30
	maxTOTPReplayStates = 16384
)

var (
	totpReplayMu   sync.Mutex
	totpReplayLast = map[[32]byte]uint64{}
)

func GenerateTOTPSecret() (string, error) {
	var raw [20]byte
	if _, err := rand.Read(raw[:]); err != nil {
		return "", err
	}
	return base32.StdEncoding.WithPadding(base32.NoPadding).EncodeToString(raw[:]), nil
}

func BuildOTPAuthURI(issuer, account, secret string) string {
	label := url.PathEscape(issuer) + ":" + url.PathEscape(account)
	q := url.Values{}
	q.Set("secret", secret)
	q.Set("issuer", issuer)
	q.Set("algorithm", "SHA1")
	q.Set("digits", "6")
	q.Set("period", "30")
	return "otpauth://totp/" + label + "?" + q.Encode()
}

func computeTOTP(secret string, counter uint64) (string, error) {
	clean := strings.ToUpper(strings.ReplaceAll(strings.TrimSpace(secret), " ", ""))
	key, err := base32.StdEncoding.WithPadding(base32.NoPadding).DecodeString(clean)
	if err != nil {
		return "", err
	}
	var msg [8]byte
	binary.BigEndian.PutUint64(msg[:], counter)
	mac := hmac.New(sha1.New, key)
	_, _ = mac.Write(msg[:])
	sum := mac.Sum(nil)
	offset := sum[len(sum)-1] & 0x0f
	code := (binary.BigEndian.Uint32(sum[offset:offset+4]) & 0x7fffffff) % 1_000_000
	return fmt.Sprintf("%06d", code), nil
}

func VerifyTOTPCode(secret, candidate string, now time.Time) bool {
	code := strings.ReplaceAll(strings.TrimSpace(candidate), " ", "")
	if len(code) != totpDigits {
		return false
	}
	step := uint64(now.UTC().Unix() / totpPeriod)
	secretHash := sha256.Sum256([]byte(strings.ToUpper(strings.ReplaceAll(strings.TrimSpace(secret), " ", ""))))
	for delta := int64(-1); delta <= 1; delta++ {
		c := uint64(int64(step) + delta)
		expected, err := computeTOTP(secret, c)
		if err != nil {
			return false
		}
		if subtle.ConstantTimeCompare([]byte(expected), []byte(code)) == 1 {
			totpReplayMu.Lock()
			if last, seen := totpReplayLast[secretHash]; seen && c <= last {
				totpReplayMu.Unlock()
				return false
			}
			if len(totpReplayLast) >= maxTOTPReplayStates {
				for k, v := range totpReplayLast {
					if v+2 < step {
						delete(totpReplayLast, k)
					}
				}
				if len(totpReplayLast) >= maxTOTPReplayStates {
					clear(totpReplayLast)
				}
			}
			totpReplayLast[secretHash] = c
			totpReplayMu.Unlock()
			return true
		}
	}
	return false
}

func normalizeRecoveryCode(raw string) string {
	s := strings.ToUpper(strings.TrimSpace(raw))
	s = strings.ReplaceAll(s, "-", "")
	s = strings.ReplaceAll(s, " ", "")
	return s
}

func hashRecoveryCode(code string) string {
	sum := sha256.Sum256([]byte("velda-recovery:" + normalizeRecoveryCode(code)))
	return hex.EncodeToString(sum[:])
}

func GenerateRecoveryCodes(count int) ([]string, []string, error) {
	const alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"
	plain := make([]string, count)
	hashes := make([]string, count)
	var buf [8]byte
	for i := range count {
		if _, err := rand.Read(buf[:]); err != nil {
			return nil, nil, err
		}
		var b strings.Builder
		b.Grow(9)
		for j := range 8 {
			if j == 4 {
				b.WriteByte('-')
			}
			b.WriteByte(alphabet[int(buf[j])%len(alphabet)])
		}
		code := b.String()
		plain[i] = code
		hashes[i] = hashRecoveryCode(code)
	}
	return plain, hashes, nil
}

func ConsumeRecoveryCode(hashes []string, candidate string) ([]string, bool) {
	norm := normalizeRecoveryCode(candidate)
	if len(norm) < 6 {
		return hashes, false
	}
	target := hashRecoveryCode(norm)
	for i, h := range hashes {
		if subtle.ConstantTimeCompare([]byte(h), []byte(target)) == 1 {
			remaining := make([]string, 0, len(hashes)-1)
			remaining = append(remaining, hashes[:i]...)
			remaining = append(remaining, hashes[i+1:]...)
			return remaining, true
		}
	}
	return hashes, false
}
