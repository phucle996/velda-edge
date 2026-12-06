package upstream

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

var ValidAlgorithms = map[string]bool{
	"round_robin":          true,
	"weighted_round_robin": true,
	"least_conn":           true,
	"p2c":                  true,
	"maglev":               true,
	"ring_hash":            true,
	"peak_ewma":            true,
	"random":               true,
	"weighted_random":      true,
	"ip_hash":              true,
}

type Endpoint struct {
	Address string `json:"address"`
	Weight  uint32 `json:"weight"`
}

type Upstream struct {
	ID                  string          `json:"id"`
	Mode                string          `json:"mode"`
	TransportProtocol   string          `json:"transport_protocol"`
	ApplicationProtocol string          `json:"application_protocol"`
	Streaming           []string        `json:"streaming"`
	Target              json.RawMessage `json:"target,omitempty"`
	Resolver            json.RawMessage `json:"resolver,omitempty"`
	Endpoints           []Endpoint      `json:"endpoints"`
	LoadBalancer        json.RawMessage `json:"load_balancer"`
	Timeouts            json.RawMessage `json:"timeouts"`
	HealthCheck         json.RawMessage `json:"health_check,omitempty"`
	TLS                 json.RawMessage `json:"tls,omitempty"`
	Pool                json.RawMessage `json:"pool,omitempty"`
	Buffer              json.RawMessage `json:"buffer,omitempty"`
	Enabled             bool            `json:"enabled"`
	Version             int64           `json:"version"`
	CreatedAt           time.Time       `json:"created_at"`
	UpdatedAt           time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID                  string          `json:"id,omitempty"`
	Mode                string          `json:"mode"`
	TransportProtocol   string          `json:"transport_protocol"`
	ApplicationProtocol string          `json:"application_protocol"`
	Streaming           []string        `json:"streaming"`
	Target              json.RawMessage `json:"target,omitempty"`
	Resolver            json.RawMessage `json:"resolver,omitempty"`
	Endpoints           []Endpoint      `json:"endpoints"`
	LoadBalancer        json.RawMessage `json:"load_balancer"`
	Timeouts            json.RawMessage `json:"timeouts"`
	HealthCheck         json.RawMessage `json:"health_check,omitempty"`
	TLS                 json.RawMessage `json:"tls,omitempty"`
	Pool                json.RawMessage `json:"pool,omitempty"`
	Buffer              json.RawMessage `json:"buffer,omitempty"`
	Enabled             *bool           `json:"enabled,omitempty"`
}

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := httpx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Mode = strings.ToLower(strings.TrimSpace(req.Mode))
	if req.Mode == "" {
		req.Mode = "endpoints"
	}
	if req.Mode != "endpoints" && req.Mode != "dns" && req.Mode != "rdma" {
		return httpx.Validation("invalid_mode", "mode must be 'endpoints', 'dns', or 'rdma'")
	}

	req.TransportProtocol = strings.ToLower(strings.TrimSpace(req.TransportProtocol))
	if req.TransportProtocol == "" {
		req.TransportProtocol = "tcp"
	}
	if req.TransportProtocol != "tcp" && req.TransportProtocol != "udp" && req.TransportProtocol != "rdma" {
		return httpx.Validation("invalid_transport", "transport_protocol must be tcp, udp, or rdma")
	}

	req.ApplicationProtocol = strings.ToLower(strings.TrimSpace(req.ApplicationProtocol))
	switch req.ApplicationProtocol {
	case "http1", "http2", "http3", "grpc", "raw":
	default:
		return httpx.Validation("invalid_application", "application_protocol must be explicit: http1, http2, http3, grpc, or raw")
	}

	cleanStreaming := make([]string, 0, len(req.Streaming))
	seen := map[string]bool{}
	for _, s := range req.Streaming {
		v := strings.ToLower(strings.TrimSpace(s))
		if v != "client" && v != "server" {
			return httpx.Validation("invalid_streaming", fmt.Sprintf("invalid streaming mode %q", s))
		}
		if !seen[v] {
			seen[v] = true
			cleanStreaming = append(cleanStreaming, v)
		}
	}
	req.Streaming = cleanStreaming

	if req.Mode == "endpoints" {
		if len(req.Endpoints) == 0 {
			return httpx.Validation("missing_endpoints", "endpoints mode requires at least one endpoint")
		}
		for i := range req.Endpoints {
			req.Endpoints[i].Address = strings.TrimSpace(req.Endpoints[i].Address)
			if req.Endpoints[i].Address == "" {
				return httpx.Validation("invalid_endpoint", "endpoint address cannot be empty")
			}
			if req.Endpoints[i].Weight == 0 {
				req.Endpoints[i].Weight = 100
			}
		}
	} else if req.Mode == "dns" && (len(req.Target) == 0 || string(req.Target) == "null") {
		return httpx.Validation("missing_target", "dns mode requires a target object")
	}
	if req.Endpoints == nil {
		req.Endpoints = []Endpoint{}
	}

	if len(req.LoadBalancer) == 0 || string(req.LoadBalancer) == "null" {
		req.LoadBalancer = json.RawMessage(`{"algorithm":"round_robin"}`)
	}
	var lb struct {
		Algorithm string `json:"algorithm"`
	}
	if err := json.Unmarshal(req.LoadBalancer, &lb); err != nil {
		return httpx.Validation("invalid_lb", "load_balancer must be valid JSON")
	}
	alg := strings.ToLower(strings.TrimSpace(lb.Algorithm))
	if !ValidAlgorithms[alg] {
		return httpx.Validation("invalid_lb_algorithm", fmt.Sprintf("unsupported load_balancer algorithm %q", lb.Algorithm))
	}

	if len(req.Timeouts) == 0 || string(req.Timeouts) == "null" {
		req.Timeouts = json.RawMessage(`{"connect_ms":500,"idle_ms":30000}`)
	}
	var to struct {
		ConnectMs uint64 `json:"connect_ms"`
		IdleMs    uint64 `json:"idle_ms"`
	}
	if err := json.Unmarshal(req.Timeouts, &to); err != nil || to.ConnectMs == 0 || to.IdleMs == 0 {
		return httpx.Validation("invalid_timeouts", "timeouts.connect_ms and timeouts.idle_ms must be > 0")
	}
	return nil
}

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

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	g := v1.Group("/upstreams", mw.Admin)
	g.GET("", mw.Perm("config:read"), func(c *gin.Context) {
		q, err := httpx.ParsePageQuery(c)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		items, total, err := repo.List(c.Request.Context(), q)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{"items": items, "total": total})
	})
	g.GET("/:id", mw.Perm("config:read"), func(c *gin.Context) {
		item, err := repo.Get(c.Request.Context(), c.Param("id"))
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		httpx.SetVersionETag(c, item.Version)
		c.JSON(http.StatusOK, item)
	})
	g.POST("", mw.Perm("config:write"), mw.Audit, func(c *gin.Context) {
		var req UpsertRequest
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		id := strings.TrimSpace(req.ID)
		if id == "" {
			id = httpx.NewID("ups")
		}
		if err := ValidateAndNormalize(id, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		item, created, err := repo.Upsert(c.Request.Context(), id, req, nil)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		httpx.SetVersionETag(c, item.Version)
		code := http.StatusOK
		if created {
			code = http.StatusCreated
		}
		c.JSON(code, item)
	})
	g.PUT("/:id", mw.Perm("config:write"), mw.Audit, func(c *gin.Context) {
		var req UpsertRequest
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		ifMatch, err := httpx.ParseIfMatchVersion(c)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		id := strings.TrimSpace(c.Param("id"))
		if err := ValidateAndNormalize(id, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		item, created, err := repo.Upsert(c.Request.Context(), id, req, ifMatch)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		httpx.SetVersionETag(c, item.Version)
		code := http.StatusOK
		if created {
			code = http.StatusCreated
		}
		c.JSON(code, item)
	})
	g.DELETE("/:id", mw.Perm("config:write"), mw.Audit, func(c *gin.Context) {
		if err := repo.Delete(c.Request.Context(), c.Param("id")); err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.Status(http.StatusNoContent)
	})
}
