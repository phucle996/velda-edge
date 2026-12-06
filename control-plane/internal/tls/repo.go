package tls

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

func (r *Repository) List(ctx context.Context, q httpx.PageQuery) ([]Profile, int64, error) {
	where := ""
	var args []any
	if q.Enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *q.Enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM tls_profiles"+where, args...).Scan(&total); err != nil {
		return nil, 0, httpx.Internal("count tls_profiles", err)
	}

	listArgs := append(append([]any{}, args...), q.Limit, q.Offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, sni_json, cert_pem, key_pem, client_ca_pem, versions_json, alpn_json,
		       enabled, version, created_at, updated_at
		FROM tls_profiles`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, httpx.Internal("list tls_profiles", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Profile
	for rows.Next() {
		item, err := scanProfile(rows)
		if err != nil {
			return nil, 0, httpx.Internal("scan tls_profile", err)
		}
		out = append(out, item)
	}
	if out == nil {
		out = []Profile{}
	}
	return out, total, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*Profile, error) {
	row := r.store.QueryRow(ctx, `
		SELECT id, sni_json, cert_pem, key_pem, client_ca_pem, versions_json, alpn_json,
		       enabled, version, created_at, updated_at
		FROM tls_profiles WHERE id = ?
	`, id)
	item, err := scanProfile(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("tls_not_found", fmt.Sprintf("tls profile %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get tls_profile", err)
	}
	return &item, nil
}

func (r *Repository) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Profile, bool, error) {
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	sniBytes, _ := json.Marshal(req.SNI)
	verBytes, _ := json.Marshal(req.Versions)
	alpnBytes, _ := json.Marshal(req.ALPN)

	var existingVer int64
	err := r.store.QueryRow(ctx, `SELECT version FROM tls_profiles WHERE id = ?`, id).Scan(&existingVer)
	exists := err == nil
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, false, httpx.Internal("check tls_profile", err)
	}
	if exists && ifMatch != nil && *ifMatch != existingVer {
		return nil, false, httpx.PreconditionFailed("version_mismatch", fmt.Sprintf("expected version %d, current is %d", *ifMatch, existingVer))
	}

	var row *sql.Row
	if !exists {
		row = r.store.QueryRow(ctx, `
			INSERT INTO tls_profiles (id, sni_json, cert_pem, key_pem, client_ca_pem, versions_json, alpn_json, enabled, version)
			VALUES (?,?,?,?,?,?,?,?,1)
			RETURNING id, sni_json, cert_pem, key_pem, client_ca_pem, versions_json, alpn_json,
			          enabled, version, created_at, updated_at
		`, id, string(sniBytes), req.CertPEM, req.KeyPEM, req.ClientCAPEM, string(verBytes), string(alpnBytes), enabled)
	} else {
		row = r.store.QueryRow(ctx, `
			UPDATE tls_profiles SET
				sni_json = ?,
				cert_pem = ?,
				key_pem = ?,
				client_ca_pem = ?,
				versions_json = ?,
				alpn_json = ?,
				enabled = ?,
				version = version + 1,
				updated_at = ?
			WHERE id = ?
			RETURNING id, sni_json, cert_pem, key_pem, client_ca_pem, versions_json, alpn_json,
			          enabled, version, created_at, updated_at
		`, string(sniBytes), req.CertPEM, req.KeyPEM, req.ClientCAPEM, string(verBytes), string(alpnBytes), enabled, r.store.NowArg(), id)
	}

	item, err := scanProfile(row)
	if err != nil {
		return nil, false, httpx.Internal("upsert tls_profile", err)
	}
	return &item, !exists, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM tls_profiles WHERE id = ?`, id)
	if err != nil {
		return httpx.Internal("delete tls_profile", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return httpx.NotFound("tls_not_found", fmt.Sprintf("tls profile %q not found", id))
	}
	return nil
}

type scanner interface {
	Scan(dest ...any) error
}

func scanProfile(s scanner) (Profile, error) {
	var p Profile
	var sniRaw, verRaw, alpnRaw json.RawMessage
	if err := s.Scan(
		&p.ID, db.ScanJSON(&sniRaw), &p.CertPEM, &p.KeyPEM, &p.ClientCAPEM, db.ScanJSON(&verRaw), db.ScanJSON(&alpnRaw),
		&p.Enabled, &p.Version, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt),
	); err != nil {
		return Profile{}, err
	}
	_ = json.Unmarshal(sniRaw, &p.SNI)
	_ = json.Unmarshal(verRaw, &p.Versions)
	_ = json.Unmarshal(alpnRaw, &p.ALPN)
	if p.SNI == nil {
		p.SNI = []string{}
	}
	if p.Versions == nil {
		p.Versions = []string{}
	}
	if p.ALPN == nil {
		p.ALPN = []string{}
	}
	return p, nil
}
