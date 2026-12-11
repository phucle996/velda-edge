package changeops

import (
	"encoding/json"
	"net/http"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

func (s *Service) handleListDiscussions(c *gin.Context) {
	status := strings.ToLower(strings.TrimSpace(c.Query("status")))
	out, err := s.repo.ListDiscussions(c.Request.Context(), status)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": out, "total": len(out)})
}

func (s *Service) handleGetDiscussion(c *gin.Context) {
	ctx := c.Request.Context()
	id := c.Param("id")
	d, err := s.repo.GetDiscussion(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	comments, err := s.repo.ListDiscussionComments(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, &DiscussionDetail{Discussion: *d, Comments: comments})
}

func (s *Service) handleCreateDiscussion(c *gin.Context) {
	var req struct {
		Title      string   `json:"title"`
		Body       string   `json:"body"`
		Labels     []string `json:"labels"`
		LinkedPRID string   `json:"linked_pr_id"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	title := strings.TrimSpace(req.Title)
	if len(title) < 2 || len(title) > 200 {
		errx.Write(c, errx.Validation("invalid_title", "discussion title must be 2..200 characters"))
		return
	}
	body := strings.TrimSpace(req.Body)
	if len(body) > 8000 {
		errx.Write(c, errx.Validation("invalid_body", "discussion body must be at most 8000 characters"))
		return
	}

	seen := map[string]struct{}{}
	cleanLabels := make([]string, 0, len(req.Labels))
	for _, raw := range req.Labels {
		lbl := strings.ToLower(strings.TrimSpace(raw))
		if lbl == "" || len(lbl) > 40 {
			continue
		}
		if _, dup := seen[lbl]; dup {
			continue
		}
		seen[lbl] = struct{}{}
		cleanLabels = append(cleanLabels, lbl)
		if len(cleanLabels) >= 16 {
			break
		}
	}
	labelsBytes, _ := json.Marshal(cleanLabels)

	var linkedPR *string
	linkedPRID := strings.TrimSpace(req.LinkedPRID)
	if linkedPRID != "" {
		if _, err := s.repo.GetPRRaw(c.Request.Context(), linkedPRID); err != nil {
			errx.Write(c, err)
			return
		}
		linkedPR = &linkedPRID
	}

	actor := user.ActorFromContext(c)
	d, err := s.repo.InsertDiscussion(c.Request.Context(), errx.NewUUIDv7(), title, body, labelsBytes, linkedPR, actor.ID, actor.Username)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, d)
}

func (s *Service) handleAddDiscussionComment(c *gin.Context) {
	var req struct {
		Body string `json:"body"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	body := strings.TrimSpace(req.Body)
	if body == "" || len(body) > 4000 {
		errx.Write(c, errx.Validation("invalid_comment", "comment body must be 1..4000 characters"))
		return
	}
	actor := user.ActorFromContext(c)
	cm, err := s.repo.AddDiscussionComment(c.Request.Context(), c.Param("id"), actor.ID, actor.Username, body)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, cm)
}

func (s *Service) handleSetDiscussionStatus(c *gin.Context) {
	var req struct {
		Status string `json:"status"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	status := strings.ToLower(strings.TrimSpace(req.Status))
	if status != "open" && status != "closed" {
		errx.Write(c, errx.Validation("invalid_status", "status must be 'open' or 'closed'"))
		return
	}
	updated, err := s.repo.SetDiscussionStatus(c.Request.Context(), c.Param("id"), status)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, updated)
}
