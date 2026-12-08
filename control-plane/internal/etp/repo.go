package etp

import (
	"context"
	"encoding/json"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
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

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM etps"+where, args...).Scan(&total); err != nil {
		return nil, 0, errx.Internal("count etps", err)
	}

	listArgs := append(append([]any{}, args...), limit, offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, kind, security, pool_json, tls_json, settings_json, enabled, version, created_at, updated_at
		FROM etps`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, errx.Internal("list etps", err)
	}
	defer func() { _ = rows.Close() }()

	var out []ETP
	for rows.Next() {
		var e ETP
		var poolRaw, tlsRaw, setRaw json.RawMessage
		if err := rows.Scan(
			&e.ID, &e.Kind, &e.Security, db.ScanJSON(&poolRaw), db.ScanJSON(&tlsRaw), db.ScanJSON(&setRaw),
			&e.Enabled, &e.Version, db.ScanTime(&e.CreatedAt), db.ScanTime(&e.UpdatedAt),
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
	if out == nil {
		out = []ETP{}
	}
	return out, total, nil
}
