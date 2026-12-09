package user

import (
	"encoding/json"
	"errors"

	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func AAD(scope, id string) []byte {
	return []byte(scope + ":" + id)
}

func SealRecord[T any](box *secretbox.Box, scope, id string, rec T) ([]byte, error) {
	if box == nil || !box.Enabled() {
		return nil, errors.New("VELDA_CP_SECRET_KEY is required")
	}
	raw, err := json.Marshal(rec)
	if err != nil {
		return nil, err
	}
	return box.SealBlob(raw, AAD(scope, id))
}

func OpenRecord[T any](box *secretbox.Box, scope, id string, blob []byte) (T, error) {
	var rec T
	if box == nil || !box.Enabled() {
		return rec, errors.New("VELDA_CP_SECRET_KEY is required")
	}
	plain, err := box.OpenBlob(blob, AAD(scope, id))
	if err != nil {
		return rec, err
	}
	if err := json.Unmarshal(plain, &rec); err != nil {
		return rec, err
	}
	return rec, nil
}
