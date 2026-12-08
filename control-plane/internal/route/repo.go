package route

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

func (r *Repository) List(ctx context.Context, limit, offset int, enabled *bool) ([]Route, int64, error) {
	where := ""
	var args []any
	if enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM routes"+where, args...).Scan(&total); err != nil {
		return nil, 0, errx.Internal("count routes", err)
	}

	listArgs := append(append([]any{}, args...), limit, offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, kind, listener_id, upstream_id, match_json, timeouts_json,
		       session_affinity_json, plugins_json, enabled, version, created_at, updated_at
		FROM routes`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, errx.Internal("list routes", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Route
	for rows.Next() {
		var rt Route
		var matchRaw, toRaw, affRaw, pluginsRaw json.RawMessage
		if err := rows.Scan(
			&rt.ID, &rt.Kind, &rt.ListenerID, &rt.UpstreamID, db.ScanJSON(&matchRaw), db.ScanJSON(&toRaw),
			db.ScanJSON(&affRaw), db.ScanJSON(&pluginsRaw), &rt.Enabled, &rt.Version, db.ScanTime(&rt.CreatedAt), db.ScanTime(&rt.UpdatedAt),
		); err != nil {
			return nil, 0, errx.Internal("scan route", err)
		}
		_ = json.Unmarshal(matchRaw, &rt.Match)
		rt.Timeouts = toRaw
		if len(affRaw) > 0 {
			rt.SessionAffinity = affRaw
		}
		_ = json.Unmarshal(pluginsRaw, &rt.Plugins)
		out = append(out, rt)
	}
	if out == nil {
		out = []Route{}
	}
	return out, total, nil
}
