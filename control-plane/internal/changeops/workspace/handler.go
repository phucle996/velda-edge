package workspace

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strconv"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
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

func (h *Handler) ListListeners(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) GetListener(c *gin.Context) {
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) CreateListener(c *gin.Context) {
	var req listener.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if err := listener.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.saveListener(c, id, req, true)
}

func (h *Handler) UpsertListener(c *gin.Context) {
	var req listener.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if err := listener.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.saveListener(c, id, req, false)
}

func (h *Handler) saveListener(c *gin.Context, id string, req listener.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	action, code := "update", http.StatusOK
	if isCreate {
		action, code = "create", http.StatusCreated
	}
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s listener %s", action, id)), configops.ImportRequest{
		Listeners: []listener.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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

func (h *Handler) DeleteListener(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete listener %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{Listeners: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}

func redactUpstream(it upstream.Upstream) upstream.Upstream {
	if len(it.TLS) > 0 {
		it.TLS = secretbox.RedactJSON(it.TLS, secretbox.TLSSecretKeys)
	}
	return it
}

func (h *Handler) ListUpstreams(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) GetUpstream(c *gin.Context) {
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) CreateUpstream(c *gin.Context) {
	var req upstream.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if err := upstream.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.saveUpstream(c, id, req, true)
}

func (h *Handler) UpsertUpstream(c *gin.Context) {
	var req upstream.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if err := upstream.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.saveUpstream(c, id, req, false)
}

func (h *Handler) saveUpstream(c *gin.Context, id string, req upstream.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	wsPrev, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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
	sealedTLS, sealErr := h.svc.secrets.SealJSON(req.TLS, existingTLS, secretbox.TLSSecretKeys)
	if sealErr != nil {
		errx.Write(c, errx.Internal("seal upstream tls", sealErr))
		return
	}
	req.TLS = sealedTLS
	action, code := "update", http.StatusOK
	if isCreate {
		action, code = "create", http.StatusCreated
	}
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s upstream %s", action, id)), configops.ImportRequest{
		Upstreams: []upstream.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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

func (h *Handler) DeleteUpstream(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete upstream %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{Upstreams: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListRoutes(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) GetRoute(c *gin.Context) {
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) CreateRoute(c *gin.Context) {
	var req route.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if err := route.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.saveRoute(c, id, req, true)
}

func (h *Handler) UpsertRoute(c *gin.Context) {
	var req route.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if err := route.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.saveRoute(c, id, req, false)
}

func (h *Handler) saveRoute(c *gin.Context, id string, req route.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	action, code := "update", http.StatusOK
	if isCreate {
		action, code = "create", http.StatusCreated
	}
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s route %s", action, id)), configops.ImportRequest{
		Routes: []route.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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

func (h *Handler) DeleteRoute(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete route %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{Routes: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}

func redactPlugin(it plugin.Plugin) plugin.Plugin {
	if len(it.Config) > 0 {
		it.Config = secretbox.RedactJSON(it.Config, secretbox.PluginSecretKeys(it.Kind))
	}
	return it
}

func (h *Handler) ListPlugins(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) GetPlugin(c *gin.Context) {
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) CreatePlugin(c *gin.Context) {
	var req plugin.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if _, err := plugin.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.savePlugin(c, id, req, true)
}

func (h *Handler) UpsertPlugin(c *gin.Context) {
	var req plugin.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if _, err := plugin.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.savePlugin(c, id, req, false)
}

func (h *Handler) savePlugin(c *gin.Context, id string, req plugin.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	wsPrev, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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
	sealedCfg, sealErr := h.svc.secrets.SealJSON(req.Config, existingCfg, secretbox.PluginSecretKeys(req.Kind))
	if sealErr != nil {
		errx.Write(c, errx.Internal("seal plugin config", sealErr))
		return
	}
	req.Config = sealedCfg
	action, code := "update", http.StatusOK
	if isCreate {
		action, code = "create", http.StatusCreated
	}
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s plugin %s", action, id)), configops.ImportRequest{
		Plugins: []plugin.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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

func (h *Handler) DeletePlugin(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete plugin %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{Plugins: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListTLS(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) GetTLS(c *gin.Context) {
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) CreateTLS(c *gin.Context) {
	var req tlspkg.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if err := tlspkg.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.saveTLS(c, id, req, true)
}

func (h *Handler) UpsertTLS(c *gin.Context) {
	var req tlspkg.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if err := tlspkg.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.saveTLS(c, id, req, false)
}

func (h *Handler) saveTLS(c *gin.Context, id string, req tlspkg.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	wsPrev, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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
	sealedKey, sealErr := h.svc.secrets.SealString(req.KeyPEM, existingKey)
	if sealErr != nil {
		errx.Write(c, errx.Internal("seal tls key", sealErr))
		return
	}
	req.KeyPEM = sealedKey
	action, code := "update", http.StatusOK
	if isCreate {
		action, code = "create", http.StatusCreated
	}
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s tls %s", action, id)), configops.ImportRequest{
		TLS: []tlspkg.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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

func (h *Handler) DeleteTLS(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete tls %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{TLS: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}

func redactETP(it etp.ETP) etp.ETP {
	if len(it.TLS) > 0 {
		it.TLS = secretbox.RedactJSON(it.TLS, secretbox.TLSSecretKeys)
	}
	if len(it.Settings) > 0 {
		it.Settings = secretbox.RedactJSON(it.Settings, secretbox.ETPSecretKeys)
	}
	return it
}

func (h *Handler) ListETPs(c *gin.Context) {
	limit, offset, enabled, err := parseListParams(c)
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) GetETP(c *gin.Context) {
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), user.ActorFromContext(c).ID)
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

func (h *Handler) CreateETP(c *gin.Context) {
	var req etp.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if err := etp.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.saveETP(c, id, req, true)
}

func (h *Handler) UpsertETP(c *gin.Context) {
	var req etp.UpsertRequest
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(c.Param("id"))
	if err := etp.ValidateAndNormalize(id, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = id
	h.saveETP(c, id, req, false)
}

func (h *Handler) saveETP(c *gin.Context, id string, req etp.UpsertRequest, isCreate bool) {
	actor := user.ActorFromContext(c)
	wsPrev, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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
	sealedTLS, sealErr := h.svc.secrets.SealJSON(req.TLS, existingTLS, secretbox.TLSSecretKeys)
	if sealErr != nil {
		errx.Write(c, errx.Internal("seal etp tls", sealErr))
		return
	}
	req.TLS = sealedTLS
	sealedSettings, sealErr := h.svc.secrets.SealJSON(req.Settings, existingSettings, secretbox.ETPSecretKeys)
	if sealErr != nil {
		errx.Write(c, errx.Internal("seal etp settings", sealErr))
		return
	}
	req.Settings = sealedSettings
	action, code := "update", http.StatusOK
	if isCreate {
		action, code = "create", http.StatusCreated
	}
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("%s etp %s", action, id)), configops.ImportRequest{
		ETPs: []etp.UpsertRequest{req},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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

func (h *Handler) DeleteETP(c *gin.Context) {
	actor := user.ActorFromContext(c)
	id := strings.TrimSpace(c.Param("id"))
	ws, err := h.svc.LoadActorWorkspace(c.Request.Context(), actor.ID)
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
	cmt, err := h.svc.StageCommit(c.Request.Context(), actor, commitMessageHeader(c, fmt.Sprintf("delete etp %s", id)), configops.ImportRequest{
		Deletes: &configops.ResourceDeletes{ETPs: []string{id}},
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Commit-ID", cmt.ID)
	c.Status(http.StatusNoContent)
}
