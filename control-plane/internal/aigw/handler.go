package aigw

import (
	"context"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type OnChangeHook func(ctx context.Context)

type handler struct {
	repo     *Repository
	onChange OnChangeHook
}

func RegisterRoutes(
	v1 *gin.RouterGroup,
	repo *Repository,
	mw middleware.Set,
	requireAny func(perms ...string) gin.HandlerFunc,
	onChange OnChangeHook,
) {
	h := &handler{repo: repo, onChange: onChange}
	g := v1.Group("/ai", middleware.WithTimeout(15*time.Second), mw.Admin)

	m := g.Group("/models")
	m.GET("", mw.Perm("upstreams:read"), h.listModels)
	m.GET("/:id", mw.Perm("upstreams:read"), h.getModel)
	m.POST("", mw.Perm("upstreams:write"), h.createModel)
	m.PUT("/:id", mw.Perm("upstreams:write"), h.updateModel)
	m.DELETE("/:id", mw.Perm("upstreams:write"), h.deleteModel)

	u := g.Group("/upstreams")
	u.GET("", mw.Perm("upstreams:read"), h.listUpstreams)
	u.GET("/:id", mw.Perm("upstreams:read"), h.getUpstream)
	u.POST("", mw.Perm("upstreams:write"), h.createUpstream)
	u.PUT("/:id", mw.Perm("upstreams:write"), h.updateUpstream)
	u.DELETE("/:id", mw.Perm("upstreams:write"), h.deleteUpstream)

	k := g.Group("/keys")
	k.GET("", requireAny("tokens:create", "tokens:delete"), h.listKeys)
	k.POST("", mw.Perm("tokens:create"), h.createKey)
	k.DELETE("/:hash", mw.Perm("tokens:delete"), h.deleteKey)
}

func (h *handler) notifyChange(ctx context.Context) {
	if h.onChange != nil {
		h.onChange(ctx)
	}
}

func (h *handler) listModels(c *gin.Context) {
	items, err := h.repo.ListAiModels(c.Request.Context(), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *handler) getModel(c *gin.Context) {
	item, err := h.repo.GetAiModel(c.Request.Context(), user.ActorFromContext(c), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *handler) createModel(c *gin.Context) {
	var req AiModelUpsert
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	item, err := h.repo.CreateAiModel(c.Request.Context(), user.ActorFromContext(c), id, req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.JSON(http.StatusCreated, item)
}

func (h *handler) updateModel(c *gin.Context) {
	var req AiModelUpsert
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	item, err := h.repo.UpdateAiModel(c.Request.Context(), user.ActorFromContext(c), c.Param("id"), req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.JSON(http.StatusOK, item)
}

func (h *handler) deleteModel(c *gin.Context) {
	if err := h.repo.DeleteAiModel(c.Request.Context(), user.ActorFromContext(c), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.Status(http.StatusNoContent)
}

func (h *handler) listUpstreams(c *gin.Context) {
	items, err := h.repo.ListLlmUpstreams(c.Request.Context(), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *handler) getUpstream(c *gin.Context) {
	item, err := h.repo.GetLlmUpstream(c.Request.Context(), user.ActorFromContext(c), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *handler) createUpstream(c *gin.Context) {
	var req LlmUpstreamUpsert
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	item, err := h.repo.CreateLlmUpstream(c.Request.Context(), user.ActorFromContext(c), id, req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.JSON(http.StatusCreated, item)
}

func (h *handler) updateUpstream(c *gin.Context) {
	var req LlmUpstreamUpsert
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	item, err := h.repo.UpdateLlmUpstream(c.Request.Context(), user.ActorFromContext(c), c.Param("id"), req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.JSON(http.StatusOK, item)
}

func (h *handler) deleteUpstream(c *gin.Context) {
	if err := h.repo.DeleteLlmUpstream(c.Request.Context(), user.ActorFromContext(c), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.Status(http.StatusNoContent)
}

func (h *handler) listKeys(c *gin.Context) {
	items, err := h.repo.ListAiKeys(c.Request.Context(), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *handler) createKey(c *gin.Context) {
	var req AiKeyCreate
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	resp, err := h.repo.CreateAiKey(c.Request.Context(), user.ActorFromContext(c), req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.JSON(http.StatusCreated, resp)
}

func (h *handler) deleteKey(c *gin.Context) {
	if err := h.repo.DeleteAiKey(c.Request.Context(), user.ActorFromContext(c), c.Param("hash")); err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.Status(http.StatusNoContent)
}
