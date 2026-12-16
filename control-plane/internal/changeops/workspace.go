package changeops

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/container"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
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

func RegisterResourceRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	resTimeout := middleware.WithTimeout(15 * time.Second)
	lsn := v1.Group("/listeners", resTimeout, mw.Admin)
	lsn.GET("", mw.Perm("listeners:read"), listHandler(svc, func(ws syncbranch.WorkingDraft) []listener.Listener { return ws.Listeners }, func(v listener.Listener) bool { return v.Enabled }, nil))
	lsn.GET("/:id", mw.Perm("listeners:read"), getHandler(svc, "listener", func(ws syncbranch.WorkingDraft) []listener.Listener { return ws.Listeners }, func(v listener.Listener) (string, int64) { return v.ID, v.Version }, nil))
	lsn.POST("", mw.Perm("listeners:write"), svc.saveListener(true))
	lsn.PUT("/:id", mw.Perm("listeners:write"), svc.saveListener(false))
	lsn.DELETE("/:id", mw.Perm("listeners:write"), deleteHandler(svc, "listener", func(ws syncbranch.WorkingDraft) []listener.Listener { return ws.Listeners }, func(v listener.Listener) string { return v.ID }, func(id string) *configops.ResourceDeletes { return &configops.ResourceDeletes{Listeners: []string{id}} }))

	ups := v1.Group("/upstreams", resTimeout, mw.Admin)
	ups.GET("", mw.Perm("upstreams:read"), listHandler(svc, func(ws syncbranch.WorkingDraft) []upstream.Upstream { return ws.Upstreams }, func(v upstream.Upstream) bool { return v.Enabled }, upstream.Redact))
	ups.GET("/:id", mw.Perm("upstreams:read"), getHandler(svc, "upstream", func(ws syncbranch.WorkingDraft) []upstream.Upstream { return ws.Upstreams }, func(v upstream.Upstream) (string, int64) { return v.ID, v.Version }, upstream.Redact))
	ups.POST("", mw.Perm("upstreams:write"), svc.saveUpstream(true))
	ups.PUT("/:id", mw.Perm("upstreams:write"), svc.saveUpstream(false))
	ups.DELETE("/:id", mw.Perm("upstreams:write"), deleteHandler(svc, "upstream", func(ws syncbranch.WorkingDraft) []upstream.Upstream { return ws.Upstreams }, func(v upstream.Upstream) string { return v.ID }, func(id string) *configops.ResourceDeletes { return &configops.ResourceDeletes{Upstreams: []string{id}} }))

	ctr := v1.Group("/containers", resTimeout, mw.Admin)
	ctr.GET("", mw.Perm("containers:read"), listHandler(svc, func(ws syncbranch.WorkingDraft) []container.Container { return ws.Containers }, func(v container.Container) bool { return v.Enabled }, container.Redact))
	ctr.GET("/items/:id", mw.Perm("containers:read"), getHandler(svc, "container", func(ws syncbranch.WorkingDraft) []container.Container { return ws.Containers }, func(v container.Container) (string, int64) { return v.ID, v.Version }, container.Redact))
	ctr.POST("", mw.Perm("containers:write"), svc.saveContainer(true))
	ctr.PUT("/items/:id", mw.Perm("containers:write"), svc.saveContainer(false))
	ctr.DELETE("/items/:id", mw.Perm("containers:write"), deleteHandler(svc, "container", func(ws syncbranch.WorkingDraft) []container.Container { return ws.Containers }, func(v container.Container) string { return v.ID }, func(id string) *configops.ResourceDeletes { return &configops.ResourceDeletes{Containers: []string{id}} }))

	rt := v1.Group("/routes", resTimeout, mw.Admin)
	rt.GET("", mw.Perm("routes:read"), listHandler(svc, func(ws syncbranch.WorkingDraft) []route.Route { return ws.Routes }, func(v route.Route) bool { return v.Enabled }, nil))
	rt.GET("/:id", mw.Perm("routes:read"), getHandler(svc, "route", func(ws syncbranch.WorkingDraft) []route.Route { return ws.Routes }, func(v route.Route) (string, int64) { return v.ID, v.Version }, nil))
	rt.POST("", mw.Perm("routes:write"), svc.saveRoute(true))
	rt.PUT("/:id", mw.Perm("routes:write"), svc.saveRoute(false))
	rt.DELETE("/:id", mw.Perm("routes:write"), deleteHandler(svc, "route", func(ws syncbranch.WorkingDraft) []route.Route { return ws.Routes }, func(v route.Route) string { return v.ID }, func(id string) *configops.ResourceDeletes { return &configops.ResourceDeletes{Routes: []string{id}} }))

	plg := v1.Group("/plugins", resTimeout, mw.Admin)
	plg.GET("/catalog", mw.Perm("plugins:read"), func(c *gin.Context) {
		c.JSON(http.StatusOK, gin.H{"items": plugin.Catalog, "total": len(plugin.Catalog)})
	})
	plg.GET("", mw.Perm("plugins:read"), listHandler(svc, func(ws syncbranch.WorkingDraft) []plugin.Plugin { return ws.Plugins }, func(v plugin.Plugin) bool { return v.Enabled }, plugin.Redact))
	plg.GET("/:id", mw.Perm("plugins:read"), getHandler(svc, "plugin", func(ws syncbranch.WorkingDraft) []plugin.Plugin { return ws.Plugins }, func(v plugin.Plugin) (string, int64) { return v.ID, v.Version }, plugin.Redact))
	plg.POST("", mw.Perm("plugins:write"), svc.savePlugin(true))
	plg.PUT("/:id", mw.Perm("plugins:write"), svc.savePlugin(false))
	plg.DELETE("/:id", mw.Perm("plugins:write"), deleteHandler(svc, "plugin", func(ws syncbranch.WorkingDraft) []plugin.Plugin { return ws.Plugins }, func(v plugin.Plugin) string { return v.ID }, func(id string) *configops.ResourceDeletes { return &configops.ResourceDeletes{Plugins: []string{id}} }))

	tlsGrp := v1.Group("/tls", resTimeout, mw.Admin)
	tlsGrp.GET("", mw.Perm("tls:read"), listHandler(svc, func(ws syncbranch.WorkingDraft) []tlspkg.Profile { return ws.TLS }, func(v tlspkg.Profile) bool { return v.Enabled }, tlspkg.Redact))
	tlsGrp.GET("/:id", mw.Perm("tls:read"), getHandler(svc, "tls", func(ws syncbranch.WorkingDraft) []tlspkg.Profile { return ws.TLS }, func(v tlspkg.Profile) (string, int64) { return v.ID, v.Version }, tlspkg.Redact))
	tlsGrp.POST("", mw.Perm("tls:write"), svc.saveTLS(true))
	tlsGrp.PUT("/:id", mw.Perm("tls:write"), svc.saveTLS(false))
	tlsGrp.DELETE("/:id", mw.Perm("tls:write"), deleteHandler(svc, "tls", func(ws syncbranch.WorkingDraft) []tlspkg.Profile { return ws.TLS }, func(v tlspkg.Profile) string { return v.ID }, func(id string) *configops.ResourceDeletes { return &configops.ResourceDeletes{TLS: []string{id}} }))

	etpGrp := v1.Group("/etps", resTimeout, mw.Admin)
	etpGrp.GET("/catalog", mw.Perm("etp:read"), func(c *gin.Context) {
		c.JSON(http.StatusOK, gin.H{"items": etp.Catalog, "total": len(etp.Catalog)})
	})
	etpGrp.GET("", mw.Perm("etp:read"), svc.listETPs())
	etpGrp.GET("/:id", mw.Perm("etp:read"), svc.getETP())
	etpGrp.POST("", mw.Perm("etp:write"), svc.saveETP(true))
	etpGrp.PUT("/:id", mw.Perm("etp:write"), svc.saveETP(false))
	etpGrp.POST("/:id/rotate-key", mw.Perm("etp:write"), svc.rotateETPKey())
	etpGrp.POST("/:id/transfer", mw.Perm("etp:write"), svc.transferETP())
	etpGrp.DELETE("/:id", mw.Perm("etp:write"), svc.deleteETP())
}

