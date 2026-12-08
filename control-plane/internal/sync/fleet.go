package sync

import (
	"context"
	"crypto/x509"
	"encoding/pem"
	"fmt"
	"sort"
	"strings"
	"time"
)

const (
	HeaderNodeID    = "X-Velda-Node-Id"
	HeaderSyncError = "X-Velda-Sync-Error"
	staleThreshold  = 30 * time.Second
)

type nodeRecord struct {
	NodeID          string
	RemoteIP        string
	AppliedRevision uint64
	ConfigHash      string
	LastError       string
	LastSeenAt      time.Time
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

func (s *Service) RecordNodePoll(nodeID, remoteIP string, appliedRev uint64, configHash, syncErr string) {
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
	if remoteIP != "" && nodeID != remoteIP {
		delete(s.nodes, remoteIP)
	}
	rec, ok := s.nodes[nodeID]
	if !ok {
		rec = &nodeRecord{NodeID: nodeID}
		s.nodes[nodeID] = rec
	}
	rec.RemoteIP = remoteIP
	rec.AppliedRevision = appliedRev
	if configHash != "" {
		rec.ConfigHash = configHash
	}
	rec.LastError = syncErr
	rec.LastSeenAt = now
	rec.PollCount++
	s.fleetMu.Unlock()
}

func (s *Service) ListNodes() ([]NodeStatus, FleetSummary) {
	var activeRev uint64
	if snap := s.cached.Load(); snap != nil {
		activeRev = snap.Revision
	}
	now := time.Now().UTC()

	s.fleetMu.RLock()
	out := make([]NodeStatus, 0, len(s.nodes))
	var summary FleetSummary
	for _, rec := range s.nodes {
		age := now.Sub(rec.LastSeenAt)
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
	s.fleetMu.RUnlock()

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

	_, fleet := s.ListNodes()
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
