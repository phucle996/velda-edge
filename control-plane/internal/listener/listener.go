package listener

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

type Listener struct {
	ID                  string          `json:"id"`
	Address             string          `json:"address"`
	TransportProtocol   string          `json:"transport_protocol"`
	ApplicationProtocol string          `json:"application_protocol"`
	ApplicationVersion  *string         `json:"application_version,omitempty"`
	Streaming           []string        `json:"streaming"`
	TLSEnabled          bool            `json:"tls_enabled"`
	TelemetrySampling   json.RawMessage `json:"telemetry_sampling,omitempty"`
	ProtocolConfig      json.RawMessage `json:"protocol_config"`
	Enabled             bool            `json:"enabled"`
	Version             int64           `json:"version"`
	CreatedAt           time.Time       `json:"created_at"`
	UpdatedAt           time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID                  string          `json:"id,omitempty"`
	Address             string          `json:"address"`
	TransportProtocol   string          `json:"transport_protocol"`
	ApplicationProtocol string          `json:"application_protocol"`
	ApplicationVersion  *string         `json:"application_version,omitempty"`
	Streaming           []string        `json:"streaming"`
	TLSEnabled          bool            `json:"tls_enabled"`
	TelemetrySampling   json.RawMessage `json:"telemetry_sampling,omitempty"`
	ProtocolConfig      json.RawMessage `json:"protocol_config,omitempty"`
	Enabled             *bool           `json:"enabled,omitempty"`
}

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := httpx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Address = strings.TrimSpace(req.Address)
	if _, _, err := net.SplitHostPort(req.Address); err != nil {
		return httpx.Validation("invalid_address", fmt.Sprintf("invalid host:port %q: %v", req.Address, err))
	}

	req.TransportProtocol = strings.ToLower(strings.TrimSpace(req.TransportProtocol))
	if req.TransportProtocol == "" {
		req.TransportProtocol = "tcp"
	}
	if req.TransportProtocol != "tcp" && req.TransportProtocol != "udp" {
		return httpx.Validation("invalid_transport", "transport_protocol must be 'tcp' or 'udp'")
	}

	req.ApplicationProtocol = strings.ToLower(strings.TrimSpace(req.ApplicationProtocol))
	switch req.ApplicationProtocol {
	case "http", "http1", "http2", "http3", "grpc", "raw":
	default:
		return httpx.Validation("invalid_application", "application_protocol must be http, http1, http2, http3, grpc, or raw")
	}

	if req.ApplicationProtocol == "http3" && req.TransportProtocol != "udp" {
		return httpx.Validation("protocol_mismatch", "http3 listener requires udp transport")
	}

	cleanStreaming := make([]string, 0, len(req.Streaming))
	seen := map[string]bool{}
	for _, s := range req.Streaming {
		v := strings.ToLower(strings.TrimSpace(s))
		if v != "client" && v != "server" {
			return httpx.Validation("invalid_streaming", fmt.Sprintf("invalid streaming mode %q (expected client or server)", s))
		}
		if req.ApplicationProtocol == "raw" {
			return httpx.Validation("invalid_streaming", "raw listener does not support L7 streaming")
		}
		if !seen[v] {
			seen[v] = true
			cleanStreaming = append(cleanStreaming, v)
		}
	}
	req.Streaming = cleanStreaming

	if req.ApplicationProtocol == "raw" {
		req.TelemetrySampling = nil
	} else if len(req.TelemetrySampling) == 0 || string(req.TelemetrySampling) == "null" {
		req.TelemetrySampling = json.RawMessage(`{"rate":1.0}`)
	}

	if len(req.ProtocolConfig) == 0 || string(req.ProtocolConfig) == "null" {
		req.ProtocolConfig = json.RawMessage(`{}`)
	} else if !json.Valid(req.ProtocolConfig) {
		return httpx.Validation("invalid_protocol_config", "protocol_config must be valid JSON")
	}
	return nil
}

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) List(ctx context.Context, q httpx.PageQuery) ([]Listener, int64, error) {
	where := ""
	var args []any
	if q.Enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *q.Enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM listeners"+where, args...).Scan(&total); err != nil {
		return nil, 0, httpx.Internal("count listeners", err)
	}

	listArgs := append(append([]any{}, args...), q.Limit, q.Offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, address, transport_protocol, application_protocol, application_version,
		       streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json,
		       enabled, version, created_at, updated_at
		FROM listeners`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, httpx.Internal("list listeners", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Listener
	for rows.Next() {
		item, err := scanListener(rows)
		if err != nil {
			return nil, 0, httpx.Internal("scan listener", err)
		}
		out = append(out, item)
	}
	if out == nil {
		out = []Listener{}
	}
	return out, total, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*Listener, error) {
	row := r.store.QueryRow(ctx, `
		SELECT id, address, transport_protocol, application_protocol, application_version,
		       streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json,
		       enabled, version, created_at, updated_at
		FROM listeners WHERE id = ?
	`, id)
	item, err := scanListener(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("listener_not_found", fmt.Sprintf("listener %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get listener", err)
	}
	return &item, nil
}

func (r *Repository) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Listener, bool, error) {
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	streamBytes, _ := json.Marshal(req.Streaming)

	var existingVer int64
	err := r.store.QueryRow(ctx, `SELECT version FROM listeners WHERE id = ?`, id).Scan(&existingVer)
	exists := err == nil
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, false, httpx.Internal("check listener", err)
	}
	if exists && ifMatch != nil && *ifMatch != existingVer {
		return nil, false, httpx.PreconditionFailed("version_mismatch", fmt.Sprintf("expected version %d, current is %d", *ifMatch, existingVer))
	}

	var sampling any
	if len(req.TelemetrySampling) > 0 {
		sampling = string(req.TelemetrySampling)
	}

	var row *sql.Row
	if !exists {
		row = r.store.QueryRow(ctx, `
			INSERT INTO listeners (
				id, address, transport_protocol, application_protocol, application_version,
				streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json, enabled, version
			) VALUES (?,?,?,?,?,?,?,?,?,?,1)
			RETURNING id, address, transport_protocol, application_protocol, application_version,
			          streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json,
			          enabled, version, created_at, updated_at
		`, id, req.Address, req.TransportProtocol, req.ApplicationProtocol, req.ApplicationVersion,
			string(streamBytes), req.TLSEnabled, sampling, string(req.ProtocolConfig), enabled)
	} else {
		row = r.store.QueryRow(ctx, `
			UPDATE listeners SET
				address = ?,
				transport_protocol = ?,
				application_protocol = ?,
				application_version = ?,
				streaming_json = ?,
				tls_enabled = ?,
				telemetry_sampling_json = ?,
				protocol_config_json = ?,
				enabled = ?,
				version = version + 1,
				updated_at = ?
			WHERE id = ?
			RETURNING id, address, transport_protocol, application_protocol, application_version,
			          streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json,
			          enabled, version, created_at, updated_at
		`, req.Address, req.TransportProtocol, req.ApplicationProtocol, req.ApplicationVersion,
			string(streamBytes), req.TLSEnabled, sampling, string(req.ProtocolConfig), enabled, r.store.NowArg(), id)
	}

	item, err := scanListener(row)
	if err != nil {
		return nil, false, httpx.Internal("upsert listener", err)
	}
	return &item, !exists, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	var refCount int64
	if err := r.store.QueryRow(ctx, `SELECT COUNT(*) FROM routes WHERE listener_id = ?`, id).Scan(&refCount); err != nil {
		return httpx.Internal("check listener references", err)
	}
	if refCount > 0 {
		return httpx.Conflict("listener_in_use", fmt.Sprintf("listener %q is referenced by %d route(s)", id, refCount), nil)
	}
	res, err := r.store.Exec(ctx, `DELETE FROM listeners WHERE id = ?`, id)
	if err != nil {
		return httpx.Internal("delete listener", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return httpx.NotFound("listener_not_found", fmt.Sprintf("listener %q not found", id))
	}
	return nil
}

type scanner interface {
	Scan(dest ...any) error
}

func scanListener(s scanner) (Listener, error) {
	var l Listener
	var streamRaw, samplingRaw, protoRaw json.RawMessage
	if err := s.Scan(
		&l.ID, &l.Address, &l.TransportProtocol, &l.ApplicationProtocol, &l.ApplicationVersion,
		db.ScanJSON(&streamRaw), &l.TLSEnabled, db.ScanJSON(&samplingRaw), db.ScanJSON(&protoRaw),
		&l.Enabled, &l.Version, db.ScanTime(&l.CreatedAt), db.ScanTime(&l.UpdatedAt),
	); err != nil {
		return Listener{}, err
	}
	if err := json.Unmarshal(streamRaw, &l.Streaming); err != nil || l.Streaming == nil {
		l.Streaming = []string{}
	}
	if len(samplingRaw) > 0 {
		l.TelemetrySampling = samplingRaw
	}
	if len(protoRaw) > 0 {
		l.ProtocolConfig = protoRaw
	} else {
		l.ProtocolConfig = json.RawMessage(`{}`)
	}
	return l, nil
}

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	g := v1.Group("/listeners", mw.Admin)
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
			id = httpx.NewID("lsn")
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
