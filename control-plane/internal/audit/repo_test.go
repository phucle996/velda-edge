package audit

import (
	"context"
	"testing"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
)

func openTestRepo(t *testing.T, opts Options) (*db.Store, *Repository) {
	t.Helper()
	store, err := db.Open(context.Background(), "", ":memory:")
	if err != nil {
		t.Fatalf("db.Open: %v", err)
	}
	t.Cleanup(store.Close)
	repo := NewRepository(store, opts)
	t.Cleanup(repo.Close)
	return store, repo
}

func TestBatchEncodeListAndFilter(t *testing.T) {
	ctx := context.Background()
	_, repo := openTestRepo(t, Options{RetentionDays: 30, BatchSize: 4})

	now := time.Now().UTC().Truncate(time.Millisecond)
	entries := []Entry{
		{RequestID: "r1", ActorName: "alice", Method: "POST", Path: "/api/v1/listeners", StatusCode: 201, RemoteIP: "10.0.0.1", DurationMs: 4, CreatedAt: now.Add(-48 * time.Hour)},
		{RequestID: "r2", ActorName: "bob", Method: "PUT", Path: "/api/v1/routes/rt_1", StatusCode: 200, RemoteIP: "10.0.0.2", DurationMs: 7, CreatedAt: now.Add(-2 * time.Hour)},
		{RequestID: "r3", ActorName: "alice", Method: "PATCH", Path: "/api/v1/users/u1", StatusCode: 200, RemoteIP: "10.0.0.1", DurationMs: 2, CreatedAt: now.Add(-1 * time.Hour)},
		{RequestID: "r4", ActorName: "admin", Method: "DELETE", Path: "/api/v1/tokens/t1", StatusCode: 204, RemoteIP: "10.0.0.3", DurationMs: 1, CreatedAt: now.Add(-5 * time.Minute)},
	}
	if err := repo.InsertBatch(ctx, entries); err != nil {
		t.Fatalf("InsertBatch: %v", err)
	}

	items, total, err := repo.List(ctx, ListQuery{Limit: 2, Offset: 1, Since: now.AddDate(0, 0, -7)})
	if err != nil {
		t.Fatalf("List: %v", err)
	}
	if total != 4 || len(items) != 2 || items[0].RequestID != "r3" || items[1].RequestID != "r2" {
		t.Fatalf("unexpected page: total=%d items=%+v", total, items)
	}

	items, total, err = repo.List(ctx, ListQuery{Limit: 10, Actor: "ali", Method: "PATCH", Since: now.Add(-24 * time.Hour)})
	if err != nil {
		t.Fatalf("List filtered: %v", err)
	}
	if total != 1 || len(items) != 1 || items[0].RequestID != "r3" {
		t.Fatalf("unexpected filtered result: total=%d items=%+v", total, items)
	}
}

func TestAsyncFlushAndPrune(t *testing.T) {
	ctx := context.Background()
	_, repo := openTestRepo(t, Options{
		RetentionDays: 30,
		BatchSize:     16,
		FlushInterval: 20 * time.Millisecond,
		PruneInterval: time.Hour,
	})
	repo.Start(ctx)

	now := time.Now().UTC().Truncate(time.Millisecond)
	repo.Enqueue(Entry{RequestID: "old", ActorName: "admin", Method: "POST", Path: "/old", StatusCode: 200, CreatedAt: now.AddDate(0, 0, -35)})
	if err := repo.Flush(ctx); err != nil {
		t.Fatalf("Flush old: %v", err)
	}
	repo.Enqueue(Entry{RequestID: "fresh", ActorName: "admin", Method: "POST", Path: "/fresh", StatusCode: 201, CreatedAt: now})
	if err := repo.Flush(ctx); err != nil {
		t.Fatalf("Flush fresh: %v", err)
	}

	pruned, err := repo.PruneExpired(ctx)
	if err != nil {
		t.Fatalf("PruneExpired: %v", err)
	}
	if pruned != 1 {
		t.Fatalf("expected 1 pruned batch, got %d", pruned)
	}

	items, total, err := repo.List(ctx, ListQuery{Limit: 10, Since: now.AddDate(0, 0, -40)})
	if err != nil {
		t.Fatalf("List: %v", err)
	}
	if total != 1 || len(items) != 1 || items[0].RequestID != "fresh" {
		t.Fatalf("expected only fresh entry, got total=%d items=%+v", total, items)
	}
}

func TestMigrateLegacy(t *testing.T) {
	ctx := context.Background()
	store, repo := openTestRepo(t, Options{RetentionDays: 30, BatchSize: 2})

	if _, err := store.Exec(ctx, `
		INSERT INTO audit_logs (request_id, actor_id, actor_name, method, path, status_code, remote_ip, duration_ms, detail)
		VALUES ('leg1', 'u1', 'admin', 'POST', '/api/v1/listeners', 201, '127.0.0.1', 5, ''),
		       ('leg2', 'u1', 'admin', 'DELETE', '/api/v1/routes/r1', 204, '127.0.0.1', 3, ''),
		       ('leg3', 'u2', 'ops', 'PUT', '/api/v1/upstreams/up1', 200, '127.0.0.1', 8, '')
	`); err != nil {
		t.Fatalf("seed legacy audit_logs: %v", err)
	}

	n, err := repo.MigrateLegacy(ctx)
	if err != nil {
		t.Fatalf("MigrateLegacy: %v", err)
	}
	if n != 3 {
		t.Fatalf("expected 3 migrated rows, got %d", n)
	}

	n2, err := repo.MigrateLegacy(ctx)
	if err != nil || n2 != 0 {
		t.Fatalf("second MigrateLegacy expected (0, nil), got (%d, %v)", n2, err)
	}

	items, total, err := repo.List(ctx, ListQuery{Limit: 10})
	if err != nil {
		t.Fatalf("List after migrate: %v", err)
	}
	if total != 3 || len(items) != 3 {
		t.Fatalf("expected 3 entries after migrate, got total=%d len=%d", total, len(items))
	}
}
