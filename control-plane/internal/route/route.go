package route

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

type MatchRule struct {
	Host       *string `json:"host,omitempty"`
	Path       *string `json:"path,omitempty"`
	PathPrefix *string `json:"path_prefix,omitempty"`
	Protocol   *string `json:"protocol,omitempty"`
}

type PhasedPlugins struct {
	PreRoute     []string `json:"pre_route,omitempty"`
	PreUpstream  []string `json:"pre_upstream,omitempty"`
	PostResponse []string `json:"post_response,omitempty"`
}

type Route struct {
	ID              string          `json:"id"`
	Kind            string          `json:"kind"`
	ListenerID      string          `json:"listener_id"`
	UpstreamID      string          `json:"upstream_id"`
	Match           MatchRule       `json:"match"`
	Timeouts        json.RawMessage `json:"timeouts"`
	SessionAffinity json.RawMessage `json:"session_affinity,omitempty"`
	Plugins         PhasedPlugins   `json:"plugins"`
	Enabled         bool            `json:"enabled"`
	Version         int64           `json:"version"`
	CreatedAt       time.Time       `json:"created_at"`
	UpdatedAt       time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID              string          `json:"id,omitempty"`
	Kind            string          `json:"kind"`
	ListenerID      string          `json:"listener_id"`
	UpstreamID      string          `json:"upstream_id"`
	Match           MatchRule       `json:"match"`
	Timeouts        json.RawMessage `json:"timeouts,omitempty"`
	SessionAffinity json.RawMessage `json:"session_affinity,omitempty"`
	Plugins         PhasedPlugins   `json:"plugins"`
	Enabled         *bool           `json:"enabled,omitempty"`
}

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := httpx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Kind = strings.ToLower(strings.TrimSpace(req.Kind))
	if req.Kind == "" {
		req.Kind = "l7"
	}
	if req.Kind != "l7" && req.Kind != "l4" {
		return httpx.Validation("invalid_kind", "route kind must be 'l7' or 'l4'")
	}
	req.ListenerID = strings.TrimSpace(req.ListenerID)
	req.UpstreamID = strings.TrimSpace(req.UpstreamID)
	if req.ListenerID == "" || req.UpstreamID == "" {
		return httpx.Validation("missing_target", "listener_id and upstream_id are required")
	}

	if req.Kind == "l7" {
		hasMatch := (req.Match.Host != nil && strings.TrimSpace(*req.Match.Host) != "") ||
			(req.Match.Path != nil && strings.TrimSpace(*req.Match.Path) != "") ||
			(req.Match.PathPrefix != nil && strings.TrimSpace(*req.Match.PathPrefix) != "")
		if !hasMatch {
			return httpx.Validation("missing_match", "l7 route must declare host, path, or path_prefix")
		}
		if req.Match.Path != nil && *req.Match.Path != "" && !strings.HasPrefix(*req.Match.Path, "/") {
			return httpx.Validation("invalid_path", "match.path must start with '/'")
		}
		if req.Match.PathPrefix != nil && *req.Match.PathPrefix != "" && !strings.HasPrefix(*req.Match.PathPrefix, "/") {
			return httpx.Validation("invalid_path_prefix", "match.path_prefix must start with '/'")
		}
		if len(req.SessionAffinity) > 0 && string(req.SessionAffinity) != "null" {
			return httpx.Validation("invalid_session_affinity", "session_affinity is supported for l4 UDP routes only")
		}
	} else {
		if req.Match.Protocol == nil || strings.TrimSpace(*req.Match.Protocol) == "" {
			return httpx.Validation("missing_protocol", "l4 route requires match.protocol ('tcp' or 'udp')")
		}
		p := strings.ToLower(strings.TrimSpace(*req.Match.Protocol))
		req.Match.Protocol = &p
	}

	if len(req.Timeouts) == 0 || string(req.Timeouts) == "null" {
		req.Timeouts = json.RawMessage(`{}`)
	}
	return nil
}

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

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	g := v1.Group("/routes", mw.Admin)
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
			id = httpx.NewID("rt")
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
