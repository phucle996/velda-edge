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

type Handler struct {
	repo     *Repository
	onChange OnChangeHook
}

func NewHandler(repo *Repository, onChange OnChangeHook) *Handler {
	return &Handler{repo: repo, onChange: onChange}
}

func RegisterRoutes(
	v1 *gin.RouterGroup,
	repo *Repository,
	mw middleware.Set,
	requireAny func(perms ...string) gin.HandlerFunc,
	onChange OnChangeHook,
) {
	h := NewHandler(repo, onChange)
	g := v1.Group("/ai", middleware.WithTimeout(15*time.Second), mw.Admin)

	m := g.Group("/models")
	m.GET("", mw.Perm("upstreams:read"), h.ListModels)
	m.GET("/:id", mw.Perm("upstreams:read"), h.GetModel)
	m.POST("", mw.Perm("upstreams:write"), h.CreateModel)
	m.PUT("/:id", mw.Perm("upstreams:write"), h.UpdateModel)
	m.DELETE("/:id", mw.Perm("upstreams:write"), h.DeleteModel)

	u := g.Group("/upstreams")
	u.GET("", mw.Perm("upstreams:read"), h.ListUpstreams)
	u.GET("/:id", mw.Perm("upstreams:read"), h.GetUpstream)
	u.POST("", mw.Perm("upstreams:write"), h.CreateUpstream)
	u.PUT("/:id", mw.Perm("upstreams:write"), h.UpdateUpstream)
	u.DELETE("/:id", mw.Perm("upstreams:write"), h.DeleteUpstream)

	k := g.Group("/keys")
	k.GET("", requireAny("tokens:create", "tokens:delete"), h.ListKeys)
	k.POST("", mw.Perm("tokens:create"), h.CreateKey)
	k.DELETE("/:hash", mw.Perm("tokens:delete"), h.DeleteKey)
}

func (h *Handler) notifyChange(ctx context.Context) {
	if h.onChange != nil {
		h.onChange(ctx)
	}
}

func (h *Handler) ListModels(c *gin.Context) {
	items, err := h.repo.ListAiModels(c.Request.Context(), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) GetModel(c *gin.Context) {
	item, err := h.repo.GetAiModel(c.Request.Context(), user.ActorFromContext(c), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *Handler) CreateModel(c *gin.Context) {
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

func (h *Handler) UpdateModel(c *gin.Context) {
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

func (h *Handler) DeleteModel(c *gin.Context) {
	if err := h.repo.DeleteAiModel(c.Request.Context(), user.ActorFromContext(c), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListUpstreams(c *gin.Context) {
	items, err := h.repo.ListLlmUpstreams(c.Request.Context(), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) GetUpstream(c *gin.Context) {
	item, err := h.repo.GetLlmUpstream(c.Request.Context(), user.ActorFromContext(c), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *Handler) CreateUpstream(c *gin.Context) {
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

func (h *Handler) UpdateUpstream(c *gin.Context) {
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

func (h *Handler) DeleteUpstream(c *gin.Context) {
	if err := h.repo.DeleteLlmUpstream(c.Request.Context(), user.ActorFromContext(c), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListKeys(c *gin.Context) {
	items, err := h.repo.ListAiKeys(c.Request.Context(), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateKey(c *gin.Context) {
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

func (h *Handler) DeleteKey(c *gin.Context) {
	if err := h.repo.DeleteAiKey(c.Request.Context(), user.ActorFromContext(c), c.Param("hash")); err != nil {
		errx.Write(c, err)
		return
	}
	h.notifyChange(c.Request.Context())
	c.Status(http.StatusNoContent)
}
