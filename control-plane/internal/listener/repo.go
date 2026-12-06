package listener

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) List(ctx context.Context, q httpx.PageQuery) ([]Listener, int64, error) {
	where := ""
	var args []any
	if q.Enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *q.Enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM listeners"+where, args...).Scan(&total); err != nil {
		return nil, 0, httpx.Internal("count listeners", err)
	}

	listArgs := append(append([]any{}, args...), q.Limit, q.Offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, address, transport_protocol, application_protocol,
		       streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json,
		       enabled, version, created_at, updated_at
		FROM listeners`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, httpx.Internal("list listeners", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Listener
	for rows.Next() {
		item, err := scanListener(rows)
		if err != nil {
			return nil, 0, httpx.Internal("scan listener", err)
		}
		out = append(out, item)
	}
	if out == nil {
		out = []Listener{}
	}
	return out, total, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*Listener, error) {
	row := r.store.QueryRow(ctx, `
		SELECT id, address, transport_protocol, application_protocol,
		       streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json,
		       enabled, version, created_at, updated_at
		FROM listeners WHERE id = ?
	`, id)
	item, err := scanListener(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("listener_not_found", fmt.Sprintf("listener %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get listener", err)
	}
	return &item, nil
}

func (r *Repository) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Listener, bool, error) {
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	streamBytes, _ := json.Marshal(req.Streaming)

	var existingVer int64
	err := r.store.QueryRow(ctx, `SELECT version FROM listeners WHERE id = ?`, id).Scan(&existingVer)
	exists := err == nil
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, false, httpx.Internal("check listener", err)
	}
	if exists && ifMatch != nil && *ifMatch != existingVer {
		return nil, false, httpx.PreconditionFailed("version_mismatch", fmt.Sprintf("expected version %d, current is %d", *ifMatch, existingVer))
	}

	var sampling any
	if len(req.TelemetrySampling) > 0 {
		sampling = string(req.TelemetrySampling)
	}

	var row *sql.Row
	if !exists {
		row = r.store.QueryRow(ctx, `
			INSERT INTO listeners (
				id, address, transport_protocol, application_protocol, application_version,
				streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json, enabled, version
			) VALUES (?,?,?,?,NULL,?,?,?,?,?,1)
			RETURNING id, address, transport_protocol, application_protocol,
			          streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json,
			          enabled, version, created_at, updated_at
		`, id, req.Address, req.TransportProtocol, req.ApplicationProtocol,
			string(streamBytes), req.TLSEnabled, sampling, string(req.ProtocolConfig), enabled)
	} else {
		row = r.store.QueryRow(ctx, `
			UPDATE listeners SET
				address = ?,
				transport_protocol = ?,
				application_protocol = ?,
				application_version = NULL,
				streaming_json = ?,
				tls_enabled = ?,
				telemetry_sampling_json = ?,
				protocol_config_json = ?,
				enabled = ?,
				version = version + 1,
				updated_at = ?
			WHERE id = ?
			RETURNING id, address, transport_protocol, application_protocol,
			          streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json,
			          enabled, version, created_at, updated_at
		`, req.Address, req.TransportProtocol, req.ApplicationProtocol,
			string(streamBytes), req.TLSEnabled, sampling, string(req.ProtocolConfig), enabled, r.store.NowArg(), id)
	}

	item, err := scanListener(row)
	if err != nil {
		return nil, false, httpx.Internal("upsert listener", err)
	}
	return &item, !exists, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	var refCount int64
	if err := r.store.QueryRow(ctx, `SELECT COUNT(*) FROM routes WHERE listener_id = ?`, id).Scan(&refCount); err != nil {
		return httpx.Internal("check listener references", err)
	}
	if refCount > 0 {
		return httpx.Conflict("listener_in_use", fmt.Sprintf("listener %q is referenced by %d route(s)", id, refCount), nil)
	}
	res, err := r.store.Exec(ctx, `DELETE FROM listeners WHERE id = ?`, id)
	if err != nil {
		return httpx.Internal("delete listener", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return httpx.NotFound("listener_not_found", fmt.Sprintf("listener %q not found", id))
	}
	return nil
}

type scanner interface {
	Scan(dest ...any) error
}

func scanListener(s scanner) (Listener, error) {
	var l Listener
	var streamRaw, samplingRaw, protoRaw json.RawMessage
	if err := s.Scan(
		&l.ID, &l.Address, &l.TransportProtocol, &l.ApplicationProtocol,
		db.ScanJSON(&streamRaw), &l.TLSEnabled, db.ScanJSON(&samplingRaw), db.ScanJSON(&protoRaw),
		&l.Enabled, &l.Version, db.ScanTime(&l.CreatedAt), db.ScanTime(&l.UpdatedAt),
	); err != nil {
		return Listener{}, err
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
	return l, nil
}
