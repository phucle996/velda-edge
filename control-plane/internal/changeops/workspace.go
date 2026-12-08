package changeops

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"strconv"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

func (s *Service) LoadActorWorkspace(ctx context.Context, actorID string) (syncbranch.WorkingDraft, error) {
	base, err := s.syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		return syncbranch.WorkingDraft{}, err
	}
	if strings.TrimSpace(actorID) == "" {
		return base, nil
	}
	rows, err := s.store.Query(ctx, `
		SELECT mode, payload_json
		FROM change_commits
		WHERE author_id = ? AND merged_pr_id IS NULL
		ORDER BY created_at ASC, id ASC
	`, actorID)
	if err != nil {
		return syncbranch.WorkingDraft{}, errx.Internal("load actor commits", err)
	}
	defer func() { _ = rows.Close() }()

	var parts []commitPayloadPart
	for rows.Next() {
		var p commitPayloadPart
		if err := rows.Scan(&p.Mode, db.ScanJSON(&p.Payload)); err != nil {
			return syncbranch.WorkingDraft{}, errx.Internal("scan actor commit", err)
		}
		parts = append(parts, p)
	}
	if len(parts) == 0 {
		return base, nil
	}
	merged := mergeCommitPayloads(parts)
	return applyImportToWorkingDraft(base, merged, s.secrets)
}

func (s *Service) stageCommit(ctx context.Context, actor user.Actor, message string, req configops.ImportRequest) (*Commit, error) {
	req.Mode = "merge"
	raw, err := json.Marshal(req)
	if err != nil {
		return nil, errx.Internal("marshal commit payload", err)
	}
	return s.CreateCommit(ctx, actor, message, "merge", raw)
}

func (s *Service) StageImportCommit(ctx context.Context, actor user.Actor, req configops.ImportRequest) (string, error) {
	mode := strings.ToLower(strings.TrimSpace(req.Mode))
	if mode == "" {
		mode = "merge"
	}
	raw, err := json.Marshal(req)
	if err != nil {
		return "", errx.Internal("marshal import commit payload", err)
	}
	cmt, err := s.CreateCommit(ctx, actor, fmt.Sprintf("import config bundle (mode=%s)", mode), mode, raw)
	if err != nil {
		return "", err
	}
	return cmt.ID, nil
}

func RegisterResourceRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	w := &workspaceHandler{svc: svc}

	lsn := v1.Group("/listeners", mw.Admin)
	lsn.GET("", mw.Perm("listeners:read"), w.listListeners)
	lsn.GET("/:id", mw.Perm("listeners:read"), w.getListener)
	lsn.POST("", mw.Perm("listeners:write"), w.createListener)
	lsn.PUT("/:id", mw.Perm("listeners:write"), w.upsertListener)
	lsn.DELETE("/:id", mw.Perm("listeners:write"), w.deleteListener)

	ups := v1.Group("/upstreams", mw.Admin)
	ups.GET("", mw.Perm("upstreams:read"), w.listUpstreams)
	ups.GET("/:id", mw.Perm("upstreams:read"), w.getUpstream)
	ups.POST("", mw.Perm("upstreams:write"), w.createUpstream)
	ups.PUT("/:id", mw.Perm("upstreams:write"), w.upsertUpstream)
	ups.DELETE("/:id", mw.Perm("upstreams:write"), w.deleteUpstream)

	rt := v1.Group("/routes", mw.Admin)
	rt.GET("", mw.Perm("routes:read"), w.listRoutes)
	rt.GET("/:id", mw.Perm("routes:read"), w.getRoute)
	rt.POST("", mw.Perm("routes:write"), w.createRoute)
	rt.PUT("/:id", mw.Perm("routes:write"), w.upsertRoute)
	rt.DELETE("/:id", mw.Perm("routes:write"), w.deleteRoute)

	plg := v1.Group("/plugins", mw.Admin)
	plg.GET("/catalog", mw.Perm("plugins:read"), func(c *gin.Context) {
		c.JSON(http.StatusOK, gin.H{"items": plugin.Catalog, "total": len(plugin.Catalog)})
	})
	plg.GET("", mw.Perm("plugins:read"), w.listPlugins)
	plg.GET("/:id", mw.Perm("plugins:read"), w.getPlugin)
	plg.POST("", mw.Perm("plugins:write"), w.createPlugin)
	plg.PUT("/:id", mw.Perm("plugins:write"), w.upsertPlugin)
	plg.DELETE("/:id", mw.Perm("plugins:write"), w.deletePlugin)

	tlsGrp := v1.Group("/tls", mw.Admin)
	tlsGrp.GET("", mw.Perm("tls:read"), w.listTLS)
	tlsGrp.GET("/:id", mw.Perm("tls:read"), w.getTLS)
	tlsGrp.POST("", mw.Perm("tls:write"), w.createTLS)
	tlsGrp.PUT("/:id", mw.Perm("tls:write"), w.upsertTLS)
	tlsGrp.DELETE("/:id", mw.Perm("tls:write"), w.deleteTLS)

	etpGrp := v1.Group("/etps", mw.Admin)
	etpGrp.GET("/catalog", mw.Perm("etp:read"), func(c *gin.Context) {
		c.JSON(http.StatusOK, gin.H{"items": etp.Catalog, "total": len(etp.Catalog)})
	})
	etpGrp.GET("", mw.Perm("etp:read"), w.listETPs)
	etpGrp.GET("/:id", mw.Perm("etp:read"), w.getETP)
	etpGrp.POST("", mw.Perm("etp:write"), w.createETP)
	etpGrp.PUT("/:id", mw.Perm("etp:write"), w.upsertETP)
	etpGrp.DELETE("/:id", mw.Perm("etp:write"), w.deleteETP)
}

