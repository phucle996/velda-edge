package copilot

import (
	"net/http"
	"strconv"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func userKey(c *gin.Context) string {
	if id := strings.TrimSpace(c.GetString(middleware.ActorIDContextKey)); id != "" {
		return id
	}
	if name := strings.TrimSpace(c.GetString(middleware.ActorNameContextKey)); name != "" {
		return "actor:" + name
	}
	return ""
}

func (h *Handler) GetSettings(c *gin.Context) {
	cfg, err := h.svc.GetSettings(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, cfg)
}

func (h *Handler) UpdateSettings(c *gin.Context) {
	var req UpdateSettingsRequest
	if err := c.ShouldBindJSON(&req); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	cfg, err := h.svc.UpdateSettings(c.Request.Context(), req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, cfg)
}

func (h *Handler) TestConnection(c *gin.Context) {
	res, err := h.svc.TestConnection(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}

func (h *Handler) ListMessages(c *gin.Context) {
	items, err := h.svc.ListMessages(c.Request.Context(), userKey(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items})
}

func (h *Handler) ClearMessages(c *gin.Context) {
	if err := h.svc.ClearMessages(c.Request.Context(), userKey(c)); err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"cleared": true})
}

func (h *Handler) MarkApplied(c *gin.Context) {
	id, err := strconv.ParseInt(c.Param("id"), 10, 64)
	if err != nil || id <= 0 {
		errx.Write(c, errx.Validation("invalid_id", "message id must be a positive integer"))
		return
	}
	if err := h.svc.MarkApplied(c.Request.Context(), userKey(c), id); err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"applied": true})
}

func (h *Handler) Chat(c *gin.Context) {
	var req ChatRequest
	if err := c.ShouldBindJSON(&req); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	res, err := h.svc.Chat(c.Request.Context(), userKey(c), req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}
