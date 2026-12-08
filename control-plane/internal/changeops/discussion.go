package changeops

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

func (s *Service) getDiscussion(ctx context.Context, id string) (*Discussion, error) {
	var d Discussion
	var labelsRaw json.RawMessage
	err := s.store.QueryRow(ctx, `
		SELECT d.id, d.title, d.body, d.status, d.labels_json, d.linked_pr_id,
		       d.author_id, d.author_name,
		       (SELECT COUNT(*) FROM discussion_comments dc WHERE dc.discussion_id = d.id) AS comment_count,
		       d.created_at, d.updated_at, d.closed_at
		FROM discussions d WHERE d.id = ?
	`, id).Scan(
		&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
		&d.AuthorID, &d.AuthorName, &d.CommentCount,
		db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("discussion_not_found", fmt.Sprintf("discussion %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get discussion", err)
	}
	_ = json.Unmarshal(labelsRaw, &d.Labels)
	if d.Labels == nil {
		d.Labels = []string{}
	}
	return &d, nil
}

func (s *Service) handleListDiscussions(c *gin.Context) {
	status := strings.ToLower(strings.TrimSpace(c.Query("status")))
	rows, err := s.store.Query(c.Request.Context(), `
		SELECT d.id, d.title, d.body, d.status, d.labels_json, d.linked_pr_id,
		       d.author_id, d.author_name,
		       (SELECT COUNT(*) FROM discussion_comments dc WHERE dc.discussion_id = d.id) AS comment_count,
		       d.created_at, d.updated_at, d.closed_at
		FROM discussions d
		WHERE (? = '' OR d.status = ?)
		ORDER BY d.updated_at DESC LIMIT 200
	`, status, status)
	if err != nil {
		errx.Write(c, errx.Internal("list discussions", err))
		return
	}
	defer func() { _ = rows.Close() }()
	var out []Discussion
	for rows.Next() {
		var d Discussion
		var labelsRaw json.RawMessage
		if err := rows.Scan(
			&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
			&d.AuthorID, &d.AuthorName, &d.CommentCount,
			db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
		); err != nil {
			errx.Write(c, errx.Internal("scan discussion", err))
			return
		}
		_ = json.Unmarshal(labelsRaw, &d.Labels)
		if d.Labels == nil {
			d.Labels = []string{}
		}
		out = append(out, d)
	}
	if out == nil {
		out = []Discussion{}
	}
	c.JSON(http.StatusOK, gin.H{"items": out, "total": len(out)})
}

func (s *Service) handleGetDiscussion(c *gin.Context) {
	ctx := c.Request.Context()
	id := c.Param("id")
	d, err := s.getDiscussion(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	rows, err := s.store.Query(ctx, `
		SELECT id, discussion_id, author_id, author_name, body, created_at
		FROM discussion_comments WHERE discussion_id = ? ORDER BY id ASC
	`, id)
	if err != nil {
		errx.Write(c, errx.Internal("list discussion comments", err))
		return
	}
	defer func() { _ = rows.Close() }()
	var comments []DiscussionComment
	for rows.Next() {
		var cm DiscussionComment
		if err := rows.Scan(&cm.ID, &cm.DiscussionID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt)); err != nil {
			errx.Write(c, errx.Internal("scan discussion comment", err))
			return
		}
		comments = append(comments, cm)
	}
	if comments == nil {
		comments = []DiscussionComment{}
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
		if _, err := s.getPR(c.Request.Context(), linkedPRID); err != nil {
			errx.Write(c, err)
			return
		}
		linkedPR = &linkedPRID
	}

	actor := user.ActorFromContext(c)
	var d Discussion
	var labelsRaw json.RawMessage
	err := s.store.QueryRow(c.Request.Context(), `
		INSERT INTO discussions (id, title, body, status, labels_json, linked_pr_id, author_id, author_name)
		VALUES (?, ?, ?, 'open', ?, ?, ?, ?)
		RETURNING id, title, body, status, labels_json, linked_pr_id, author_id, author_name, created_at, updated_at, closed_at
	`, errx.NewID("dsc"), title, body, string(labelsBytes), linkedPR, actor.ID, actor.Username).Scan(
		&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
		&d.AuthorID, &d.AuthorName, db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
	)
	if err != nil {
		errx.Write(c, errx.Internal("create discussion", err))
		return
	}
	_ = json.Unmarshal(labelsRaw, &d.Labels)
	if d.Labels == nil {
		d.Labels = []string{}
	}
	c.JSON(http.StatusCreated, &d)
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
	ctx := c.Request.Context()
	id := c.Param("id")
	if _, err := s.getDiscussion(ctx, id); err != nil {
		errx.Write(c, err)
		return
	}
	actor := user.ActorFromContext(c)
	var cm DiscussionComment
	err := s.store.QueryRow(ctx, `
		INSERT INTO discussion_comments (discussion_id, author_id, author_name, body)
		VALUES (?, ?, ?, ?)
		RETURNING id, discussion_id, author_id, author_name, body, created_at
	`, id, actor.ID, actor.Username, body).Scan(
		&cm.ID, &cm.DiscussionID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt),
	)
	if err != nil {
		errx.Write(c, errx.Internal("add discussion comment", err))
		return
	}
	_, _ = s.store.Exec(ctx, `UPDATE discussions SET updated_at = ? WHERE id = ?`, s.store.NowArg(), id)
	c.JSON(http.StatusCreated, &cm)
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
	ctx := c.Request.Context()
	id := c.Param("id")
	if _, err := s.getDiscussion(ctx, id); err != nil {
		errx.Write(c, err)
		return
	}
	now := s.store.NowArg()
	var closedAt any
	if status == "closed" {
		closedAt = now
	}
	if _, err := s.store.Exec(ctx, `
		UPDATE discussions SET status = ?, closed_at = ?, updated_at = ? WHERE id = ?
	`, status, closedAt, now, id); err != nil {
		errx.Write(c, errx.Internal("update discussion status", err))
		return
	}
	updated, err := s.getDiscussion(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, updated)
}
