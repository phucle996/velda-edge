package upstream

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

func (r *Repository) List(ctx context.Context, q httpx.PageQuery) ([]Upstream, int64, error) {
	where := ""
	var args []any
	if q.Enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *q.Enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM upstreams"+where, args...).Scan(&total); err != nil {
		return nil, 0, httpx.Internal("count upstreams", err)
	}

	listArgs := append(append([]any{}, args...), q.Limit, q.Offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, mode, transport_protocol, application_protocol, streaming_json,
		       target_json, resolver_json, endpoints_json, load_balancer_json, timeouts_json,
		       health_check_json, tls_json, pool_json, buffer_json,
		       enabled, version, created_at, updated_at
		FROM upstreams`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, httpx.Internal("list upstreams", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Upstream
	for rows.Next() {
		item, err := scanUpstream(rows)
		if err != nil {
			return nil, 0, httpx.Internal("scan upstream", err)
		}
		out = append(out, item)
	}
	if out == nil {
		out = []Upstream{}
	}
	return out, total, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*Upstream, error) {
	row := r.store.QueryRow(ctx, `
		SELECT id, mode, transport_protocol, application_protocol, streaming_json,
		       target_json, resolver_json, endpoints_json, load_balancer_json, timeouts_json,
		       health_check_json, tls_json, pool_json, buffer_json,
		       enabled, version, created_at, updated_at
		FROM upstreams WHERE id = ?
	`, id)
	item, err := scanUpstream(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("upstream_not_found", fmt.Sprintf("upstream %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get upstream", err)
	}
	return &item, nil
}

func (r *Repository) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Upstream, bool, error) {
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	streamBytes, _ := json.Marshal(req.Streaming)
	epBytes, _ := json.Marshal(req.Endpoints)

	var existingVer int64
	err := r.store.QueryRow(ctx, `SELECT version FROM upstreams WHERE id = ?`, id).Scan(&existingVer)
	exists := err == nil
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, false, httpx.Internal("check upstream", err)
	}
	if exists && ifMatch != nil && *ifMatch != existingVer {
		return nil, false, httpx.PreconditionFailed("version_mismatch", fmt.Sprintf("expected version %d, current is %d", *ifMatch, existingVer))
	}

	opt := func(raw json.RawMessage) any {
		if len(raw) == 0 || string(raw) == "null" {
			return nil
		}
		return string(raw)
	}

	var row *sql.Row
	if !exists {
		row = r.store.QueryRow(ctx, `
			INSERT INTO upstreams (
				id, mode, transport_protocol, application_protocol, streaming_json,
				target_json, resolver_json, endpoints_json, load_balancer_json, timeouts_json,
				health_check_json, tls_json, pool_json, buffer_json, enabled, version
			) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,1)
			RETURNING id, mode, transport_protocol, application_protocol, streaming_json,
			          target_json, resolver_json, endpoints_json, load_balancer_json, timeouts_json,
			          health_check_json, tls_json, pool_json, buffer_json,
			          enabled, version, created_at, updated_at
		`, id, req.Mode, req.TransportProtocol, req.ApplicationProtocol, string(streamBytes),
			opt(req.Target), opt(req.Resolver), string(epBytes), string(req.LoadBalancer), string(req.Timeouts),
			opt(req.HealthCheck), opt(req.TLS), opt(req.Pool), opt(req.Buffer), enabled)
	} else {
		row = r.store.QueryRow(ctx, `
			UPDATE upstreams SET
				mode = ?,
				transport_protocol = ?,
				application_protocol = ?,
				streaming_json = ?,
				target_json = ?,
				resolver_json = ?,
				endpoints_json = ?,
				load_balancer_json = ?,
				timeouts_json = ?,
				health_check_json = ?,
				tls_json = ?,
				pool_json = ?,
				buffer_json = ?,
				enabled = ?,
				version = version + 1,
				updated_at = ?
			WHERE id = ?
			RETURNING id, mode, transport_protocol, application_protocol, streaming_json,
			          target_json, resolver_json, endpoints_json, load_balancer_json, timeouts_json,
			          health_check_json, tls_json, pool_json, buffer_json,
			          enabled, version, created_at, updated_at
		`, req.Mode, req.TransportProtocol, req.ApplicationProtocol, string(streamBytes),
			opt(req.Target), opt(req.Resolver), string(epBytes), string(req.LoadBalancer), string(req.Timeouts),
			opt(req.HealthCheck), opt(req.TLS), opt(req.Pool), opt(req.Buffer), enabled, r.store.NowArg(), id)
	}

	item, err := scanUpstream(row)
	if err != nil {
		return nil, false, httpx.Internal("upsert upstream", err)
	}
	return &item, !exists, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	var refCount int64
	if err := r.store.QueryRow(ctx, `SELECT COUNT(*) FROM routes WHERE upstream_id = ?`, id).Scan(&refCount); err != nil {
		return httpx.Internal("check upstream references", err)
	}
	if refCount > 0 {
		return httpx.Conflict("upstream_in_use", fmt.Sprintf("upstream %q is referenced by %d route(s)", id, refCount), nil)
	}
	res, err := r.store.Exec(ctx, `DELETE FROM upstreams WHERE id = ?`, id)
	if err != nil {
		return httpx.Internal("delete upstream", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return httpx.NotFound("upstream_not_found", fmt.Sprintf("upstream %q not found", id))
	}
	return nil
}

type scanner interface {
	Scan(dest ...any) error
}

func scanUpstream(s scanner) (Upstream, error) {
	var u Upstream
	var streamRaw, targetRaw, resolverRaw, epRaw, lbRaw, toRaw, hcRaw, tlsRaw, poolRaw, bufRaw json.RawMessage
	if err := s.Scan(
		&u.ID, &u.Mode, &u.TransportProtocol, &u.ApplicationProtocol, db.ScanJSON(&streamRaw),
		db.ScanJSON(&targetRaw), db.ScanJSON(&resolverRaw), db.ScanJSON(&epRaw), db.ScanJSON(&lbRaw), db.ScanJSON(&toRaw),
		db.ScanJSON(&hcRaw), db.ScanJSON(&tlsRaw), db.ScanJSON(&poolRaw), db.ScanJSON(&bufRaw),
		&u.Enabled, &u.Version, db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
	); err != nil {
		return Upstream{}, err
	}
	if err := json.Unmarshal(streamRaw, &u.Streaming); err != nil || u.Streaming == nil {
		u.Streaming = []string{}
	}
	if err := json.Unmarshal(epRaw, &u.Endpoints); err != nil || u.Endpoints == nil {
		u.Endpoints = []Endpoint{}
	}
	if len(targetRaw) > 0 {
		u.Target = targetRaw
	}
	if len(resolverRaw) > 0 {
		u.Resolver = resolverRaw
	}
	u.LoadBalancer = lbRaw
	u.Timeouts = toRaw
	if len(hcRaw) > 0 {
		u.HealthCheck = hcRaw
	}
	if len(tlsRaw) > 0 {
		u.TLS = tlsRaw
	}
	if len(poolRaw) > 0 {
		u.Pool = poolRaw
	}
	if len(bufRaw) > 0 {
		u.Buffer = bufRaw
	}
	return u, nil
}
