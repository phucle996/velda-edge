package db

import (
	"context"
	"testing"
)

func TestRebindAndSQLiteMigrationIdempotency(t *testing.T) {
	got := rebind(DialectPostgres, "SELECT * FROM audit_logs WHERE actor = ? AND path <> '/a?b=1' AND method = ?")
	want := "SELECT * FROM audit_logs WHERE actor = $1 AND path <> '/a?b=1' AND method = $2"
	if got != want {
		t.Fatalf("rebind mismatch:\ngot:  %s\nwant: %s", got, want)
	}

	ctx := context.Background()
	store, err := Open(ctx, "", ":memory:")
	if err != nil {
		t.Fatalf("open sqlite: %v", err)
	}
	defer store.Close()

	if err := store.Migrate(ctx); err != nil {
		t.Fatalf("re-run migrate: %v", err)
	}
}
