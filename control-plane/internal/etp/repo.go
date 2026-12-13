package etp

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) List(ctx context.Context, limit, offset int, enabled *bool) ([]ETP, int64, error) {
	where := ""
	var args []any
	if enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *enabled)
	}

	args = append(args, limit, offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, kind, security, pool_json, tls_json, settings_json,
		       connection_key, connection_secret, owner_id, owner_level, enabled, version, created_at, updated_at,
		       COUNT(*) OVER() AS total_count
		FROM etps`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, args...)
	if err != nil {
		return nil, 0, errx.Internal("list etps", err)
	}
	defer func() { _ = rows.Close() }()

	var total int64
	out := []ETP{}
	for rows.Next() {
		var e ETP
		var poolRaw, tlsRaw, setRaw json.RawMessage
		if err := rows.Scan(
			&e.ID, &e.Kind, &e.Security, db.ScanJSON(&poolRaw), db.ScanJSON(&tlsRaw), db.ScanJSON(&setRaw),
			&e.ConnectionKey, &e.ConnectionSecret, &e.OwnerID, &e.OwnerLevel, &e.Enabled, &e.Version,
			db.ScanTime(&e.CreatedAt), db.ScanTime(&e.UpdatedAt), &total,
		); err != nil {
			return nil, 0, errx.Internal("scan etp", err)
		}
		e.Pool = poolRaw
		if len(tlsRaw) > 0 {
			e.TLS = tlsRaw
		}
		e.Settings = setRaw
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, errx.Internal("iterate etps", err)
	}
	return out, total, nil
}

func (r *Repository) GetByConnectionKey(ctx context.Context, connectionKey string) (*ETP, error) {
	key := strings.TrimSpace(connectionKey)
	if key == "" {
		return nil, errx.NotFound("etp", connectionKey)
	}
	var e ETP
	var poolRaw, tlsRaw, setRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
		SELECT id, kind, security, pool_json, tls_json, settings_json,
		       connection_key, connection_secret, owner_id, owner_level, enabled, version, created_at, updated_at
		FROM etps
		WHERE connection_key = ?
	`, key).Scan(
		&e.ID, &e.Kind, &e.Security, db.ScanJSON(&poolRaw), db.ScanJSON(&tlsRaw), db.ScanJSON(&setRaw),
		&e.ConnectionKey, &e.ConnectionSecret, &e.OwnerID, &e.OwnerLevel, &e.Enabled, &e.Version,
		db.ScanTime(&e.CreatedAt), db.ScanTime(&e.UpdatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("etp", connectionKey)
	}
	if err != nil {
		return nil, errx.Internal("get etp by connection_key", err)
	}
	e.Pool = poolRaw
	if len(tlsRaw) > 0 {
		e.TLS = tlsRaw
	}
	e.Settings = setRaw
	return &e, nil
}

func (r *Repository) EnsureCredentials(ctx context.Context, id string, dpSealer *secretbox.DPSealer, secrets *secretbox.Box) (string, string, error) {
	var curKey, curSecret string
	err := r.store.QueryRow(ctx, `SELECT connection_key, connection_secret FROM etps WHERE id = ?`, id).Scan(&curKey, &curSecret)
	if err != nil {
		return "", "", err
	}
	if strings.TrimSpace(curKey) != "" && strings.TrimSpace(curSecret) != "" {
		return curKey, curSecret, nil
	}
	newKey, newSecret, err := secretbox.GenerateETPCredentials()
	if err != nil {
		return "", "", err
	}
	storedSecret, err := secretbox.SealDPString(dpSealer, secrets, newSecret, "", secretbox.AADETP(id))
	if err != nil {
		return "", "", err
	}
	_, _ = r.store.Exec(ctx, `
		UPDATE etps SET connection_key = ?, connection_secret = ?, updated_at = ?
		WHERE id = ? AND (connection_key = '' OR connection_secret = '')
	`, newKey, storedSecret, r.store.NowArg(), id)
	return newKey, storedSecret, nil
}

func (r *Repository) RotateCredentials(ctx context.Context, actor user.Actor, id string, dpSealer *secretbox.DPSealer, secrets *secretbox.Box) (string, string, error) {
	id = strings.TrimSpace(id)
	newKey, newSecret, err := secretbox.GenerateETPCredentials()
	if err != nil {
		return "", "", errx.Internal("generate etp credentials", err)
	}
	storedSecret, err := secretbox.SealDPString(dpSealer, secrets, newSecret, "", secretbox.AADETP(id))
	if err != nil {
		return "", "", errx.Internal("seal rotated etp secret", err)
	}
	eff := actor.EffectiveLevel()
	res, err := r.store.Exec(ctx, `
		WITH authorized AS (
			SELECT id FROM etps
			WHERE id = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		UPDATE etps
		SET connection_key = ?, connection_secret = ?, version = version + 1, updated_at = ?
		WHERE id IN (SELECT id FROM authorized)
	`, id, eff, eff, actor.ID, eff, newKey, storedSecret, r.store.NowArg())
	if err != nil {
		return "", "", errx.Internal("rotate etp credentials", err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return "", "", errx.NotFound("etp_not_found", "etp "+id+" not found")
	}
	return newKey, newSecret, nil
}

func (r *Repository) TransferOwnership(ctx context.Context, actor user.Actor, id, newOwnerID string, newOwnerLevel int) (*ETP, error) {
	id = strings.TrimSpace(id)
	eff := actor.EffectiveLevel()
	var e ETP
	var poolRaw, tlsRaw, setRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
		WITH authorized AS (
			SELECT id FROM etps
			WHERE id = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		UPDATE etps
		SET owner_id = ?, owner_level = ?, version = version + 1, updated_at = ?
		WHERE id IN (SELECT id FROM authorized)
		RETURNING id, kind, security, pool_json, tls_json, settings_json,
		          connection_key, connection_secret, owner_id, owner_level, enabled, version, created_at, updated_at
	`, id, eff, eff, actor.ID, eff, strings.TrimSpace(newOwnerID), newOwnerLevel, r.store.NowArg()).Scan(
		&e.ID, &e.Kind, &e.Security, db.ScanJSON(&poolRaw), db.ScanJSON(&tlsRaw), db.ScanJSON(&setRaw),
		&e.ConnectionKey, &e.ConnectionSecret, &e.OwnerID, &e.OwnerLevel, &e.Enabled, &e.Version,
		db.ScanTime(&e.CreatedAt), db.ScanTime(&e.UpdatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("etp_not_found", "etp "+id+" not found")
	}
	if err != nil {
		return nil, errx.Internal("transfer etp ownership", err)
	}
	e.Pool = poolRaw
	if len(tlsRaw) > 0 {
		e.TLS = tlsRaw
	}
	e.Settings = setRaw
	return &e, nil
}
