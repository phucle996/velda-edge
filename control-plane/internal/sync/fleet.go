package sync

import (
	"context"
	"crypto/x509"
	"encoding/pem"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
)

const (
	HeaderNodeID         = "X-Velda-Node-Id"
	HeaderSyncError      = "X-Velda-Sync-Error"
	staleThreshold       = 30 * time.Second
	heartbeatFlushWindow = 5 * time.Second
)

type nodeRecord struct {
	NodeID          string
	RemoteIP        string
	AppliedRevision uint64
	ConfigHash      string
	LastError       string
	LastSeenAt      time.Time
	LastPersistedAt time.Time
	PollCount       uint64
}

type NodeStatus struct {
	NodeID          string    `json:"node_id"`
	RemoteIP        string    `json:"remote_ip"`
	AppliedRevision uint64    `json:"applied_revision"`
	TargetRevision  uint64    `json:"target_revision"`
	ConfigHash      string    `json:"config_hash"`
	LastError       string    `json:"last_error,omitempty"`
	State           string    `json:"state"`
	LastSeenAt      time.Time `json:"last_seen_at"`
	SeenAgoSeconds  int64     `json:"seen_ago_seconds"`
	PollCount       uint64    `json:"poll_count"`
}

type FleetSummary struct {
	Total   int `json:"total"`
	Synced  int `json:"synced"`
	Drifted int `json:"drifted"`
	Errored int `json:"errored"`
	Stale   int `json:"stale"`
}

func (s *Service) RecordNodePoll(ctx context.Context, nodeID, remoteIP string, appliedRev uint64, configHash, syncErr string) {
	nodeID = strings.TrimSpace(nodeID)
	if nodeID == "" {
		nodeID = strings.TrimSpace(remoteIP)
	}
	if nodeID == "" {
		return
	}
	if len(nodeID) > 128 {
		nodeID = nodeID[:128]
	}
	syncErr = strings.TrimSpace(syncErr)
	if len(syncErr) > 256 {
		syncErr = syncErr[:256]
	}

	now := time.Now().UTC()
	s.fleetMu.Lock()
	if s.nodes == nil {
		s.nodes = make(map[string]*nodeRecord, 8)
	}
	dropFallback := false
	if remoteIP != "" && nodeID != remoteIP {
		if _, had := s.nodes[remoteIP]; had {
			delete(s.nodes, remoteIP)
			dropFallback = true
		}
	}
	rec, ok := s.nodes[nodeID]
	isNew := !ok
	if !ok {
		rec = &nodeRecord{NodeID: nodeID}
		s.nodes[nodeID] = rec
	}
	effectiveHash := rec.ConfigHash
	if configHash != "" {
		effectiveHash = configHash
	}
	stateChanged := rec.RemoteIP != remoteIP ||
		rec.AppliedRevision != appliedRev ||
		rec.ConfigHash != effectiveHash ||
		rec.LastError != syncErr
	rec.RemoteIP = remoteIP
	rec.AppliedRevision = appliedRev
	rec.ConfigHash = effectiveHash
	rec.LastError = syncErr
	rec.LastSeenAt = now
	rec.PollCount++

	shouldPersist := isNew || stateChanged || dropFallback || now.Sub(rec.LastPersistedAt) >= heartbeatFlushWindow
	var snap nodeRecord
	if shouldPersist {
		rec.LastPersistedAt = now
		snap = *rec
	}
	s.fleetMu.Unlock()

	if !shouldPersist || s.store == nil {
		return
	}
	if dropFallback {
		_, _ = s.store.Exec(ctx, `DELETE FROM fleet_nodes WHERE node_id = ?`, remoteIP)
	}
	_, _ = s.store.Exec(ctx, `
		INSERT INTO fleet_nodes (node_id, remote_ip, applied_revision, config_hash, last_error, poll_count, last_seen_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(node_id) DO UPDATE SET
			remote_ip = excluded.remote_ip,
			applied_revision = excluded.applied_revision,
			config_hash = excluded.config_hash,
			last_error = excluded.last_error,
			poll_count = CASE
				WHEN excluded.poll_count > fleet_nodes.poll_count THEN excluded.poll_count
				ELSE fleet_nodes.poll_count + 1
			END,
			last_seen_at = excluded.last_seen_at
	`, snap.NodeID, snap.RemoteIP, int64(snap.AppliedRevision), snap.ConfigHash, snap.LastError, int64(snap.PollCount), s.store.TimeArg(snap.LastSeenAt))
}

