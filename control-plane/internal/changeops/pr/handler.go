package pr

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

func (h *Handler) Preview(c *gin.Context) {
	var req struct {
		CommitIDs []string `json:"commit_ids"`
	}
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	preview, err := h.svc.PreviewCommits(c.Request.Context(), req.CommitIDs)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, preview)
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
		Title       string   `json:"title"`
		Description string   `json:"description"`
		Kind        string   `json:"kind"`
		CommitIDs   []string `json:"commit_ids"`
	}
	if err := changeops.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	pr, err := h.svc.Create(c.Request.Context(), user.ActorFromContext(c), req.Title, req.Description, req.Kind, req.CommitIDs)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, pr)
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

func (h *Handler) Approve(c *gin.Context) {
	var req struct {
		Comment string `json:"comment"`
	}
	_ = changeops.DecodeJSON(c, &req)
	pr, err := h.svc.Review(c.Request.Context(), c.Param("id"), user.ActorFromContext(c), true, req.Comment)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, pr)
}

func (h *Handler) Reject(c *gin.Context) {
	var req struct {
		Comment string `json:"comment"`
	}
	_ = changeops.DecodeJSON(c, &req)
	pr, err := h.svc.Review(c.Request.Context(), c.Param("id"), user.ActorFromContext(c), false, req.Comment)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, pr)
}

func (h *Handler) Rebase(c *gin.Context) {
	item, err := h.svc.Rebase(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *Handler) Merge(c *gin.Context) {
	pr, rel, err := h.svc.Merge(c.Request.Context(), c.Param("id"), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"pr": pr, "release": rel})
}
