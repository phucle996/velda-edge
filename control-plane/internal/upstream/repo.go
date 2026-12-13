package upstream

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

func (r *Repository) List(ctx context.Context, limit, offset int, enabled *bool) ([]Upstream, int64, error) {
	where := ""
	var args []any
	if enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *enabled)
	}

	args = append(args, limit, offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, mode, transport_protocol, application_protocol, streaming_json,
		       target_json, resolver_json, endpoints_json, load_balancer_json, timeouts_json,
		       health_check_json, tls_json, pool_json, buffer_json,
		       enabled, version, created_at, updated_at, COUNT(*) OVER() AS total_count
		FROM upstreams`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, args...)
	if err != nil {
		return nil, 0, errx.Internal("list upstreams", err)
	}
	defer func() { _ = rows.Close() }()

	var total int64
	out := []Upstream{}
	for rows.Next() {
		var u Upstream
		var streamRaw, targetRaw, resolverRaw, epRaw, lbRaw, toRaw, hcRaw, tlsRaw, poolRaw, bufRaw json.RawMessage
		if err := rows.Scan(
			&u.ID, &u.Mode, &u.TransportProtocol, &u.ApplicationProtocol, db.ScanJSON(&streamRaw),
			db.ScanJSON(&targetRaw), db.ScanJSON(&resolverRaw), db.ScanJSON(&epRaw), db.ScanJSON(&lbRaw), db.ScanJSON(&toRaw),
			db.ScanJSON(&hcRaw), db.ScanJSON(&tlsRaw), db.ScanJSON(&poolRaw), db.ScanJSON(&bufRaw),
			&u.Enabled, &u.Version, db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt), &total,
		); err != nil {
			return nil, 0, errx.Internal("scan upstream", err)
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
		out = append(out, u)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, errx.Internal("iterate upstreams", err)
	}
	return out, total, nil
}
