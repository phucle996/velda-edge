package sync

import (
	"context"
	"crypto/x509"
	"encoding/pem"
	"fmt"
	"strings"
	"time"
)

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
