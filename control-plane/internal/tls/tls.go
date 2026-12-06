package tls

import (
	"context"
	cryptotls "crypto/tls"
	"crypto/x509"
	"database/sql"
	"encoding/json"
	"encoding/pem"
	"errors"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

type Profile struct {
	ID          string    `json:"id"`
	SNI         []string  `json:"sni"`
	CertPEM     string    `json:"cert_pem"`
	KeyPEM      string    `json:"key_pem"`
	ClientCAPEM *string   `json:"client_ca_pem,omitempty"`
	Versions    []string  `json:"versions"`
	ALPN        []string  `json:"alpn"`
	Enabled     bool      `json:"enabled"`
	Version     int64     `json:"version"`
	CreatedAt   time.Time `json:"created_at"`
	UpdatedAt   time.Time `json:"updated_at"`
}

type UpsertRequest struct {
	ID          string   `json:"id,omitempty"`
	SNI         []string `json:"sni,omitempty"`
	CertPEM     string   `json:"cert_pem"`
	KeyPEM      string   `json:"key_pem"`
	ClientCAPEM *string  `json:"client_ca_pem,omitempty"`
	Versions    []string `json:"versions,omitempty"`
	ALPN        []string `json:"alpn,omitempty"`
	Enabled     *bool    `json:"enabled,omitempty"`
}

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := httpx.ValidateSlugID(id); err != nil {
		return err
	}
	req.CertPEM = strings.TrimSpace(req.CertPEM)
	req.KeyPEM = strings.TrimSpace(req.KeyPEM)
	if req.CertPEM == "" || req.KeyPEM == "" {
		return httpx.Validation("missing_pem", "cert_pem and key_pem are required")
	}

	if _, err := cryptotls.X509KeyPair([]byte(req.CertPEM), []byte(req.KeyPEM)); err != nil {
		return httpx.Validation("invalid_keypair", fmt.Sprintf("cert_pem/key_pem mismatch or invalid: %v", err))
	}

	extractedSNIs, err := extractSNIsFromPEM(req.CertPEM)
	if err != nil {
		return httpx.Validation("invalid_cert", err.Error())
	}
	if len(req.SNI) == 0 {
		req.SNI = extractedSNIs
	}
	if len(req.SNI) == 0 {
		return httpx.Validation("missing_sni", "certificate has no DNS SAN/CN and sni list is empty")
	}

	if req.ClientCAPEM != nil {
		trimmed := strings.TrimSpace(*req.ClientCAPEM)
		if trimmed == "" {
			req.ClientCAPEM = nil
		} else {
			pool := x509.NewCertPool()
			if !pool.AppendCertsFromPEM([]byte(trimmed)) {
				return httpx.Validation("invalid_client_ca", "client_ca_pem contains no valid PEM certificate")
			}
			req.ClientCAPEM = &trimmed
		}
	}

	if len(req.Versions) == 0 {
		req.Versions = []string{"tls1.3"}
	} else {
		clean := make([]string, 0, len(req.Versions))
		for _, v := range req.Versions {
			lv := strings.ToLower(strings.TrimSpace(v))
			if lv != "tls1.2" && lv != "tls1.3" {
				return httpx.Validation("invalid_tls_version", fmt.Sprintf("unsupported TLS version %q (expected tls1.2 or tls1.3)", v))
			}
			clean = append(clean, lv)
		}
		req.Versions = clean
	}

	if len(req.ALPN) == 0 {
		req.ALPN = []string{"h2", "http/1.1"}
	} else {
		clean := make([]string, 0, len(req.ALPN))
		for _, a := range req.ALPN {
			la := strings.ToLower(strings.TrimSpace(a))
			if la != "" {
				clean = append(clean, la)
			}
		}
		req.ALPN = clean
	}
	return nil
}

func extractSNIsFromPEM(certPEM string) ([]string, error) {
	block, _ := pem.Decode([]byte(certPEM))
	if block == nil {
		return nil, fmt.Errorf("failed to decode certificate PEM")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("parse x509 certificate: %w", err)
	}
	seen := map[string]bool{}
	var snis []string
	for _, dns := range cert.DNSNames {
		d := strings.ToLower(strings.TrimSpace(dns))
		if d != "" && !seen[d] {
			seen[d] = true
			snis = append(snis, d)
		}
	}
	if len(snis) == 0 {
		cn := strings.ToLower(strings.TrimSpace(cert.Subject.CommonName))
		if cn != "" {
			snis = append(snis, cn)
		}
	}
	return snis, nil
}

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

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	g := v1.Group("/tls", mw.Admin)
	g.GET("", mw.Perm("config:read"), func(c *gin.Context) {
		q, err := httpx.ParsePageQuery(c)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		items, total, err := repo.List(c.Request.Context(), q)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{"items": items, "total": total})
	})
	g.GET("/:id", mw.Perm("config:read"), func(c *gin.Context) {
		item, err := repo.Get(c.Request.Context(), c.Param("id"))
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		httpx.SetVersionETag(c, item.Version)
		c.JSON(http.StatusOK, item)
	})
	g.POST("", mw.Perm("config:write"), mw.Audit, func(c *gin.Context) {
		var req UpsertRequest
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		id := strings.TrimSpace(req.ID)
		if id == "" {
			id = httpx.NewID("tls")
		}
		if err := ValidateAndNormalize(id, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		item, created, err := repo.Upsert(c.Request.Context(), id, req, nil)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		httpx.SetVersionETag(c, item.Version)
		code := http.StatusOK
		if created {
			code = http.StatusCreated
		}
		c.JSON(code, item)
	})
	g.PUT("/:id", mw.Perm("config:write"), mw.Audit, func(c *gin.Context) {
		var req UpsertRequest
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		ifMatch, err := httpx.ParseIfMatchVersion(c)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		id := strings.TrimSpace(c.Param("id"))
		if err := ValidateAndNormalize(id, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		item, created, err := repo.Upsert(c.Request.Context(), id, req, ifMatch)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		httpx.SetVersionETag(c, item.Version)
		code := http.StatusOK
		if created {
			code = http.StatusCreated
		}
		c.JSON(code, item)
	})
	g.DELETE("/:id", mw.Perm("config:write"), mw.Audit, func(c *gin.Context) {
		if err := repo.Delete(c.Request.Context(), c.Param("id")); err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.Status(http.StatusNoContent)
	})
}