type workspaceHandler struct {
	svc *Service
}

func parseListParams(c *gin.Context) (limit, offset int, enabled *bool, err error) {
	limit, offset = 100, 0
	if raw := strings.TrimSpace(c.Query("limit")); raw != "" {
		n, convErr := strconv.Atoi(raw)
		if convErr != nil || n < 1 || n > 500 {
			return 0, 0, nil, errx.Validation("invalid_limit", "limit must be an integer between 1 and 500")
		}
		limit = n
	}
	if raw := strings.TrimSpace(c.Query("offset")); raw != "" {
		n, convErr := strconv.Atoi(raw)
		if convErr != nil || n < 0 {
			return 0, 0, nil, errx.Validation("invalid_offset", "offset must be a non-negative integer")
		}
		offset = n
	}
	if raw := strings.TrimSpace(c.Query("enabled")); raw != "" {
		switch strings.ToLower(raw) {
		case "true", "1":
			t := true
			enabled = &t
		case "false", "0":
			f := false
			enabled = &f
		default:
			return 0, 0, nil, errx.Validation("invalid_enabled_filter", "enabled filter must be true or false")
		}
	}
	return limit, offset, enabled, nil
}

func paginateSlice[T any](items []T, limit, offset int) ([]T, int) {
	total := len(items)
	if offset >= total {
		return []T{}, total
	}
	end := offset + limit
	if end > total {
		end = total
	}
	return items[offset:end], total
}

func commitMessageHeader(c *gin.Context, fallback string) string {
	if msg := strings.TrimSpace(c.GetHeader("X-Commit-Message")); len(msg) >= 2 && len(msg) <= 200 {
		return msg
	}
	return fallback
}

// --- Listeners ---

func (w *workspaceHandler) listListeners(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	filtered := make([]listener.Listener, 0, len(ws.Listeners))
	for _, it := range ws.Listeners {
		if enabled != nil && it.Enabled != *enabled {
			continue
		}
		filtered = append(filtered, it)
	}
	page, total := paginateSlice(filtered, limit, offset)
	c.JSON(http.StatusOK, gin.H{"items": page, "total": total})
}

func (w *workspaceHandler) getListener(c *gin.Context) {
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	id := c.Param("id")
	for _, it := range ws.Listeners {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(http.StatusOK, it)
			return
		}
	}
	errx.Write(c, errx.NotFound("listener_not_found", fmt.Sprintf("listener %q not found", id)))
}

func (w *workspaceHandler) createListener(c *gin.Context) {
	var req listener.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if err := listener.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.saveListener(c, id, req, true)
}

func (w *workspaceHandler) upsertListener(c *gin.Context) {
	var req listener.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if err := listener.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.saveListener(c, id, req, false)
}

