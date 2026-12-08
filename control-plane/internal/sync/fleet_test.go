package sync

import (
	"context"
	"path/filepath"
	"testing"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
)

func TestFleetPersistenceAcrossReplicas(t *testing.T) {
	ctx := context.Background()
	store, err := db.Open(ctx, "", filepath.Join(t.TempDir(), "fleet.db"))
	if err != nil {
		t.Fatalf("open db: %v", err)
	}
	defer store.Close()

	replicaA := &Service{store: store}
	replicaA.cached.Store(&cachedSnapshot{Revision: 10, ConfigHash: "abc"})
	replicaA.RecordNodePoll(ctx, "edge-1", "10.0.0.1", 10, "abc", "")
	replicaA.RecordNodePoll(ctx, "edge-2", "10.0.0.2", 9, "old", "bad tls")

	replicaB := &Service{store: store}
	replicaB.cached.Store(&cachedSnapshot{Revision: 10, ConfigHash: "abc"})

	nodes, summary := replicaB.ListNodes(ctx)
	if summary.Total != 2 || summary.Synced != 1 || summary.Errored != 1 {
		t.Fatalf("unexpected summary from replica B: %+v", summary)
	}
	if len(nodes) != 2 || nodes[0].NodeID != "edge-1" || nodes[0].State != "synced" || nodes[1].NodeID != "edge-2" || nodes[1].State != "error" {
		t.Fatalf("unexpected nodes from replica B: %+v", nodes)
	}
}
