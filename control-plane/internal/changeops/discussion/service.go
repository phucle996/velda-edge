package discussion

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Service struct {
	repo *Repository
}

func NewService(repo *Repository) *Service {
	return &Service{repo: repo}
}

func (s *Service) List(ctx context.Context, status string) ([]changeops.Discussion, error) {
	return s.repo.List(ctx, strings.ToLower(strings.TrimSpace(status)))
}

func (s *Service) GetDetail(ctx context.Context, id string) (*changeops.DiscussionDetail, error) {
	d, err := s.repo.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	comments, err := s.repo.ListComments(ctx, id)
	if err != nil {
		return nil, err
	}
	return &changeops.DiscussionDetail{
		Discussion: *d,
		Comments:   comments,
	}, nil
}

func (s *Service) Create(ctx context.Context, actor user.Actor, title, body string, labels []string, linkedPRID string) (*changeops.Discussion, error) {
	title = strings.TrimSpace(title)
	if len(title) < 2 || len(title) > 200 {
		return nil, errx.Validation("invalid_title", "discussion title must be 2..200 characters")
	}
	body = strings.TrimSpace(body)
	if len(body) > 8000 {
		return nil, errx.Validation("invalid_body", "discussion body must be at most 8000 characters")
	}

	seen := map[string]struct{}{}
	cleanLabels := make([]string, 0, len(labels))
	for _, raw := range labels {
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
	linkedPRID = strings.TrimSpace(linkedPRID)
	if linkedPRID != "" {
		exists, err := s.repo.PRExists(ctx, linkedPRID)
		if err != nil {
			return nil, err
		}
		if !exists {
			return nil, errx.NotFound("pr_not_found", fmt.Sprintf("change request %q not found", linkedPRID))
		}
		linkedPR = &linkedPRID
	}

	return s.repo.Insert(ctx, errx.NewID("dsc"), title, body, string(labelsBytes), linkedPR, actor.ID, actor.Username)
}

func (s *Service) AddComment(ctx context.Context, id string, actor user.Actor, body string) (*changeops.DiscussionComment, error) {
	body = strings.TrimSpace(body)
	if body == "" || len(body) > 4000 {
		return nil, errx.Validation("invalid_comment", "comment body must be 1..4000 characters")
	}
	if _, err := s.repo.Get(ctx, id); err != nil {
		return nil, err
	}
	return s.repo.InsertComment(ctx, id, actor.ID, actor.Username, body)
}

func (s *Service) SetStatus(ctx context.Context, id, status string) (*changeops.Discussion, error) {
	status = strings.ToLower(strings.TrimSpace(status))
	if status != "open" && status != "closed" {
		return nil, errx.Validation("invalid_status", "status must be 'open' or 'closed'")
	}
	if _, err := s.repo.Get(ctx, id); err != nil {
		return nil, err
	}
	if err := s.repo.UpdateStatus(ctx, id, status); err != nil {
		return nil, err
	}
	return s.repo.Get(ctx, id)
}
