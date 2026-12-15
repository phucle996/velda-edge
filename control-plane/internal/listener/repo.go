package listener

import (
	"context"
	"encoding/json"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) List(ctx context.Context, limit, offset int, enabled *bool) ([]Listener, int64, error) {
	where := ""
	var args []any
	if enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *enabled)
	}

	args = append(args, limit, offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, address, transport_protocol, application_protocol,
		       streaming_json, tls_enabled, telemetry_sampling_json, xdp_json, protocol_config_json,
		       enabled, version, created_at, updated_at, COUNT(*) OVER() AS total_count
		FROM listeners`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, args...)
	if err != nil {
		return nil, 0, errx.Internal("list listeners", err)
	}
	defer func() { _ = rows.Close() }()

	var total int64
	out := []Listener{}
	for rows.Next() {
		var l Listener
		var streamRaw, samplingRaw, xdpRaw, protoRaw json.RawMessage
		if err := rows.Scan(
			&l.ID, &l.Address, &l.TransportProtocol, &l.ApplicationProtocol,
			db.ScanJSON(&streamRaw), &l.TLSEnabled, db.ScanJSON(&samplingRaw), db.ScanJSON(&xdpRaw), db.ScanJSON(&protoRaw),
			&l.Enabled, &l.Version, db.ScanTime(&l.CreatedAt), db.ScanTime(&l.UpdatedAt), &total,
		); err != nil {
			return nil, 0, errx.Internal("scan listener", err)
		}
		if err := json.Unmarshal(streamRaw, &l.Streaming); err != nil || l.Streaming == nil {
			l.Streaming = []string{}
		}
		if len(samplingRaw) > 0 {
			l.TelemetrySampling = samplingRaw
		}
		if len(xdpRaw) > 0 && string(xdpRaw) != "null" {
			l.XDP = xdpRaw
		}
		if len(protoRaw) > 0 {
			l.ProtocolConfig = protoRaw
		} else {
			l.ProtocolConfig = json.RawMessage(`{}`)
		}
		out = append(out, l)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, errx.Internal("iterate listeners", err)
	}
	return out, total, nil
}