func (s *Service) loadActorWorkspace(ctx context.Context, actorID string) (syncbranch.WorkingDraft, error) {
	base, err := s.syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		return syncbranch.WorkingDraft{}, err
	}
	if strings.TrimSpace(actorID) == "" {
		return base, nil
	}
	parts, err := s.repo.LoadActorCommitParts(ctx, actorID)
	if err != nil {
		return syncbranch.WorkingDraft{}, err
	}
	if len(parts) == 0 {
		return base, nil
	}
	return s.repo.ApplyImportToWorkingDraft(base, mergeCommitPayloads(parts), parts[len(parts)-1].CreatedAt)
}

func (s *Service) stageResourceCommit(ctx context.Context, actor user.Actor, message string, req configops.ImportRequest) (*Commit, error) {
	req.Mode = "merge"
	raw, err := json.Marshal(req)
	if err != nil {
		return nil, errx.Internal("marshal commit payload", err)
	}
	return s.createCommit(ctx, actor, message, "merge", raw)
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

func commitMessageHeader(c *gin.Context, fallback string) string {
	if msg := strings.TrimSpace(c.GetHeader("X-Commit-Message")); len(msg) >= 2 && len(msg) <= 200 {
		return msg
	}
	return fallback
}

func listHandler[T any](svc *Service, pick func(syncbranch.WorkingDraft) []T, isEnabled func(T) bool, redact func(T) T) gin.HandlerFunc {
	return func(c *gin.Context) {
		limit, offset, enabled, err := parseListParams(c)
		if err != nil {
			errx.Write(c, err)
			return
		}
		ws, err := svc.loadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		src := pick(ws)
		filtered := make([]T, 0, len(src))
		for _, it := range src {
			if enabled != nil && isEnabled(it) != *enabled {
				continue
			}
			if redact != nil {
				it = redact(it)
			}
			filtered = append(filtered, it)
		}
		total := len(filtered)
		if offset >= total {
			c.JSON(http.StatusOK, gin.H{"items": []T{}, "total": total})
			return
		}
		end := min(offset+limit, total)
		c.JSON(http.StatusOK, gin.H{"items": filtered[offset:end], "total": total})
	}
}

func getHandler[T any](svc *Service, domain string, pick func(syncbranch.WorkingDraft) []T, meta func(T) (string, int64), redact func(T) T) gin.HandlerFunc {
	return func(c *gin.Context) {
		ws, err := svc.loadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		id := c.Param("id")
		for _, it := range pick(ws) {
			if itemID, ver := meta(it); itemID == id {
				if redact != nil {
					it = redact(it)
				}
				c.Header("ETag", `"`+strconv.FormatInt(ver, 10)+`"`)
				c.JSON(http.StatusOK, it)
				return
			}
		}
		errx.Write(c, errx.NotFound(domain+"_not_found", fmt.Sprintf("%s %q not found", domain, id)))
	}
}

func deleteHandler[T any](svc *Service, domain string, pick func(syncbranch.WorkingDraft) []T, idOf func(T) string, buildDelete func(string) *configops.ResourceDeletes) gin.HandlerFunc {
	return func(c *gin.Context) {
		actor := user.ActorFromContext(c)
		id := strings.TrimSpace(c.Param("id"))
		ws, err := svc.loadActorWorkspace(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		found := false
		for _, it := range pick(ws) {
			if idOf(it) == id {
				found = true
				break
			}
		}
		if !found {
			errx.Write(c, errx.NotFound(domain+"_not_found", fmt.Sprintf("%s %q not found", domain, id)))
			return
		}
		cmt, err := svc.stageResourceCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete %s %s", domain, id)), configops.ImportRequest{
			Deletes: buildDelete(id),
		})
		if err != nil {
			errx.Write(c, err)
			return
		}
		c.Header("X-Velda-Commit-ID", cmt.ID)
		c.Status(http.StatusNoContent)
	}
}

