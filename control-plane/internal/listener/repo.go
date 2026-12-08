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

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM listeners"+where, args...).Scan(&total); err != nil {
		return nil, 0, errx.Internal("count listeners", err)
	}

	listArgs := append(append([]any{}, args...), limit, offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, address, transport_protocol, application_protocol,
		       streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json,
		       enabled, version, created_at, updated_at
		FROM listeners`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, errx.Internal("list listeners", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Listener
	for rows.Next() {
		var l Listener
		var streamRaw, samplingRaw, protoRaw json.RawMessage
		if err := rows.Scan(
			&l.ID, &l.Address, &l.TransportProtocol, &l.ApplicationProtocol,
			db.ScanJSON(&streamRaw), &l.TLSEnabled, db.ScanJSON(&samplingRaw), db.ScanJSON(&protoRaw),
			&l.Enabled, &l.Version, db.ScanTime(&l.CreatedAt), db.ScanTime(&l.UpdatedAt),
		); err != nil {
			return nil, 0, errx.Internal("scan listener", err)
		}
		if err := json.Unmarshal(streamRaw, &l.Streaming); err != nil || l.Streaming == nil {
			l.Streaming = []string{}
		}
		if len(samplingRaw) > 0 {
			l.TelemetrySampling = samplingRaw
		}
		if len(protoRaw) > 0 {
			l.ProtocolConfig = protoRaw
		} else {
			l.ProtocolConfig = json.RawMessage(`{}`)
		}
		out = append(out, l)
	}
	if out == nil {
		out = []Listener{}
	}
	return out, total, nil
}
