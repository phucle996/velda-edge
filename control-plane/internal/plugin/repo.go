package plugin

import (
	"context"
	"database/sql"
	"errors"
	"fmt"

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

func (r *Repository) Get(ctx context.Context, id string) (*Plugin, error) {
	var p Plugin
	err := r.store.QueryRow(ctx, `
		SELECT id, kind, phase, config_json, enabled, version, created_at, updated_at
		FROM plugins WHERE id = ?
	`, id).Scan(&p.ID, &p.Kind, &p.Phase, db.ScanJSON(&p.Config), &p.Enabled, &p.Version, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("plugin_not_found", fmt.Sprintf("plugin %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get plugin", err)
	}
	return &p, nil
}

func (r *Repository) Upsert(ctx context.Context, id, phase string, req UpsertRequest, ifMatch *int64) (*Plugin, bool, error) {
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}

	var existingVer int64
	err := r.store.QueryRow(ctx, `SELECT version FROM plugins WHERE id = ?`, id).Scan(&existingVer)
	exists := err == nil
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, false, errx.Internal("check plugin", err)
	}
	if exists && ifMatch != nil && *ifMatch != existingVer {
		return nil, false, errx.PreconditionFailed("version_mismatch", fmt.Sprintf("expected version %d, current is %d", *ifMatch, existingVer))
	}

	var p Plugin
	if !exists {
		err = r.store.QueryRow(ctx, `
			INSERT INTO plugins (id, kind, phase, config_json, enabled, version)
			VALUES (?,?,?,?,?,1)
			RETURNING id, kind, phase, config_json, enabled, version, created_at, updated_at
		`, id, req.Kind, phase, string(req.Config), enabled).Scan(
			&p.ID, &p.Kind, &p.Phase, db.ScanJSON(&p.Config), &p.Enabled, &p.Version, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt),
		)
	} else {
		err = r.store.QueryRow(ctx, `
			UPDATE plugins SET
				kind = ?,
				phase = ?,
				config_json = ?,
				enabled = ?,
				version = version + 1,
				updated_at = ?
			WHERE id = ?
			RETURNING id, kind, phase, config_json, enabled, version, created_at, updated_at
		`, req.Kind, phase, string(req.Config), enabled, r.store.NowArg(), id).Scan(
			&p.ID, &p.Kind, &p.Phase, db.ScanJSON(&p.Config), &p.Enabled, &p.Version, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt),
		)
	}
	if err != nil {
		return nil, false, errx.Internal("upsert plugin", err)
	}
	return &p, !exists, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM plugins WHERE id = ?`, id)
	if err != nil {
		return errx.Internal("delete plugin", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return errx.NotFound("plugin_not_found", fmt.Sprintf("plugin %q not found", id))
	}
	return nil
}
