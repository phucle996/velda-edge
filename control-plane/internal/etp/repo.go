package etp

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

func (r *Repository) List(ctx context.Context, q httpx.PageQuery) ([]ETP, int64, error) {
	where := ""
	var args []any
	if q.Enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *q.Enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM etps"+where, args...).Scan(&total); err != nil {
		return nil, 0, httpx.Internal("count etps", err)
	}

	listArgs := append(append([]any{}, args...), q.Limit, q.Offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, kind, security, pool_json, tls_json, settings_json, enabled, version, created_at, updated_at
		FROM etps`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, httpx.Internal("list etps", err)
	}
	defer func() { _ = rows.Close() }()

	var out []ETP
	for rows.Next() {
		item, err := scanETP(rows)
		if err != nil {
			return nil, 0, httpx.Internal("scan etp", err)
		}
		out = append(out, item)
	}
	if out == nil {
		out = []ETP{}
	}
	return out, total, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*ETP, error) {
	row := r.store.QueryRow(ctx, `
		SELECT id, kind, security, pool_json, tls_json, settings_json, enabled, version, created_at, updated_at
		FROM etps WHERE id = ?
	`, id)
	item, err := scanETP(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get etp", err)
	}
	return &item, nil
}

func (r *Repository) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*ETP, bool, error) {
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}

	var existingVer int64
	err := r.store.QueryRow(ctx, `SELECT version FROM etps WHERE id = ?`, id).Scan(&existingVer)
	exists := err == nil
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, false, httpx.Internal("check etp", err)
	}
	if exists && ifMatch != nil && *ifMatch != existingVer {
		return nil, false, httpx.PreconditionFailed("version_mismatch", fmt.Sprintf("expected version %d, current is %d", *ifMatch, existingVer))
	}

	var tlsArg any
	if len(req.TLS) > 0 && string(req.TLS) != "null" {
		tlsArg = string(req.TLS)
	}

	var row *sql.Row
	if !exists {
		row = r.store.QueryRow(ctx, `
			INSERT INTO etps (id, kind, security, pool_json, tls_json, settings_json, enabled, version)
			VALUES (?,?,?,?,?,?,?,1)
			RETURNING id, kind, security, pool_json, tls_json, settings_json, enabled, version, created_at, updated_at
		`, id, req.Kind, req.Security, string(req.Pool), tlsArg, string(req.Settings), enabled)
	} else {
		row = r.store.QueryRow(ctx, `
			UPDATE etps SET
				kind = ?,
				security = ?,
				pool_json = ?,
				tls_json = ?,
				settings_json = ?,
				enabled = ?,
				version = version + 1,
				updated_at = ?
			WHERE id = ?
			RETURNING id, kind, security, pool_json, tls_json, settings_json, enabled, version, created_at, updated_at
		`, req.Kind, req.Security, string(req.Pool), tlsArg, string(req.Settings), enabled, r.store.NowArg(), id)
	}

	item, err := scanETP(row)
	if err != nil {
		return nil, false, httpx.Internal("upsert etp", err)
	}
	return &item, !exists, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM etps WHERE id = ?`, id)
	if err != nil {
		return httpx.Internal("delete etp", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return httpx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", id))
	}
	return nil
}

type scanner interface {
	Scan(dest ...any) error
}

func scanETP(s scanner) (ETP, error) {
	var e ETP
	var poolRaw, tlsRaw, setRaw json.RawMessage
	if err := s.Scan(
		&e.ID, &e.Kind, &e.Security, db.ScanJSON(&poolRaw), db.ScanJSON(&tlsRaw), db.ScanJSON(&setRaw),
		&e.Enabled, &e.Version, db.ScanTime(&e.CreatedAt), db.ScanTime(&e.UpdatedAt),
	); err != nil {
		return ETP{}, err
	}
	e.Pool = poolRaw
	if len(tlsRaw) > 0 {
		e.TLS = tlsRaw
	}
	e.Settings = setRaw
	return e, nil
}
