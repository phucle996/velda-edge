package discussion

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) PRExists(ctx context.Context, prID string) (bool, error) {
	var id string
	err := r.store.QueryRow(ctx, `SELECT id FROM change_requests WHERE id = ?`, prID).Scan(&id)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, errx.Internal("check linked pr", err)
	}
	return true, nil
}

func (r *Repository) List(ctx context.Context, status string) ([]changeops.Discussion, error) {
	rows, err := r.store.Query(ctx, `
		SELECT d.id, d.title, d.body, d.status, d.labels_json, d.linked_pr_id,
		       d.author_id, d.author_name,
		       (SELECT COUNT(*) FROM discussion_comments dc WHERE dc.discussion_id = d.id) AS comment_count,
		       d.created_at, d.updated_at, d.closed_at
		FROM discussions d
		WHERE (? = '' OR d.status = ?)
		ORDER BY d.updated_at DESC LIMIT 200
	`, status, status)
	if err != nil {
		return nil, errx.Internal("list discussions", err)
	}
	defer func() { _ = rows.Close() }()
	var out []changeops.Discussion
	for rows.Next() {
		var d changeops.Discussion
		var labelsRaw json.RawMessage
		if err := rows.Scan(
			&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
			&d.AuthorID, &d.AuthorName, &d.CommentCount,
			db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
		); err != nil {
			return nil, errx.Internal("scan discussion", err)
		}
		_ = json.Unmarshal(labelsRaw, &d.Labels)
		if d.Labels == nil {
			d.Labels = []string{}
		}
		out = append(out, d)
	}
	if out == nil {
		out = []changeops.Discussion{}
	}
	return out, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*changeops.Discussion, error) {
	var d changeops.Discussion
	var labelsRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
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

func (r *Repository) ListComments(ctx context.Context, discussionID string) ([]changeops.DiscussionComment, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, discussion_id, author_id, author_name, body, created_at
		FROM discussion_comments WHERE discussion_id = ? ORDER BY id ASC
	`, discussionID)
	if err != nil {
		return nil, errx.Internal("list discussion comments", err)
	}
	defer func() { _ = rows.Close() }()
	var comments []changeops.DiscussionComment
	for rows.Next() {
		var cm changeops.DiscussionComment
		if err := rows.Scan(&cm.ID, &cm.DiscussionID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt)); err != nil {
			return nil, errx.Internal("scan discussion comment", err)
		}
		comments = append(comments, cm)
	}
	if comments == nil {
		comments = []changeops.DiscussionComment{}
	}
	return comments, nil
}

func (r *Repository) Insert(ctx context.Context, id, title, body, labelsJSON string, linkedPR *string, authorID, authorName string) (*changeops.Discussion, error) {
	var d changeops.Discussion
	var labelsRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
		INSERT INTO discussions (id, title, body, status, labels_json, linked_pr_id, author_id, author_name)
		VALUES (?, ?, ?, 'open', ?, ?, ?, ?)
		RETURNING id, title, body, status, labels_json, linked_pr_id, author_id, author_name, created_at, updated_at, closed_at
	`, id, title, body, labelsJSON, linkedPR, authorID, authorName).Scan(
		&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
		&d.AuthorID, &d.AuthorName, db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
	)
	if err != nil {
		return nil, errx.Internal("create discussion", err)
	}
	_ = json.Unmarshal(labelsRaw, &d.Labels)
	if d.Labels == nil {
		d.Labels = []string{}
	}
	return &d, nil
}

func (r *Repository) InsertComment(ctx context.Context, discussionID, authorID, authorName, body string) (*changeops.DiscussionComment, error) {
	var cm changeops.DiscussionComment
	err := r.store.QueryRow(ctx, `
		INSERT INTO discussion_comments (discussion_id, author_id, author_name, body)
		VALUES (?, ?, ?, ?)
		RETURNING id, discussion_id, author_id, author_name, body, created_at
	`, discussionID, authorID, authorName, body).Scan(
		&cm.ID, &cm.DiscussionID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt),
	)
	if err != nil {
		return nil, errx.Internal("add discussion comment", err)
	}
	_, _ = r.store.Exec(ctx, `UPDATE discussions SET updated_at = ? WHERE id = ?`, r.store.NowArg(), discussionID)
	return &cm, nil
}

func (r *Repository) UpdateStatus(ctx context.Context, id, status string) error {
	now := r.store.NowArg()
	var closedAt any
	if status == "closed" {
		closedAt = now
	}
	if _, err := r.store.Exec(ctx, `
		UPDATE discussions SET status = ?, closed_at = ?, updated_at = ? WHERE id = ?
	`, status, closedAt, now, id); err != nil {
		return errx.Internal("update discussion status", err)
	}
	return nil
}
