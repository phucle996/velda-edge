package audit

import (
	"context"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/auth"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

type Entry struct {
	ID         int64     `json:"id"`
	RequestID  string    `json:"request_id"`
	ActorID    string    `json:"actor_id"`
	ActorName  string    `json:"actor_name"`
	Method     string    `json:"method"`
	Path       string    `json:"path"`
	StatusCode int       `json:"status_code"`
	RemoteIP   string    `json:"remote_ip"`
	DurationMs int64     `json:"duration_ms"`
	Detail     string    `json:"detail"`
	CreatedAt  time.Time `json:"created_at"`
}

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) Insert(ctx context.Context, e Entry) {
	_, _ = r.store.Exec(ctx, `
		INSERT INTO audit_logs (request_id, actor_id, actor_name, method, path, status_code, remote_ip, duration_ms, detail)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
	`, e.RequestID, e.ActorID, e.ActorName, e.Method, e.Path, e.StatusCode, e.RemoteIP, e.DurationMs, e.Detail)
}

func (r *Repository) List(ctx context.Context, limit, offset int, actor, method string) ([]Entry, int64, error) {
	pattern := "%" + strings.ToLower(actor) + "%"
	var total int64
	if err := r.store.QueryRow(ctx, `
		SELECT COUNT(*) FROM audit_logs
		WHERE (? = '' OR LOWER(actor_name) LIKE ?)
		  AND (? = '' OR method = ?)
	`, actor, pattern, method, method).Scan(&total); err != nil {
		return nil, 0, httpx.Internal("count audit logs", err)
	}

	rows, err := r.store.Query(ctx, `
		SELECT id, request_id, actor_id, actor_name, method, path, status_code, remote_ip, duration_ms, detail, created_at
		FROM audit_logs
		WHERE (? = '' OR LOWER(actor_name) LIKE ?)
		  AND (? = '' OR method = ?)
		ORDER BY id DESC
		LIMIT ? OFFSET ?
	`, actor, pattern, method, method, limit, offset)
	if err != nil {
		return nil, 0, httpx.Internal("list audit logs", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Entry
	for rows.Next() {
		var e Entry
		if err := rows.Scan(&e.ID, &e.RequestID, &e.ActorID, &e.ActorName, &e.Method, &e.Path, &e.StatusCode, &e.RemoteIP, &e.DurationMs, &e.Detail, db.ScanTime(&e.CreatedAt)); err != nil {
			return nil, 0, httpx.Internal("scan audit log", err)
		}
		out = append(out, e)
	}
	if out == nil {
		out = []Entry{}
	}
	return out, total, nil
}

func Middleware(repo *Repository) gin.HandlerFunc {
	return func(c *gin.Context) {
		start := time.Now()
		c.Next()
		actor := auth.ActorFromContext(c)
		rid, _ := c.Get("request_id")
		ridStr, _ := rid.(string)
		repo.Insert(context.Background(), Entry{
			RequestID:  ridStr,
			ActorID:    actor.ID,
			ActorName:  actor.Username,
			Method:     c.Request.Method,
			Path:       c.Request.URL.Path,
			StatusCode: c.Writer.Status(),
			RemoteIP:   c.ClientIP(),
			DurationMs: time.Since(start).Milliseconds(),
		})
	}
}

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	v1.GET("/audit-logs", mw.Admin, mw.Perm("audit:read"), func(c *gin.Context) {
		limit := 100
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
		items, total, err := repo.List(c.Request.Context(), limit, offset, strings.TrimSpace(c.Query("actor")), strings.ToUpper(strings.TrimSpace(c.Query("method"))))
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{"items": items, "total": total})
	})
}
