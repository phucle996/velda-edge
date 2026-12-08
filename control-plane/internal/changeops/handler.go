package changeops

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/user"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

const maxBodyBytes = 4 << 20

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func decodeJSON(c *gin.Context, dst any) error {
	raw, err := io.ReadAll(io.LimitReader(c.Request.Body, maxBodyBytes+1))
	if err != nil {
		return errx.Validation("invalid_body", "failed to read request body")
	}
	if len(raw) > maxBodyBytes {
		return errx.Validation("body_too_large", "request body exceeds 4 MiB limit")
	}
	dec := json.NewDecoder(strings.NewReader(string(raw)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		return errx.Validation("invalid_json", fmt.Sprintf("invalid JSON payload: %v", err))
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		return errx.Validation("invalid_json", "unexpected trailing tokens in JSON payload")
	}
	return nil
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
	if err := decodeJSON(c, &req); err != nil {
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

func (h *Handler) ListCommits(c *gin.Context) {
	author := ""
	if c.Query("mine") == "true" || c.Query("mine") == "1" {
		author = user.ActorFromContext(c).ID
	}
	unmergedOnly := c.Query("unmerged") == "true" || c.Query("unmerged") == "1"
	items, err := h.svc.ListCommits(c.Request.Context(), author, unmergedOnly)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateCommit(c *gin.Context) {
	var req struct {
		Message string          `json:"message"`
		Mode    string          `json:"mode"`
		Payload json.RawMessage `json:"payload"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	item, err := h.svc.CreateCommit(c.Request.Context(), user.ActorFromContext(c), req.Message, req.Mode, req.Payload)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, item)
}

func (h *Handler) CommitDiff(c *gin.Context) {
	cmt, err := h.svc.GetCommit(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	diff, err := h.svc.ComputePayloadDiff(c.Request.Context(), cmt.Mode, cmt.Payload)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, diff)
}

func (h *Handler) DeleteCommit(c *gin.Context) {
	if err := h.svc.DeleteCommit(c.Request.Context(), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListPRs(c *gin.Context) {
	items, err := h.svc.ListPRs(c.Request.Context(), strings.TrimSpace(c.Query("status")))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) GetPR(c *gin.Context) {
	item, err := h.svc.GetPRDetail(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *Handler) PreviewPR(c *gin.Context) {
	var req struct {
		CommitIDs []string `json:"commit_ids"`
	}
	if err := decodeJSON(c, &req); err != nil {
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

func (h *Handler) CreatePR(c *gin.Context) {
	var req struct {
		Title       string   `json:"title"`
		Description string   `json:"description"`
		Kind        string   `json:"kind"`
		CommitIDs   []string `json:"commit_ids"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	pr, err := h.svc.CreatePR(c.Request.Context(), user.ActorFromContext(c), req.Title, req.Description, req.Kind, req.CommitIDs)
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
	if err := decodeJSON(c, &req); err != nil {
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

func (h *Handler) ApprovePR(c *gin.Context) {
	var req struct {
		Comment string `json:"comment"`
	}
	_ = decodeJSON(c, &req)
	pr, err := h.svc.ReviewPR(c.Request.Context(), c.Param("id"), user.ActorFromContext(c), true, req.Comment)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, pr)
}

func (h *Handler) RejectPR(c *gin.Context) {
	var req struct {
		Comment string `json:"comment"`
	}
	_ = decodeJSON(c, &req)
	pr, err := h.svc.ReviewPR(c.Request.Context(), c.Param("id"), user.ActorFromContext(c), false, req.Comment)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, pr)
}

func (h *Handler) RebasePR(c *gin.Context) {
	item, err := h.svc.RebasePR(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *Handler) MergePR(c *gin.Context) {
	pr, rel, err := h.svc.MergePR(c.Request.Context(), c.Param("id"), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"pr": pr, "release": rel})
}

func (h *Handler) ListDiscussions(c *gin.Context) {
	items, err := h.svc.ListDiscussions(c.Request.Context(), strings.TrimSpace(c.Query("status")))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) GetDiscussion(c *gin.Context) {
	item, err := h.svc.GetDiscussionDetail(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *Handler) CreateDiscussion(c *gin.Context) {
	var req struct {
		Title      string   `json:"title"`
		Body       string   `json:"body"`
		Labels     []string `json:"labels"`
		LinkedPRID string   `json:"linked_pr_id"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	item, err := h.svc.CreateDiscussion(c.Request.Context(), user.ActorFromContext(c), req.Title, req.Body, req.Labels, req.LinkedPRID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, item)
}

func (h *Handler) AddDiscussionComment(c *gin.Context) {
	var req struct {
		Body string `json:"body"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	cm, err := h.svc.AddDiscussionComment(c.Request.Context(), c.Param("id"), user.ActorFromContext(c), req.Body)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, cm)
}

func (h *Handler) SetDiscussionStatus(c *gin.Context) {
	var req struct {
		Status string `json:"status"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	item, err := h.svc.SetDiscussionStatus(c.Request.Context(), c.Param("id"), req.Status)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}