func (s *Service) ListNodes(ctx context.Context) ([]NodeStatus, FleetSummary) {
	var activeRev uint64
	if snap := s.cached.Load(); snap != nil {
		activeRev = snap.Revision
	}
	now := time.Now().UTC()

	merged := make(map[string]nodeRecord, 8)
	if s.store != nil {
		if rows, err := s.store.Query(ctx, `
			SELECT node_id, remote_ip, applied_revision, config_hash, last_error, poll_count, last_seen_at
			FROM fleet_nodes
		`); err == nil {
			for rows.Next() {
				var rec nodeRecord
				var appliedRev, pollCount int64
				if rows.Scan(&rec.NodeID, &rec.RemoteIP, &appliedRev, &rec.ConfigHash, &rec.LastError, &pollCount, db.ScanTime(&rec.LastSeenAt)) == nil {
					if appliedRev > 0 {
						rec.AppliedRevision = uint64(appliedRev)
					}
					if pollCount > 0 {
						rec.PollCount = uint64(pollCount)
					}
					merged[rec.NodeID] = rec
				}
			}
			_ = rows.Close()
		}
	}

	s.fleetMu.RLock()
	for id, rec := range s.nodes {
		if prev, ok := merged[id]; !ok || rec.LastSeenAt.After(prev.LastSeenAt) {
			merged[id] = *rec
		}
	}
	s.fleetMu.RUnlock()

	out := make([]NodeStatus, 0, len(merged))
	var summary FleetSummary
	for _, rec := range merged {
		age := now.Sub(rec.LastSeenAt)
		if age < 0 {
			age = 0
		}
		state := "synced"
		if age > staleThreshold {
			state = "stale"
			summary.Stale++
		} else if rec.LastError != "" {
			state = "error"
			summary.Errored++
		} else if activeRev > 0 && rec.AppliedRevision < activeRev {
			state = "drifted"
			summary.Drifted++
		} else {
			summary.Synced++
		}
		summary.Total++
		out = append(out, NodeStatus{
			NodeID:          rec.NodeID,
			RemoteIP:        rec.RemoteIP,
			AppliedRevision: rec.AppliedRevision,
			TargetRevision:  activeRev,
			ConfigHash:      rec.ConfigHash,
			LastError:       rec.LastError,
			State:           state,
			LastSeenAt:      rec.LastSeenAt,
			SeenAgoSeconds:  int64(age.Seconds()),
			PollCount:       rec.PollCount,
		})
	}

	sort.Slice(out, func(i, j int) bool {
		return out[i].NodeID < out[j].NodeID
	})
	return out, summary
}

func (s *Service) RenderMetrics(ctx context.Context) string {
	var sb strings.Builder
	sb.WriteString("# HELP velda_cp_up Whether the Velda Control Plane is up.\n")
	sb.WriteString("# TYPE velda_cp_up gauge\n")
	sb.WriteString("velda_cp_up 1\n")

	var activeRev uint64
	if snap := s.cached.Load(); snap != nil {
		activeRev = snap.Revision
	}
	sb.WriteString("# HELP velda_cp_active_revision Currently active published configuration revision.\n")
	sb.WriteString("# TYPE velda_cp_active_revision gauge\n")
	fmt.Fprintf(&sb, "velda_cp_active_revision %d\n", activeRev)

	sb.WriteString("# HELP velda_cp_sync_polls_total Total sync snapshot poll requests handled.\n")
	sb.WriteString("# TYPE velda_cp_sync_polls_total counter\n")
	fmt.Fprintf(&sb, "velda_cp_sync_polls_total{result=\"ok\"} %d\n", s.syncPollsOK.Load())
	fmt.Fprintf(&sb, "velda_cp_sync_polls_total{result=\"not_modified\"} %d\n", s.syncPollsNotModified.Load())
	fmt.Fprintf(&sb, "velda_cp_sync_polls_total{result=\"error\"} %d\n", s.syncPollsError.Load())

	_, fleet := s.ListNodes(ctx)
	sb.WriteString("# HELP velda_cp_fleet_nodes Connected Data Plane nodes by sync state.\n")
	sb.WriteString("# TYPE velda_cp_fleet_nodes gauge\n")
	fmt.Fprintf(&sb, "velda_cp_fleet_nodes{state=\"synced\"} %d\n", fleet.Synced)
	fmt.Fprintf(&sb, "velda_cp_fleet_nodes{state=\"drifted\"} %d\n", fleet.Drifted)
	fmt.Fprintf(&sb, "velda_cp_fleet_nodes{state=\"error\"} %d\n", fleet.Errored)
	fmt.Fprintf(&sb, "velda_cp_fleet_nodes{state=\"stale\"} %d\n", fleet.Stale)

	if s.tlsRepo != nil {
		if profiles, _, err := s.tlsRepo.List(ctx, 500, 0, nil); err == nil && len(profiles) > 0 {
			sb.WriteString("# HELP velda_cp_tls_cert_expiry_seconds Seconds until TLS certificate expiry (negative if expired).\n")
			sb.WriteString("# TYPE velda_cp_tls_cert_expiry_seconds gauge\n")
			now := time.Now().UTC()
			for _, p := range profiles {
				if !p.Enabled {
					continue
				}
				if block, _ := pem.Decode([]byte(p.CertPEM)); block != nil {
					if cert, err := x509.ParseCertificate(block.Bytes); err == nil {
						secs := cert.NotAfter.Sub(now).Seconds()
						fmt.Fprintf(&sb, "velda_cp_tls_cert_expiry_seconds{id=%q} %.0f\n", p.ID, secs)
					}
				}
			}
		}
	}
	return sb.String()
}
