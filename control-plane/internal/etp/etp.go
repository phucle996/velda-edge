package etp

import (
	"context"
	"database/sql"
	"encoding/json"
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

type CatalogEntry struct {
	Kind        string          `json:"kind"`
	Category    string          `json:"category"`
	Description string          `json:"description"`
	Default     json.RawMessage `json:"default_settings"`
}

var Catalog = []CatalogEntry{
	{Kind: "redis", Category: "Cache / State", Description: "Redis RESP3/RESP2 store for rate-limit & cache", Default: json.RawMessage(`{"host":"127.0.0.1","port":6379}`)},
	{Kind: "valkey", Category: "Cache / State", Description: "Valkey in-memory store", Default: json.RawMessage(`{"host":"127.0.0.1","port":6379}`)},
	{Kind: "dragonfly", Category: "Cache / State", Description: "Dragonfly high-throughput cache", Default: json.RawMessage(`{"host":"127.0.0.1","port":6379}`)},
	{Kind: "memcached", Category: "Cache / State", Description: "Memcached binary/text cluster", Default: json.RawMessage(`{"host":"127.0.0.1","port":11211}`)},
	{Kind: "aws_elasticache", Category: "Cache / State", Description: "AWS ElastiCache Redis/Valkey", Default: json.RawMessage(`{"host":"cache.example.cache.amazonaws.com","port":6379}`)},
	{Kind: "gcp_memorystore", Category: "Cache / State", Description: "GCP Memorystore", Default: json.RawMessage(`{"host":"10.0.0.10","port":6379}`)},
	{Kind: "upstash", Category: "Cache / State", Description: "Upstash serverless Redis", Default: json.RawMessage(`{"host":"example.upstash.io","port":6379}`)},
	{Kind: "otlp", Category: "Observability", Description: "OpenTelemetry OTLP/HTTP collector", Default: json.RawMessage(`{"host":"otel-collector","port":4318,"base_path":"/v1"}`)},
	{Kind: "loki", Category: "Observability", Description: "Grafana Loki log push endpoint", Default: json.RawMessage(`{"host":"loki","port":3100,"base_path":"/loki/api/v1/push"}`)},
	{Kind: "clickhouse", Category: "Observability", Description: "ClickHouse HTTP analytics sink", Default: json.RawMessage(`{"host":"clickhouse","port":8123,"database":"velda"}`)},
	{Kind: "elasticsearch", Category: "Observability", Description: "Elasticsearch / OpenSearch sink", Default: json.RawMessage(`{"host":"elasticsearch","port":9200,"index":"velda-logs"}`)},
	{Kind: "statsd", Category: "Observability", Description: "StatsD / DogStatsD UDP metrics sink", Default: json.RawMessage(`{"host":"127.0.0.1","port":8125}`)},
	{Kind: "kafka", Category: "Streaming", Description: "Apache Kafka log/event sink", Default: json.RawMessage(`{"brokers":["127.0.0.1:9092"],"topic":"velda-events"}`)},
	{Kind: "nats", Category: "Streaming", Description: "NATS messaging server", Default: json.RawMessage(`{"host":"127.0.0.1","port":4222}`)},
	{Kind: "s3", Category: "Storage", Description: "S3 / MinIO object archive", Default: json.RawMessage(`{"endpoint":"https://s3.amazonaws.com","bucket":"velda-archive","region":"us-east-1"}`)},
	{Kind: "postgres", Category: "Database", Description: "PostgreSQL backend connection", Default: json.RawMessage(`{"host":"127.0.0.1","port":5432,"database":"velda"}`)},
	{Kind: "mysql", Category: "Database", Description: "MySQL backend connection", Default: json.RawMessage(`{"host":"127.0.0.1","port":3306,"database":"velda"}`)},
	{Kind: "dynamodb", Category: "Database", Description: "AWS DynamoDB table store", Default: json.RawMessage(`{"region":"us-east-1","table":"velda-state"}`)},
	{Kind: "vault", Category: "Secrets / Identity", Description: "HashiCorp Vault secrets / PKI", Default: json.RawMessage(`{"host":"vault.internal","port":8200}`)},
	{Kind: "aws_secrets_manager", Category: "Secrets / Identity", Description: "AWS Secrets Manager", Default: json.RawMessage(`{"region":"us-east-1"}`)},
	{Kind: "keycloak", Category: "Secrets / Identity", Description: "Keycloak OAuth2 / OIDC provider", Default: json.RawMessage(`{"host":"keycloak.internal","port":8443,"realm":"master"}`)},
	{Kind: "hydra", Category: "Secrets / Identity", Description: "Ory Hydra OAuth2 server", Default: json.RawMessage(`{"host":"hydra.internal","port":4445}`)},
	{Kind: "authelia", Category: "Secrets / Identity", Description: "Authelia identity provider", Default: json.RawMessage(`{"host":"authelia.internal","port":9091}`)},
	{Kind: "okta", Category: "Secrets / Identity", Description: "Okta OAuth2 / OIDC", Default: json.RawMessage(`{"issuer":"https://example.okta.com/oauth2/default"}`)},
	{Kind: "auth0", Category: "Secrets / Identity", Description: "Auth0 tenant", Default: json.RawMessage(`{"issuer":"https://example.auth0.com/"}`)},
	{Kind: "entra_id", Category: "Secrets / Identity", Description: "Microsoft Entra ID", Default: json.RawMessage(`{"tenant_id":"common"}`)},
	{Kind: "cognito", Category: "Secrets / Identity", Description: "AWS Cognito User Pool", Default: json.RawMessage(`{"region":"us-east-1","user_pool_id":""}`)},
	{Kind: "oidc", Category: "Secrets / Identity", Description: "Generic OpenID Connect provider", Default: json.RawMessage(`{"issuer":"https://idp.example.com"}`)},
}

var validKinds = func() map[string]bool {
	m := make(map[string]bool, len(Catalog))
	for _, c := range Catalog {
		m[c.Kind] = true
	}
	return m
}()

type ETP struct {
	ID        string          `json:"id"`
	Kind      string          `json:"kind"`
	Security  string          `json:"security"`
	Pool      json.RawMessage `json:"pool"`
	TLS       json.RawMessage `json:"tls,omitempty"`
	Settings  json.RawMessage `json:"settings"`
	Enabled   bool            `json:"enabled"`
	Version   int64           `json:"version"`
	CreatedAt time.Time       `json:"created_at"`
	UpdatedAt time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID       string          `json:"id,omitempty"`
	Kind     string          `json:"kind"`
	Security string          `json:"security"`
	Pool     json.RawMessage `json:"pool,omitempty"`
	TLS      json.RawMessage `json:"tls,omitempty"`
	Settings json.RawMessage `json:"settings"`
	Enabled  *bool           `json:"enabled,omitempty"`
}

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := httpx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Kind = strings.ToLower(strings.TrimSpace(req.Kind))
	if !validKinds[req.Kind] {
		return httpx.Validation("unknown_etp_kind", fmt.Sprintf("unknown ETP kind %q", req.Kind))
	}
	req.Security = strings.ToLower(strings.TrimSpace(req.Security))
	if req.Security == "" {
		req.Security = "plain"
	}
	if req.Security != "plain" && req.Security != "tls" && req.Security != "mtls" {
		return httpx.Validation("invalid_security", "security must be 'plain', 'tls', or 'mtls'")
	}
	if len(req.Pool) == 0 || string(req.Pool) == "null" {
		req.Pool = json.RawMessage(`{"pool_size":4,"connect_timeout_ms":2000,"idle_timeout_ms":60000}`)
	}
	if len(req.Settings) == 0 || string(req.Settings) == "null" {
		req.Settings = json.RawMessage(`{}`)
	} else if !json.Valid(req.Settings) {
		return httpx.Validation("invalid_settings", "settings must be valid JSON")
	}
	return nil
}

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) List(ctx context.Context, q httpx.PageQuery) ([]ETP, int64, error) {
	where := ""
	var args []any
	if q.Enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *q.Enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM etps"+where, args...).Scan(&total); err != nil {
		return nil, 0, httpx.Internal("count etps", err)
	}

	listArgs := append(append([]any{}, args...), q.Limit, q.Offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, kind, security, pool_json, tls_json, settings_json, enabled, version, created_at, updated_at
		FROM etps`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, httpx.Internal("list etps", err)
	}
	defer func() { _ = rows.Close() }()

	var out []ETP
	for rows.Next() {
		item, err := scanETP(rows)
		if err != nil {
			return nil, 0, httpx.Internal("scan etp", err)
		}
		out = append(out, item)
	}
	if out == nil {
		out = []ETP{}
	}
	return out, total, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*ETP, error) {
	row := r.store.QueryRow(ctx, `
		SELECT id, kind, security, pool_json, tls_json, settings_json, enabled, version, created_at, updated_at
		FROM etps WHERE id = ?
	`, id)
	item, err := scanETP(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get etp", err)
	}
	return &item, nil
}

func (r *Repository) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*ETP, bool, error) {
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}

	var existingVer int64
	err := r.store.QueryRow(ctx, `SELECT version FROM etps WHERE id = ?`, id).Scan(&existingVer)
	exists := err == nil
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, false, httpx.Internal("check etp", err)
	}
	if exists && ifMatch != nil && *ifMatch != existingVer {
		return nil, false, httpx.PreconditionFailed("version_mismatch", fmt.Sprintf("expected version %d, current is %d", *ifMatch, existingVer))
	}

	var tlsArg any
	if len(req.TLS) > 0 && string(req.TLS) != "null" {
		tlsArg = string(req.TLS)
	}

	var row *sql.Row
	if !exists {
		row = r.store.QueryRow(ctx, `
			INSERT INTO etps (id, kind, security, pool_json, tls_json, settings_json, enabled, version)
			VALUES (?,?,?,?,?,?,?,1)
			RETURNING id, kind, security, pool_json, tls_json, settings_json, enabled, version, created_at, updated_at
		`, id, req.Kind, req.Security, string(req.Pool), tlsArg, string(req.Settings), enabled)
	} else {
		row = r.store.QueryRow(ctx, `
			UPDATE etps SET
				kind = ?,
				security = ?,
				pool_json = ?,
				tls_json = ?,
				settings_json = ?,
				enabled = ?,
				version = version + 1,
				updated_at = ?
			WHERE id = ?
			RETURNING id, kind, security, pool_json, tls_json, settings_json, enabled, version, created_at, updated_at
		`, req.Kind, req.Security, string(req.Pool), tlsArg, string(req.Settings), enabled, r.store.NowArg(), id)
	}

	item, err := scanETP(row)
	if err != nil {
		return nil, false, httpx.Internal("upsert etp", err)
	}
	return &item, !exists, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM etps WHERE id = ?`, id)
	if err != nil {
		return httpx.Internal("delete etp", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return httpx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", id))
	}
	return nil
}

type scanner interface {
	Scan(dest ...any) error
}

func scanETP(s scanner) (ETP, error) {
	var e ETP
	var poolRaw, tlsRaw, setRaw json.RawMessage
	if err := s.Scan(
		&e.ID, &e.Kind, &e.Security, db.ScanJSON(&poolRaw), db.ScanJSON(&tlsRaw), db.ScanJSON(&setRaw),
		&e.Enabled, &e.Version, db.ScanTime(&e.CreatedAt), db.ScanTime(&e.UpdatedAt),
	); err != nil {
		return ETP{}, err
	}
	e.Pool = poolRaw
	if len(tlsRaw) > 0 {
		e.TLS = tlsRaw
	}
	e.Settings = setRaw
	return e, nil
}

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	g := v1.Group("/etps", mw.Admin)
	g.GET("/catalog", mw.Perm("config:read"), func(c *gin.Context) {
		c.JSON(http.StatusOK, gin.H{"items": Catalog, "total": len(Catalog)})
	})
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
			id = httpx.NewID("etp")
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