func writeSaved[T any](c *gin.Context, svc *Service, actorID, id, commitID string, code int, pick func(syncbranch.WorkingDraft) []T, meta func(T) (string, int64), redact func(T) T, fallback any) {
	ws, err := svc.loadActorWorkspace(c.Request.Context(), actorID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", commitID)
	for _, it := range pick(ws) {
		if itemID, ver := meta(it); itemID == id {
			if redact != nil {
				it = redact(it)
			}
			c.Header("ETag", `"`+strconv.FormatInt(ver, 10)+`"`)
			c.JSON(code, it)
			return
		}
	}
	c.JSON(code, fallback)
}

func saveMeta(isCreate bool) (action string, code int) {
	if isCreate {
		return "create", http.StatusCreated
	}
	return "update", http.StatusOK
}

func (s *Service) saveListener(isCreate bool) gin.HandlerFunc {
	return func(c *gin.Context) {
		var req listener.UpsertRequest
		if err := errx.DecodeJSON(c, &req); err != nil {
			errx.Write(c, err)
			return
		}
		id := strings.TrimSpace(req.ID)
		if !isCreate {
			id = strings.TrimSpace(c.Param("id"))
		}
		if err := listener.ValidateAndNormalize(id, &req); err != nil {
			errx.Write(c, err)
			return
		}
		req.ID = id
		actor := user.ActorFromContext(c)
		wsPrev, err := s.loadActorWorkspace(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		reqEnabled := req.Enabled == nil || *req.Enabled
		for _, it := range wsPrev.Listeners {
			if isCreate && it.ID == id {
				errx.Write(c, errx.Conflict("duplicate_listener_id", fmt.Sprintf("listener %q already exists", id), nil))
				return
			}
			if it.ID != id && reqEnabled && it.Enabled && listener.SocketTransport(it.Protocol) == listener.SocketTransport(req.Protocol) && listener.AddressesOverlap(it.Address, req.Address) {
				errx.Write(c, errx.Conflict("listener_port_conflict", fmt.Sprintf("bind address %s://%s conflicts with listener %q (%s://%s)", listener.SocketTransport(req.Protocol), req.Address, it.ID, listener.SocketTransport(it.Protocol), it.Address), nil))
				return
			}
		}
		action, code := saveMeta(isCreate)
		cmt, err := s.stageResourceCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s listener %s", action, id)), configops.ImportRequest{
			Listeners: []listener.UpsertRequest{req},
		})
		if err != nil {
			errx.Write(c, err)
			return
		}
		writeSaved(c, s, actor.ID, id, cmt.ID, code, func(ws syncbranch.WorkingDraft) []listener.Listener { return ws.Listeners }, func(v listener.Listener) (string, int64) { return v.ID, v.Version }, nil, req)
	}
}

