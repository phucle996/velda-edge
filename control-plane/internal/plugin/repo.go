package plugin

import (
	"context"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) List(ctx context.Context, limit, offset int, enabled *bool) ([]Plugin, int64, error) {
	where := ""
	var args []any
	if enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM plugins"+where, args...).Scan(&total); err != nil {
		return nil, 0, errx.Internal("count plugins", err)
	}

	listArgs := append(append([]any{}, args...), limit, offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, kind, phase, config_json, enabled, version, created_at, updated_at
		FROM plugins`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, errx.Internal("list plugins", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Plugin
	for rows.Next() {
		var p Plugin
		if err := rows.Scan(&p.ID, &p.Kind, &p.Phase, db.ScanJSON(&p.Config), &p.Enabled, &p.Version, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt)); err != nil {
			return nil, 0, errx.Internal("scan plugin", err)
		}
		out = append(out, p)
	}
	if out == nil {
		out = []Plugin{}
	}
	return out, total, nil
}
