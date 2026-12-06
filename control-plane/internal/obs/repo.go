package obs

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) List(ctx context.Context, signal string) ([]Connection, error) {
	sig := strings.ToLower(strings.TrimSpace(signal))
	rows, err := r.store.Query(ctx, `
		SELECT id, name, signal, provider, endpoint, auth_json, tls_json, settings_json, is_default, enabled, created_at, updated_at
		FROM obs_connections
		WHERE (? = '' OR signal = ?)
		ORDER BY signal ASC, is_default DESC, name ASC
	`, sig, sig)
	if err != nil {
		return nil, errx.Internal("list obs connections", err)
	}
	defer func() { _ = rows.Close() }()
	var out []Connection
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
	if out == nil {
		out = []Connection{}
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
	return &conn, nil
}

func (r *Repository) Upsert(ctx context.Context, id string, req UpsertConnectionRequest) (*Connection, error) {
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	if req.IsDefault {
		_, _ = r.store.Exec(ctx, `UPDATE obs_connections SET is_default = FALSE WHERE signal = ? AND id <> ?`, req.Signal, id)
	}
	var conn Connection
	err := r.store.QueryRow(ctx, `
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
	`, id, req.Name, req.Signal, req.Provider, req.Endpoint,
		string(req.Auth), string(req.TLS), string(req.Settings),
		req.IsDefault, enabled, r.store.NowArg()).Scan(
		&conn.ID, &conn.Name, &conn.Signal, &conn.Provider, &conn.Endpoint,
		db.ScanJSON(&conn.Auth), db.ScanJSON(&conn.TLS), db.ScanJSON(&conn.Settings),
		&conn.IsDefault, &conn.Enabled, db.ScanTime(&conn.CreatedAt), db.ScanTime(&conn.UpdatedAt),
	)
	if err != nil {
		return nil, errx.Internal("upsert obs connection", err)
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
