package route

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) List(ctx context.Context, q httpx.PageQuery) ([]Route, int64, error) {
	where := ""
	var args []any
	if q.Enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *q.Enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM routes"+where, args...).Scan(&total); err != nil {
		return nil, 0, httpx.Internal("count routes", err)
	}

	listArgs := append(append([]any{}, args...), q.Limit, q.Offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, kind, listener_id, upstream_id, match_json, timeouts_json,
		       session_affinity_json, plugins_json, enabled, version, created_at, updated_at
		FROM routes`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, httpx.Internal("list routes", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Route
	for rows.Next() {
		item, err := scanRoute(rows)
		if err != nil {
			return nil, 0, httpx.Internal("scan route", err)
		}
		out = append(out, item)
	}
	if out == nil {
		out = []Route{}
	}
	return out, total, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*Route, error) {
	row := r.store.QueryRow(ctx, `
		SELECT id, kind, listener_id, upstream_id, match_json, timeouts_json,
		       session_affinity_json, plugins_json, enabled, version, created_at, updated_at
		FROM routes WHERE id = ?
	`, id)
	item, err := scanRoute(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("route_not_found", fmt.Sprintf("route %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get route", err)
	}
	return &item, nil
}

func (r *Repository) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Route, bool, error) {
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	matchBytes, _ := json.Marshal(req.Match)
	pluginsBytes, _ := json.Marshal(req.Plugins)

	var existingVer int64
	err := r.store.QueryRow(ctx, `SELECT version FROM routes WHERE id = ?`, id).Scan(&existingVer)
	exists := err == nil
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, false, httpx.Internal("check route", err)
	}
	if exists && ifMatch != nil && *ifMatch != existingVer {
		return nil, false, httpx.PreconditionFailed("version_mismatch", fmt.Sprintf("expected version %d, current is %d", *ifMatch, existingVer))
	}

	var affinity any
	if len(req.SessionAffinity) > 0 && string(req.SessionAffinity) != "null" {
		affinity = string(req.SessionAffinity)
	}

	var row *sql.Row
	if !exists {
		row = r.store.QueryRow(ctx, `
			INSERT INTO routes (
				id, kind, listener_id, upstream_id, match_json, timeouts_json,
				session_affinity_json, plugins_json, enabled, version
			) VALUES (?,?,?,?,?,?,?,?,?,1)
			RETURNING id, kind, listener_id, upstream_id, match_json, timeouts_json,
			          session_affinity_json, plugins_json, enabled, version, created_at, updated_at
		`, id, req.Kind, req.ListenerID, req.UpstreamID, string(matchBytes), string(req.Timeouts),
			affinity, string(pluginsBytes), enabled)
	} else {
		row = r.store.QueryRow(ctx, `
			UPDATE routes SET
				kind = ?,
				listener_id = ?,
				upstream_id = ?,
				match_json = ?,
				timeouts_json = ?,
				session_affinity_json = ?,
				plugins_json = ?,
				enabled = ?,
				version = version + 1,
				updated_at = ?
			WHERE id = ?
			RETURNING id, kind, listener_id, upstream_id, match_json, timeouts_json,
			          session_affinity_json, plugins_json, enabled, version, created_at, updated_at
		`, req.Kind, req.ListenerID, req.UpstreamID, string(matchBytes), string(req.Timeouts),
			affinity, string(pluginsBytes), enabled, r.store.NowArg(), id)
	}

	item, err := scanRoute(row)
	if err != nil {
		return nil, false, httpx.Internal("upsert route", err)
	}
	return &item, !exists, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM routes WHERE id = ?`, id)
	if err != nil {
		return httpx.Internal("delete route", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return httpx.NotFound("route_not_found", fmt.Sprintf("route %q not found", id))
	}
	return nil
}

type scanner interface {
	Scan(dest ...any) error
}

func scanRoute(s scanner) (Route, error) {
	var rt Route
	var matchRaw, toRaw, affRaw, pluginsRaw json.RawMessage
	if err := s.Scan(
		&rt.ID, &rt.Kind, &rt.ListenerID, &rt.UpstreamID, db.ScanJSON(&matchRaw), db.ScanJSON(&toRaw),
		db.ScanJSON(&affRaw), db.ScanJSON(&pluginsRaw), &rt.Enabled, &rt.Version, db.ScanTime(&rt.CreatedAt), db.ScanTime(&rt.UpdatedAt),
	); err != nil {
		return Route{}, err
	}
	_ = json.Unmarshal(matchRaw, &rt.Match)
	rt.Timeouts = toRaw
	if len(affRaw) > 0 {
		rt.SessionAffinity = affRaw
	}
	_ = json.Unmarshal(pluginsRaw, &rt.Plugins)
	return rt, nil
}