func (s *Service) saveUpstream(isCreate bool) gin.HandlerFunc {
	return func(c *gin.Context) {
		var req upstream.UpsertRequest
		if err := errx.DecodeJSON(c, &req); err != nil {
			errx.Write(c, err)
			return
		}
		id := strings.TrimSpace(req.ID)
		if !isCreate {
			id = strings.TrimSpace(c.Param("id"))
		}
		if err := upstream.ValidateAndNormalize(id, &req); err != nil {
			errx.Write(c, err)
			return
		}
		req.ID = id
		actor := user.ActorFromContext(c)
		wsPrev, err := s.loadActorWorkspace(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		if isCreate {
			for _, it := range wsPrev.Upstreams {
				if it.ID == id {
					errx.Write(c, errx.Conflict("duplicate_upstream_id", fmt.Sprintf("upstream %q already exists", id), nil))
					return
				}
			}
		}
		imp := configops.ImportRequest{Upstreams: []upstream.UpsertRequest{req}}
		if err := s.repo.SealResourceImport(wsPrev, &imp); err != nil {
			errx.Write(c, err)
			return
		}
		action, code := saveMeta(isCreate)
		cmt, err := s.stageResourceCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s upstream %s", action, id)), imp)
		if err != nil {
			errx.Write(c, err)
			return
		}
		writeSaved(c, s, actor.ID, id, cmt.ID, code, func(ws syncbranch.WorkingDraft) []upstream.Upstream { return ws.Upstreams }, func(v upstream.Upstream) (string, int64) { return v.ID, v.Version }, upstream.Redact, req)
	}
}

func (s *Service) saveRoute(isCreate bool) gin.HandlerFunc {
	return func(c *gin.Context) {
		var req route.UpsertRequest
		if err := errx.DecodeJSON(c, &req); err != nil {
			errx.Write(c, err)
			return
		}
		id := strings.TrimSpace(req.ID)
		if !isCreate {
			id = strings.TrimSpace(c.Param("id"))
		}
		if err := route.ValidateAndNormalize(id, &req); err != nil {
			errx.Write(c, err)
			return
		}
		req.ID = id
		actor := user.ActorFromContext(c)
		if isCreate {
			wsPrev, err := s.loadActorWorkspace(c.Request.Context(), actor.ID)
			if err != nil {
				errx.Write(c, err)
				return
			}
			for _, it := range wsPrev.Routes {
				if it.ID == id {
					errx.Write(c, errx.Conflict("duplicate_route_id", fmt.Sprintf("route %q already exists", id), nil))
					return
				}
			}
		}
		action, code := saveMeta(isCreate)
		cmt, err := s.stageResourceCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s route %s", action, id)), configops.ImportRequest{
			Routes: []route.UpsertRequest{req},
		})
		if err != nil {
			errx.Write(c, err)
			return
		}
		writeSaved(c, s, actor.ID, id, cmt.ID, code, func(ws syncbranch.WorkingDraft) []route.Route { return ws.Routes }, func(v route.Route) (string, int64) { return v.ID, v.Version }, nil, req)
	}
}

