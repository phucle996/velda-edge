package obs

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

type Repository struct {
	store   *db.Store
	secrets *secretbox.Box
}

func NewRepository(store *db.Store, secrets *secretbox.Box) *Repository {
	if secrets == nil {
		secrets = secretbox.New("")
	}
	return &Repository{store: store, secrets: secrets}
}

func (r *Repository) List(ctx context.Context, signal string) ([]Connection, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, name, signal, provider, endpoint, auth_json, tls_json, settings_json, is_default, enabled, created_at, updated_at
		FROM obs_connections
		WHERE (? = '' OR signal = ?)
		ORDER BY signal ASC, is_default DESC, name ASC
	`, signal, signal)
	if err != nil {
		return nil, errx.Internal("list obs connections", err)
	}
	defer func() { _ = rows.Close() }()
	out := []Connection{}
	for rows.Next() {
		var conn Connection
		if err := rows.Scan(
			&conn.ID, &conn.Name, &conn.Signal, &conn.Provider, &conn.Endpoint,
			db.ScanJSON(&conn.Auth), db.ScanJSON(&conn.TLS), db.ScanJSON(&conn.Settings),
			&conn.IsDefault, &conn.Enabled, db.ScanTime(&conn.CreatedAt), db.ScanTime(&conn.UpdatedAt),
		); err != nil {
			return nil, errx.Internal("scan obs connection", err)
		}
		out = append(out, conn)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate obs connections", err)
	}
	return out, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*Connection, error) {
	var conn Connection
	err := r.store.QueryRow(ctx, `
		SELECT id, name, signal, provider, endpoint, auth_json, tls_json, settings_json, is_default, enabled, created_at, updated_at
		FROM obs_connections WHERE id = ?
	`, id).Scan(
		&conn.ID, &conn.Name, &conn.Signal, &conn.Provider, &conn.Endpoint,
		db.ScanJSON(&conn.Auth), db.ScanJSON(&conn.TLS), db.ScanJSON(&conn.Settings),
		&conn.IsDefault, &conn.Enabled, db.ScanTime(&conn.CreatedAt), db.ScanTime(&conn.UpdatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("obs_connection_not_found", fmt.Sprintf("observability connection %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get obs connection", err)
	}
	conn.Auth, err = r.secrets.OpenJSON(conn.Auth)
	if err != nil {
		return nil, errx.Internal("decrypt obs auth", err)
	}
	conn.TLS, err = r.secrets.OpenJSON(conn.TLS)
	if err != nil {
		return nil, errx.Internal("decrypt obs tls", err)
	}
	return &conn, nil
}

func (r *Repository) Upsert(ctx context.Context, id, name, signal, provider, endpoint string, auth, tlsCfg, settings json.RawMessage, isDefault, enabled bool) (*Connection, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin upsert obs connection", err)
	}
	defer func() { _ = tx.Rollback() }()

	var existingAuth, existingTLS json.RawMessage
	_ = tx.QueryRow(ctx, `SELECT auth_json, tls_json FROM obs_connections WHERE id = ?`, id).Scan(
		db.ScanJSON(&existingAuth), db.ScanJSON(&existingTLS),
	)

	sealedAuth, err := r.secrets.SealJSON(auth, existingAuth, secretbox.ObsSecretKeys)
	if err != nil {
		return nil, errx.Internal("seal obs auth", err)
	}
	sealedTLS, err := r.secrets.SealJSON(tlsCfg, existingTLS, secretbox.TLSSecretKeys)
	if err != nil {
		return nil, errx.Internal("seal obs tls", err)
	}

	if isDefault {
		_, _ = tx.Exec(ctx, `UPDATE obs_connections SET is_default = FALSE WHERE signal = ? AND id <> ?`, signal, id)
	}
	var conn Connection
	err = tx.QueryRow(ctx, `
		INSERT INTO obs_connections (id, name, signal, provider, endpoint, auth_json, tls_json, settings_json, is_default, enabled)
		VALUES (?,?,?,?,?,?,?,?,?,?)
		ON CONFLICT (id) DO UPDATE SET
			name = EXCLUDED.name,
			signal = EXCLUDED.signal,
			provider = EXCLUDED.provider,
			endpoint = EXCLUDED.endpoint,
			auth_json = EXCLUDED.auth_json,
			tls_json = EXCLUDED.tls_json,
			settings_json = EXCLUDED.settings_json,
			is_default = EXCLUDED.is_default,
			enabled = EXCLUDED.enabled,
			updated_at = ?
		RETURNING id, name, signal, provider, endpoint, auth_json, tls_json, settings_json, is_default, enabled, created_at, updated_at
	`, id, name, signal, provider, endpoint,
		string(sealedAuth), string(sealedTLS), string(settings),
		isDefault, enabled, r.store.NowArg()).Scan(
		&conn.ID, &conn.Name, &conn.Signal, &conn.Provider, &conn.Endpoint,
		db.ScanJSON(&conn.Auth), db.ScanJSON(&conn.TLS), db.ScanJSON(&conn.Settings),
		&conn.IsDefault, &conn.Enabled, db.ScanTime(&conn.CreatedAt), db.ScanTime(&conn.UpdatedAt),
	)
	if err != nil {
		return nil, errx.Internal("upsert obs connection", err)
	}
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit obs connection", err)
	}
	return &conn, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM obs_connections WHERE id = ?`, id)
	if err != nil {
		return errx.Internal("delete obs connection", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return errx.NotFound("obs_connection_not_found", fmt.Sprintf("observability connection %q not found", id))
	}
	return nil
}
