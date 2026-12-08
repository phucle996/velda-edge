package commit

import (
	"encoding/json"
	"net/http"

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

func (h *Handler) DraftDiff(c *gin.Context) {
	diff, compiled, err := h.svc.ComputeDraftDiff(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{
		"diff":         diff,
		"summary":      compiled.Summary,
		"content_hash": compiled.ContentHash,
	})
}

func (h *Handler) PayloadDiff(c *gin.Context) {
	var req struct {
		Mode    string          `json:"mode"`
		Payload json.RawMessage `json:"payload"`
	}
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	diff, err := h.svc.ComputePayloadDiff(c.Request.Context(), req.Mode, req.Payload)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, diff)
}

func (h *Handler) List(c *gin.Context) {
	author := ""
	if c.Query("mine") == "true" || c.Query("mine") == "1" {
		author = user.ActorFromContext(c).ID
	}
	unmergedOnly := c.Query("unmerged") == "true" || c.Query("unmerged") == "1"
	items, err := h.svc.List(c.Request.Context(), author, unmergedOnly)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) Create(c *gin.Context) {
	var req struct {
		Message string          `json:"message"`
		Mode    string          `json:"mode"`
		Payload json.RawMessage `json:"payload"`
	}
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	item, err := h.svc.Create(c.Request.Context(), user.ActorFromContext(c), req.Message, req.Mode, req.Payload)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, item)
}

func (h *Handler) Diff(c *gin.Context) {
	diff, err := h.svc.ComputeCommitDiff(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, diff)
}

func (h *Handler) Delete(c *gin.Context) {
	if err := h.svc.Delete(c.Request.Context(), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}
