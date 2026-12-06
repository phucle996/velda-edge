package audit

import (
	"context"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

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
