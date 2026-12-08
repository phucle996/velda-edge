package discussion

import (
	"net/http"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) List(c *gin.Context) {
	items, err := h.svc.List(c.Request.Context(), strings.TrimSpace(c.Query("status")))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) Get(c *gin.Context) {
	item, err := h.svc.GetDetail(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *Handler) Create(c *gin.Context) {
	var req struct {
		Title      string   `json:"title"`
		Body       string   `json:"body"`
		Labels     []string `json:"labels"`
		LinkedPRID string   `json:"linked_pr_id"`
	}
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	item, err := h.svc.Create(c.Request.Context(), user.ActorFromContext(c), req.Title, req.Body, req.Labels, req.LinkedPRID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, item)
}

func (h *Handler) AddComment(c *gin.Context) {
	var req struct {
		Body string `json:"body"`
	}
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	cm, err := h.svc.AddComment(c.Request.Context(), c.Param("id"), user.ActorFromContext(c), req.Body)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, cm)
}

func (h *Handler) SetStatus(c *gin.Context) {
	var req struct {
		Status string `json:"status"`
	}
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	item, err := h.svc.SetStatus(c.Request.Context(), c.Param("id"), req.Status)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}
