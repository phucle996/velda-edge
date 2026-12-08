package tls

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

func (r *Repository) List(ctx context.Context, limit, offset int, enabled *bool) ([]Profile, int64, error) {
	where := ""
	var args []any
	if enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM tls_profiles"+where, args...).Scan(&total); err != nil {
		return nil, 0, errx.Internal("count tls_profiles", err)
	}

	listArgs := append(append([]any{}, args...), limit, offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, sni_json, cert_pem, key_pem, client_ca_pem, versions_json, alpn_json,
		       enabled, version, created_at, updated_at
		FROM tls_profiles`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, errx.Internal("list tls_profiles", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Profile
	for rows.Next() {
		var p Profile
		var sniRaw, verRaw, alpnRaw json.RawMessage
		if err := rows.Scan(
			&p.ID, db.ScanJSON(&sniRaw), &p.CertPEM, &p.KeyPEM, &p.ClientCAPEM, db.ScanJSON(&verRaw), db.ScanJSON(&alpnRaw),
			&p.Enabled, &p.Version, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt),
		); err != nil {
			return nil, 0, errx.Internal("scan tls_profile", err)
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
		out = append(out, p)
	}
	if out == nil {
		out = []Profile{}
	}
	return out, total, nil
}
