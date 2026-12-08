package changeops

import (
	"encoding/json"
	"fmt"
	"io"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

const maxBodyBytes = 4 << 20

type Commit struct {
	ID           string          `json:"id"`
	AuthorID     string          `json:"author_id"`
	AuthorName   string          `json:"author_name"`
	BaseRevision uint64          `json:"base_revision"`
	Mode         string          `json:"mode"`
	Message      string          `json:"message"`
	Payload      json.RawMessage `json:"payload"`
	PayloadHash  string          `json:"payload_hash"`
	Summary      string          `json:"summary"`
	MergedPRID   *string         `json:"merged_pr_id,omitempty"`
	CreatedAt    time.Time       `json:"created_at"`
}

type DomainDiff struct {
	Added    []string `json:"added"`
	Modified []string `json:"modified"`
	Removed  []string `json:"removed"`
}

type DiffItem struct {
	Resource string `json:"resource"`
	ID       string `json:"id"`
	Action   string `json:"action"`
	Before   any    `json:"before,omitempty"`
	After    any    `json:"after,omitempty"`
}

type DiffSummary struct {
	BaseRevision uint64                `json:"base_revision"`
	HasChanges   bool                  `json:"has_changes"`
	Added        int                   `json:"added"`
	Modified     int                   `json:"modified"`
	Removed      int                   `json:"removed"`
	Items        []DiffItem            `json:"items"`
	Domains      map[string]DomainDiff `json:"domains"`
	CurrentJSON  json.RawMessage       `json:"current_domains_json,omitempty"`
	ProposedJSON json.RawMessage       `json:"proposed_domains_json,omitempty"`
}

type PRCheck struct {
	ID     string `json:"id"`
	Name   string `json:"name"`
	Status string `json:"status"`
	Detail string `json:"detail"`
}

type PRPreview struct {
	BaseRevision uint64       `json:"base_revision"`
	Diff         *DiffSummary `json:"diff"`
	Commits      []Commit     `json:"commits"`
	Checks       []PRCheck    `json:"checks"`
	CanCreate    bool         `json:"can_create"`
	Summary      string       `json:"summary"`
	ContentHash  string       `json:"content_hash,omitempty"`
}

type PRComment struct {
	ID         int64     `json:"id"`
	PRID       string    `json:"pr_id"`
	AuthorID   string    `json:"author_id"`
	AuthorName string    `json:"author_name"`
	Body       string    `json:"body"`
	CreatedAt  time.Time `json:"created_at"`
}

type ChangeRequest struct {
	ID              string          `json:"id"`
	Kind            string          `json:"kind"`
	Title           string          `json:"title"`
	Description     string          `json:"description"`
	Status          string          `json:"status"`
	Mode            string          `json:"mode"`
	BaseRevision    uint64          `json:"base_revision"`
	CommitIDs       []string        `json:"commit_ids"`
	Payload         json.RawMessage `json:"payload"`
	PayloadHash     string          `json:"payload_hash"`
	Diff            json.RawMessage `json:"diff"`
	Summary         string          `json:"summary"`
	AuthorID        string          `json:"author_id"`
	AuthorName      string          `json:"author_name"`
	ReviewerID      *string         `json:"reviewer_id,omitempty"`
	ReviewerName    *string         `json:"reviewer_name,omitempty"`
	ReviewComment   string          `json:"review_comment"`
	AppliedRevision *uint64         `json:"applied_revision,omitempty"`
	CommentCount    int             `json:"comment_count"`
	CreatedAt       time.Time       `json:"created_at"`
	UpdatedAt       time.Time       `json:"updated_at"`
	ReviewedAt      *time.Time      `json:"reviewed_at,omitempty"`
	MergedAt        *time.Time      `json:"merged_at,omitempty"`
}

type ChangeRequestDetail struct {
	ChangeRequest
	LiveRevision uint64       `json:"live_revision"`
	StaleBase    bool         `json:"stale_base"`
	DiffSummary  *DiffSummary `json:"diff_summary"`
	Comments     []PRComment  `json:"comments"`
	Commits      []Commit     `json:"commits"`
	Checks       []PRCheck    `json:"checks"`
}

type Discussion struct {
	ID           string     `json:"id"`
	Title        string     `json:"title"`
	Body         string     `json:"body"`
	Status       string     `json:"status"`
	Labels       []string   `json:"labels"`
	LinkedPRID   *string    `json:"linked_pr_id,omitempty"`
	AuthorID     string     `json:"author_id"`
	AuthorName   string     `json:"author_name"`
	CommentCount int        `json:"comment_count"`
	CreatedAt    time.Time  `json:"created_at"`
	UpdatedAt    time.Time  `json:"updated_at"`
	ClosedAt     *time.Time `json:"closed_at,omitempty"`
}

type DiscussionComment struct {
	ID           int64     `json:"id"`
	DiscussionID string    `json:"discussion_id"`
	AuthorID     string    `json:"author_id"`
	AuthorName   string    `json:"author_name"`
	Body         string    `json:"body"`
	CreatedAt    time.Time `json:"created_at"`
}

type DiscussionDetail struct {
	Discussion
	Comments []DiscussionComment `json:"comments"`
}

func DecodeJSON(c *gin.Context, dst any) error {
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