func (w *workspaceHandler) saveListener(c *gin.Context, id string, req listener.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	action := "update"
	code := http.StatusOK
	if isCreate {
		action = "create"
		code = http.StatusCreated
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s listener %s", action, id)), configops.ImportRequest{
		Listeners: []listener.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	for _, it := range ws.Listeners {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(code, it)
			return
		}
	}
	c.JSON(code, req)
}

func (w *workspaceHandler) deleteListener(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	found := false
	for _, it := range ws.Listeners {
		if it.ID == id {
			found = true
			break
		}
	}
	if !found {
		errx.Write(c, errx.NotFound("listener_not_found", fmt.Sprintf("listener %q not found", id)))
		return
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete listener %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{Listeners: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}

// --- Upstreams ---

func redactUpstream(it upstream.Upstream) upstream.Upstream {
	if len(it.TLS) > 0 {
		it.TLS = secretbox.RedactJSON(it.TLS, secretbox.TLSSecretKeys)
	}
	return it
}

func (w *workspaceHandler) listUpstreams(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	filtered := make([]upstream.Upstream, 0, len(ws.Upstreams))
	for _, it := range ws.Upstreams {
		if enabled != nil && it.Enabled != *enabled {
			continue
		}
		filtered = append(filtered, redactUpstream(it))
	}
	page, total := paginateSlice(filtered, limit, offset)
	c.JSON(http.StatusOK, gin.H{"items": page, "total": total})
}

func (w *workspaceHandler) getUpstream(c *gin.Context) {
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	id := c.Param("id")
	for _, it := range ws.Upstreams {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(http.StatusOK, redactUpstream(it))
			return
		}
	}
	errx.Write(c, errx.NotFound("upstream_not_found", fmt.Sprintf("upstream %q not found", id)))
}

func (w *workspaceHandler) createUpstream(c *gin.Context) {
	var req upstream.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if err := upstream.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.saveUpstream(c, id, req, true)
}

func (w *workspaceHandler) upsertUpstream(c *gin.Context) {
	var req upstream.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if err := upstream.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.saveUpstream(c, id, req, false)
}

func (w *workspaceHandler) saveUpstream(c *gin.Context, id string, req upstream.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	wsPrev, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	var existingTLS json.RawMessage
	for _, it := range wsPrev.Upstreams {
		if it.ID == id {
			existingTLS = it.TLS
			break
		}
	}
	if sealedTLS, sealErr := w.svc.secrets.SealJSON(req.TLS, existingTLS, secretbox.TLSSecretKeys); sealErr != nil {
		errx.Write(c, errx.Internal("seal upstream tls", sealErr))
		return
	} else {
		req.TLS = sealedTLS
	}
	action := "update"
	code := http.StatusOK
	if isCreate {
		action = "create"
		code = http.StatusCreated
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s upstream %s", action, id)), configops.ImportRequest{
		Upstreams: []upstream.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	for _, it := range ws.Upstreams {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(code, redactUpstream(it))
			return
		}
	}
	c.JSON(code, req)
}

func (w *workspaceHandler) deleteUpstream(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	found := false
	for _, it := range ws.Upstreams {
		if it.ID == id {
			found = true
			break
		}
	}
	if !found {
		errx.Write(c, errx.NotFound("upstream_not_found", fmt.Sprintf("upstream %q not found", id)))
		return
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete upstream %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{Upstreams: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}

// --- Routes ---

func (w *workspaceHandler) listRoutes(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	filtered := make([]route.Route, 0, len(ws.Routes))
	for _, it := range ws.Routes {
		if enabled != nil && it.Enabled != *enabled {
			continue
		}
		filtered = append(filtered, it)
	}
	page, total := paginateSlice(filtered, limit, offset)
	c.JSON(http.StatusOK, gin.H{"items": page, "total": total})
}

func (w *workspaceHandler) getRoute(c *gin.Context) {
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	id := c.Param("id")
	for _, it := range ws.Routes {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(http.StatusOK, it)
			return
		}
	}
	errx.Write(c, errx.NotFound("route_not_found", fmt.Sprintf("route %q not found", id)))
}

func (w *workspaceHandler) createRoute(c *gin.Context) {
	var req route.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if err := route.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.saveRoute(c, id, req, true)
}

func (w *workspaceHandler) upsertRoute(c *gin.Context) {
	var req route.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if err := route.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.saveRoute(c, id, req, false)
}

func (w *workspaceHandler) saveRoute(c *gin.Context, id string, req route.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	action := "update"
	code := http.StatusOK
	if isCreate {
		action = "create"
		code = http.StatusCreated
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s route %s", action, id)), configops.ImportRequest{
		Routes: []route.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	for _, it := range ws.Routes {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(code, it)
			return
		}
	}
	c.JSON(code, req)
}

func (w *workspaceHandler) deleteRoute(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	found := false
	for _, it := range ws.Routes {
		if it.ID == id {
			found = true
			break
		}
	}
	if !found {
		errx.Write(c, errx.NotFound("route_not_found", fmt.Sprintf("route %q not found", id)))
		return
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete route %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{Routes: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}

// --- Plugins ---

func redactPlugin(it plugin.Plugin) plugin.Plugin {
	if len(it.Config) > 0 {
		it.Config = secretbox.RedactJSON(it.Config, secretbox.PluginSecretKeys(it.Kind))
	}
	return it
}

func (w *workspaceHandler) listPlugins(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	filtered := make([]plugin.Plugin, 0, len(ws.Plugins))
	for _, it := range ws.Plugins {
		if enabled != nil && it.Enabled != *enabled {
			continue
		}
		filtered = append(filtered, redactPlugin(it))
	}
	page, total := paginateSlice(filtered, limit, offset)
	c.JSON(http.StatusOK, gin.H{"items": page, "total": total})
}

func (w *workspaceHandler) getPlugin(c *gin.Context) {
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	id := c.Param("id")
	for _, it := range ws.Plugins {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(http.StatusOK, redactPlugin(it))
			return
		}
	}
	errx.Write(c, errx.NotFound("plugin_not_found", fmt.Sprintf("plugin %q not found", id)))
}

func (w *workspaceHandler) createPlugin(c *gin.Context) {
	var req plugin.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if _, err := plugin.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.savePlugin(c, id, req, true)
}

func (w *workspaceHandler) upsertPlugin(c *gin.Context) {
	var req plugin.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if _, err := plugin.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.savePlugin(c, id, req, false)
}

func (w *workspaceHandler) savePlugin(c *gin.Context, id string, req plugin.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	wsPrev, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	var existingCfg json.RawMessage
	for _, it := range wsPrev.Plugins {
		if it.ID == id {
			existingCfg = it.Config
			break
		}
	}
	if sealedCfg, sealErr := w.svc.secrets.SealJSON(req.Config, existingCfg, secretbox.PluginSecretKeys(req.Kind)); sealErr != nil {
		errx.Write(c, errx.Internal("seal plugin config", sealErr))
		return
	} else {
		req.Config = sealedCfg
	}
	action := "update"
	code := http.StatusOK
	if isCreate {
		action = "create"
		code = http.StatusCreated
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s plugin %s", action, id)), configops.ImportRequest{
		Plugins: []plugin.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	for _, it := range ws.Plugins {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(code, redactPlugin(it))
			return
		}
	}
	c.JSON(code, req)
}

func (w *workspaceHandler) deletePlugin(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	found := false
	for _, it := range ws.Plugins {
		if it.ID == id {
			found = true
			break
		}
	}
	if !found {
		errx.Write(c, errx.NotFound("plugin_not_found", fmt.Sprintf("plugin %q not found", id)))
		return
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete plugin %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{Plugins: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}

// --- TLS ---

func (w *workspaceHandler) listTLS(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	filtered := make([]tlspkg.Profile, 0, len(ws.TLS))
	for _, it := range ws.TLS {
		if enabled != nil && it.Enabled != *enabled {
			continue
		}
		filtered = append(filtered, tlspkg.Redact(it))
	}
	page, total := paginateSlice(filtered, limit, offset)
	c.JSON(http.StatusOK, gin.H{"items": page, "total": total})
}

func (w *workspaceHandler) getTLS(c *gin.Context) {
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	id := c.Param("id")
	for _, it := range ws.TLS {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(http.StatusOK, tlspkg.Redact(it))
			return
		}
	}
	errx.Write(c, errx.NotFound("tls_not_found", fmt.Sprintf("tls profile %q not found", id)))
}

func (w *workspaceHandler) createTLS(c *gin.Context) {
	var req tlspkg.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if err := tlspkg.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.saveTLS(c, id, req, true)
}

func (w *workspaceHandler) upsertTLS(c *gin.Context) {
	var req tlspkg.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if err := tlspkg.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.saveTLS(c, id, req, false)
}

func (w *workspaceHandler) saveTLS(c *gin.Context, id string, req tlspkg.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	wsPrev, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	var existingKey string
	for _, it := range wsPrev.TLS {
		if it.ID == id {
			existingKey = it.KeyPEM
			break
		}
	}
	if sealedKey, sealErr := w.svc.secrets.SealString(req.KeyPEM, existingKey); sealErr != nil {
		errx.Write(c, errx.Internal("seal tls key", sealErr))
		return
	} else {
		req.KeyPEM = sealedKey
	}
	action := "update"
	code := http.StatusOK
	if isCreate {
		action = "create"
		code = http.StatusCreated
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s tls %s", action, id)), configops.ImportRequest{
		TLS: []tlspkg.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	for _, it := range ws.TLS {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(code, tlspkg.Redact(it))
			return
		}
	}
	c.JSON(code, req)
}

func (w *workspaceHandler) deleteTLS(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	found := false
	for _, it := range ws.TLS {
		if it.ID == id {
			found = true
			break
		}
	}
	if !found {
		errx.Write(c, errx.NotFound("tls_not_found", fmt.Sprintf("tls profile %q not found", id)))
		return
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete tls %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{TLS: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}

// --- ETPs ---

func redactETP(it etp.ETP) etp.ETP {
	if len(it.TLS) > 0 {
		it.TLS = secretbox.RedactJSON(it.TLS, secretbox.TLSSecretKeys)
	}
	if len(it.Settings) > 0 {
		it.Settings = secretbox.RedactJSON(it.Settings, secretbox.ETPSecretKeys)
	}
	return it
}

func (w *workspaceHandler) listETPs(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	filtered := make([]etp.ETP, 0, len(ws.ETPs))
	for _, it := range ws.ETPs {
		if enabled != nil && it.Enabled != *enabled {
			continue
		}
		filtered = append(filtered, redactETP(it))
	}
	page, total := paginateSlice(filtered, limit, offset)
	c.JSON(http.StatusOK, gin.H{"items": page, "total": total})
}

func (w *workspaceHandler) getETP(c *gin.Context) {
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	id := c.Param("id")
	for _, it := range ws.ETPs {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(http.StatusOK, redactETP(it))
			return
		}
	}
	errx.Write(c, errx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", id)))
}

func (w *workspaceHandler) createETP(c *gin.Context) {
	var req etp.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if err := etp.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.saveETP(c, id, req, true)
}

func (w *workspaceHandler) upsertETP(c *gin.Context) {
	var req etp.UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if err := etp.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	w.saveETP(c, id, req, false)
}

func (w *workspaceHandler) saveETP(c *gin.Context, id string, req etp.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	wsPrev, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	var existingTLS, existingSettings json.RawMessage
	for _, it := range wsPrev.ETPs {
		if it.ID == id {
			existingTLS = it.TLS
			existingSettings = it.Settings
			break
		}
	}
	if sealedTLS, sealErr := w.svc.secrets.SealJSON(req.TLS, existingTLS, secretbox.TLSSecretKeys); sealErr != nil {
		errx.Write(c, errx.Internal("seal etp tls", sealErr))
		return
	} else {
		req.TLS = sealedTLS
	}
	if sealedSettings, sealErr := w.svc.secrets.SealJSON(req.Settings, existingSettings, secretbox.ETPSecretKeys); sealErr != nil {
		errx.Write(c, errx.Internal("seal etp settings", sealErr))
		return
	} else {
		req.Settings = sealedSettings
	}
	action := "update"
	code := http.StatusOK
	if isCreate {
		action = "create"
		code = http.StatusCreated
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s etp %s", action, id)), configops.ImportRequest{
		ETPs: []etp.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	for _, it := range ws.ETPs {
		if it.ID == id {
			c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
			c.JSON(code, redactETP(it))
			return
		}
	}
	c.JSON(code, req)
}

func (w *workspaceHandler) deleteETP(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := w.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	found := false
	for _, it := range ws.ETPs {
		if it.ID == id {
			found = true
			break
		}
	}
	if !found {
		errx.Write(c, errx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", id)))
		return
	}
	cmt, err := w.svc.stageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete etp %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{ETPs: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}