func (s *Service) savePlugin(isCreate bool) gin.HandlerFunc {
	return func(c *gin.Context) {
		var req plugin.UpsertRequest
		if err := errx.DecodeJSON(c, &req); err != nil {
			errx.Write(c, err)
			return
		}
		id := strings.TrimSpace(req.ID)
		if !isCreate {
			id = strings.TrimSpace(c.Param("id"))
		}
		if _, err := plugin.ValidateAndNormalize(id, &req); err != nil {
			errx.Write(c, err)
			return
		}
		req.ID = id
		actor := user.ActorFromContext(c)
		wsPrev, err := s.loadActorWorkspace(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		if isCreate {
			for _, it := range wsPrev.Plugins {
				if it.ID == id {
					errx.Write(c, errx.Conflict("duplicate_plugin_id", fmt.Sprintf("plugin %q already exists", id), nil))
					return
				}
			}
		}
		imp := configops.ImportRequest{Plugins: []plugin.UpsertRequest{req}}
		if err := s.repo.SealResourceImport(wsPrev, &imp); err != nil {
			errx.Write(c, err)
			return
		}
		action, code := saveMeta(isCreate)
		cmt, err := s.stageResourceCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s plugin %s", action, id)), imp)
		if err != nil {
			errx.Write(c, err)
			return
		}
		writeSaved(c, s, actor.ID, id, cmt.ID, code, func(ws syncbranch.WorkingDraft) []plugin.Plugin { return ws.Plugins }, func(v plugin.Plugin) (string, int64) { return v.ID, v.Version }, plugin.Redact, req)
	}
}

func (s *Service) saveTLS(isCreate bool) gin.HandlerFunc {
	return func(c *gin.Context) {
		var req tlspkg.UpsertRequest
		if err := errx.DecodeJSON(c, &req); err != nil {
			errx.Write(c, err)
			return
		}
		id := strings.TrimSpace(req.ID)
		if !isCreate {
			id = strings.TrimSpace(c.Param("id"))
		}
		if isCreate && strings.TrimSpace(req.KeyPEM) == secretbox.Mask {
			errx.Write(c, errx.Validation("missing_pem", "key_pem is required for a new TLS profile"))
			return
		}
		if err := tlspkg.ValidateAndNormalize(id, &req); err != nil {
			errx.Write(c, err)
			return
		}
		req.ID = id
		actor := user.ActorFromContext(c)
		wsPrev, err := s.loadActorWorkspace(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		var existingTLS *tlspkg.Profile
		for i := range wsPrev.TLS {
			if wsPrev.TLS[i].ID == id {
				existingTLS = &wsPrev.TLS[i]
				break
			}
		}
		if isCreate && existingTLS != nil {
			errx.Write(c, errx.Conflict("duplicate_tls_id", fmt.Sprintf("tls %q already exists", id), nil))
			return
		}
		if !isCreate && req.KeyPEM == secretbox.Mask {
			if existingTLS == nil {
				errx.Write(c, errx.NotFound("tls_not_found", fmt.Sprintf("tls %q not found", id)))
				return
			}
			if err := tlspkg.ValidateCertPublicKeyMatch(existingTLS.CertPEM, req.CertPEM); err != nil {
				errx.Write(c, err)
				return
			}
		}
		imp := configops.ImportRequest{TLS: []tlspkg.UpsertRequest{req}}
		if err := s.repo.SealResourceImport(wsPrev, &imp); err != nil {
			errx.Write(c, err)
			return
		}
		action, code := saveMeta(isCreate)
		cmt, err := s.stageResourceCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s tls %s", action, id)), imp)
		if err != nil {
			errx.Write(c, err)
			return
		}
		writeSaved(c, s, actor.ID, id, cmt.ID, code, func(ws syncbranch.WorkingDraft) []tlspkg.Profile { return ws.TLS }, func(v tlspkg.Profile) (string, int64) { return v.ID, v.Version }, tlspkg.Redact, req)
	}
}

func (s *Service) listETPs() gin.HandlerFunc {
	return func(c *gin.Context) {
		limit, offset, enabled, err := parseListParams(c)
		if err != nil {
			errx.Write(c, err)
			return
		}
		actor := user.ActorFromContext(c)
		ws, err := s.loadActorWorkspace(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		filtered := make([]etp.ETP, 0, len(ws.ETPs))
		for _, it := range ws.ETPs {
			if !etp.CanAccess(actor, it.OwnerID, it.OwnerLevel) {
				continue
			}
			if enabled != nil && it.Enabled != *enabled {
				continue
			}
			filtered = append(filtered, etp.Redact(it))
		}
		total := len(filtered)
		if offset >= total {
			c.JSON(http.StatusOK, gin.H{"items": []etp.ETP{}, "total": total})
			return
		}
		end := min(offset+limit, total)
		c.JSON(http.StatusOK, gin.H{"items": filtered[offset:end], "total": total})
	}
}

func (s *Service) getETP() gin.HandlerFunc {
	return func(c *gin.Context) {
		actor := user.ActorFromContext(c)
		ws, err := s.loadActorWorkspace(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		id := c.Param("id")
		for _, it := range ws.ETPs {
			if it.ID == id {
				if !etp.CanAccess(actor, it.OwnerID, it.OwnerLevel) {
					break
				}
				c.Header("ETag", `"`+strconv.FormatInt(it.Version, 10)+`"`)
				c.JSON(http.StatusOK, etp.Redact(it))
				return
			}
		}
		errx.Write(c, errx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", id)))
	}
}

func (s *Service) deleteETP() gin.HandlerFunc {
	return func(c *gin.Context) {
		actor := user.ActorFromContext(c)
		id := strings.TrimSpace(c.Param("id"))
		ws, err := s.loadActorWorkspace(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		accessible := false
		for _, it := range ws.ETPs {
			if it.ID == id {
				accessible = etp.CanAccess(actor, it.OwnerID, it.OwnerLevel)
				break
			}
		}
		if !accessible {
			errx.Write(c, errx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", id)))
			return
		}
		cmt, err := s.stageResourceCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete etp %s", id)), configops.ImportRequest{
			Deletes: &configops.ResourceDeletes{ETPs: []string{id}},
		})
		if err != nil {
			errx.Write(c, err)
			return
		}
		c.Header("X-Velda-Commit-ID", cmt.ID)
		c.Status(http.StatusNoContent)
	}
}

func (s *Service) saveETP(isCreate bool) gin.HandlerFunc {
	return func(c *gin.Context) {
		var req etp.UpsertRequest
		if err := errx.DecodeJSON(c, &req); err != nil {
			errx.Write(c, err)
			return
		}
		id := strings.TrimSpace(req.ID)
		if !isCreate {
			id = strings.TrimSpace(c.Param("id"))
		}
		if err := etp.ValidateAndNormalize(id, &req); err != nil {
			errx.Write(c, err)
			return
		}
		req.ID = id
		req.OwnerLevel = nil
		actor := user.ActorFromContext(c)
		wsPrev, err := s.loadActorWorkspace(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		var existing *etp.ETP
		for i := range wsPrev.ETPs {
			if wsPrev.ETPs[i].ID == id {
				existing = &wsPrev.ETPs[i]
				break
			}
		}
		if isCreate {
			if existing != nil {
				errx.Write(c, errx.Conflict("duplicate_etp_id", fmt.Sprintf("etp %q already exists", id), nil))
				return
			}
		} else {
			if existing == nil || !etp.CanAccess(actor, existing.OwnerID, existing.OwnerLevel) {
				errx.Write(c, errx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", id)))
				return
			}
		}

		resolvedOwnerID := actor.ID
		if isCreate {
			req.OwnerID = actor.ID
			olvl := actor.EffectiveLevel()
			req.OwnerLevel = &olvl
		} else if existing != nil {
			resolvedOwnerID = existing.OwnerID
			req.OwnerID = existing.OwnerID
			olvl := existing.OwnerLevel
			req.OwnerLevel = &olvl
		}

		var plainConnSecret string
		if isCreate && strings.TrimSpace(req.ConnectionKey) == "" && strings.TrimSpace(req.ConnectionSecret) == "" {
			gk, gs, err := secretbox.GenerateETPCredentials()
			if err != nil {
				errx.Write(c, errx.Internal("generate etp credentials", err))
				return
			}
			req.ConnectionKey = gk
			req.ConnectionSecret = gs
			plainConnSecret = gs
		}
		imp := configops.ImportRequest{ETPs: []etp.UpsertRequest{req}}
		if err := s.repo.SealResourceImport(wsPrev, &imp); err != nil {
			errx.Write(c, err)
			return
		}
		action, code := saveMeta(isCreate)
		cmt, err := s.stageResourceCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s etp %s", action, id)), imp)
		if err != nil {
			errx.Write(c, err)
			return
		}
		if plainConnSecret != "" {
			c.Header("X-Velda-Commit-ID", cmt.ID)
			c.JSON(code, gin.H{
				"id":                id,
				"kind":              req.Kind,
				"security":          req.Security,
				"owner_id":          resolvedOwnerID,
				"connection_key":    req.ConnectionKey,
				"connection_secret": plainConnSecret,
				"commit_id":         cmt.ID,
			})
			return
		}
		writeSaved(c, s, actor.ID, id, cmt.ID, code, func(ws syncbranch.WorkingDraft) []etp.ETP { return ws.ETPs }, func(v etp.ETP) (string, int64) { return v.ID, v.Version }, etp.Redact, req)
	}
}

func (s *Service) rotateETPKey() gin.HandlerFunc {
	return func(c *gin.Context) {
		id := strings.TrimSpace(c.Param("id"))
		if id == "" {
			errx.Write(c, errx.Validation("missing_id", "etp id is required"))
			return
		}
		actor := user.ActorFromContext(c)
		etpRepo := etp.NewRepository(s.repo.store)
		newKey, newSecret, err := etpRepo.RotateCredentials(c.Request.Context(), actor, id, s.repo.dpSealer, s.repo.secrets)
		if err != nil {
			errx.Write(c, err)
			return
		}
		var rev uint64
		if rel, pubErr := s.syncSvc.RefreshActiveETPCredentials(c.Request.Context(), id, newKey, newSecret, actor.Username); pubErr == nil && rel != nil {
			rev = rel.Revision
		}
		c.JSON(http.StatusOK, gin.H{
			"id":                id,
			"connection_key":    newKey,
			"connection_secret": newSecret,
			"revision":          rev,
		})
	}
}

func (s *Service) transferETP() gin.HandlerFunc {
	return func(c *gin.Context) {
		id := strings.TrimSpace(c.Param("id"))
		if id == "" {
			errx.Write(c, errx.Validation("missing_id", "etp id is required"))
			return
		}
		var req struct {
			OwnerID string `json:"owner_id"`
		}
		if err := errx.DecodeJSON(c, &req); err != nil {
			errx.Write(c, err)
			return
		}
		targetOwnerID := strings.TrimSpace(req.OwnerID)
		if targetOwnerID == "" {
			errx.Write(c, errx.Validation("missing_owner_id", "owner_id is required"))
			return
		}
		ctx := c.Request.Context()
		actor := user.ActorFromContext(c)
		newOwnerID, newOwnerLevel, err := s.resolveETPOwner(ctx, actor, targetOwnerID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		etpRepo := etp.NewRepository(s.repo.store)
		updated, err := etpRepo.TransferOwnership(ctx, actor, id, newOwnerID, newOwnerLevel)
		if err != nil {
			errx.Write(c, err)
			return
		}
		c.JSON(http.StatusOK, etp.Redact(*updated))
	}
}

func (s *Service) saveContainer(isCreate bool) gin.HandlerFunc {
	return func(c *gin.Context) {
		var req container.UpsertRequest
		if err := errx.DecodeJSON(c, &req); err != nil {
			errx.Write(c, err)
			return
		}
		id := strings.TrimSpace(req.ID)
		if !isCreate {
			id = strings.TrimSpace(c.Param("id"))
		}
		if err := container.ValidateAndNormalize(id, &req); err != nil {
			errx.Write(c, err)
			return
		}
		req.ID = id
		actor := user.ActorFromContext(c)
		wsPrev, err := s.loadActorWorkspace(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
		if isCreate {
			for _, it := range wsPrev.Containers {
				if it.ID == id {
					errx.Write(c, errx.Conflict("duplicate_container_id", fmt.Sprintf("container %q already exists", id), nil))
					return
				}
			}
		}
		imp := configops.ImportRequest{Containers: []container.UpsertRequest{req}}
		if err := s.repo.SealResourceImport(wsPrev, &imp); err != nil {
			errx.Write(c, err)
			return
		}
		action, code := saveMeta(isCreate)
		cmt, err := s.stageResourceCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s container %s", action, id)), imp)
		if err != nil {
			errx.Write(c, err)
			return
		}
		writeSaved(c, s, actor.ID, id, cmt.ID, code, func(ws syncbranch.WorkingDraft) []container.Container { return ws.Containers }, func(v container.Container) (string, int64) { return v.ID, v.Version }, container.Redact, req)
	}
}
