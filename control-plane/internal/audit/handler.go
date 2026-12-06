package audit

import (
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type Handler struct {
	repo *Repository
}

func NewHandler(repo *Repository) *Handler {
	return &Handler{repo: repo}
}

func (h *Handler) List(c *gin.Context) {
	limit := 50
	if raw := strings.TrimSpace(c.Query("limit")); raw != "" {
		if n, err := strconv.Atoi(raw); err == nil && n >= 1 && n <= 500 {
			limit = n
		}
	}
	offset := 0
	if raw := strings.TrimSpace(c.Query("offset")); raw != "" {
		if n, err := strconv.Atoi(raw); err == nil && n >= 0 {
			offset = n
		}
	}

	now := time.Now().UTC()
	retentionCutoff := now.AddDate(0, 0, -h.repo.RetentionDays())
	since := retentionCutoff
	switch strings.ToLower(strings.TrimSpace(c.Query("range"))) {
	case "24h":
		since = now.Add(-24 * time.Hour)
	case "7d":
		since = now.AddDate(0, 0, -7)
	case "30d", "":
		since = now.AddDate(0, 0, -30)
	}
	if since.Before(retentionCutoff) {
		since = retentionCutoff
	}

	items, total, err := h.repo.List(c.Request.Context(), ListQuery{
		Limit:  limit,
		Offset: offset,
		Actor:  strings.TrimSpace(c.Query("actor")),
		Method: strings.ToUpper(strings.TrimSpace(c.Query("method"))),
		Since:  since,
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{
		"items":          items,
		"total":          total,
		"retention_days": h.repo.RetentionDays(),
	})
}
