package plugin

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
	Phase       string          `json:"phase"`
	Category    string          `json:"category"`
	Description string          `json:"description"`
	Default     json.RawMessage `json:"default_config"`
}

var Catalog = []CatalogEntry{
	// pre_route (6)
	{Kind: "ip_filter", Phase: "pre_route", Category: "Security", Description: "CIDR allow/deny client IP filter", Default: json.RawMessage(`{"mode":"allow","allow_cidrs":["10.0.0.0/8"],"deny_cidrs":[],"client_ip_source":"x_forwarded_for"}`)},
	{Kind: "cors_preflight", Phase: "pre_route", Category: "Traffic", Description: "Edge CORS preflight (OPTIONS) responder", Default: json.RawMessage(`{"allow_origins":["*"],"allow_methods":["GET","POST","PUT","DELETE","OPTIONS"],"allow_headers":["authorization","content-type"],"max_age_secs":86400}`)},
	{Kind: "resource_limit", Phase: "pre_route", Category: "Protection", Description: "URI length, header count, and header size limits", Default: json.RawMessage(`{"max_uri_length":8192,"max_headers_count":128,"max_header_bytes":32768,"max_single_header_bytes":8192}`)},
	{Kind: "waf_lite", Phase: "pre_route", Category: "Security", Description: "Aho-Corasick signature pattern blocker", Default: json.RawMessage(`{"patterns":["../","/etc/passwd","union select","<script","${jndi:"]}`)},
	{Kind: "method_filter", Phase: "pre_route", Category: "Traffic", Description: "Allow or block specific HTTP methods", Default: json.RawMessage(`{"allow_methods":["GET","POST","PUT","DELETE","HEAD","OPTIONS"]}`)},
	{Kind: "https_redirect", Phase: "pre_route", Category: "Traffic", Description: "301/308 redirect from HTTP to HTTPS", Default: json.RawMessage(`{"status_code":308,"https_port":443}`)},
	// pre_upstream (16)
	{Kind: "api_key_auth", Phase: "pre_upstream", Category: "Auth", Description: "API key verification via header or query", Default: json.RawMessage(`{"header_name":"x-api-key","keys":[]}`)},
	{Kind: "jwt_auth", Phase: "pre_upstream", Category: "Auth", Description: "HS/RS/ES JWT verification with claims-to-headers", Default: json.RawMessage(`{"algorithm":"HS256","secret_key":"change-me-secret-key-min-32-chars","token_sources":[{"type":"header","name":"authorization","prefix":"Bearer "}],"validate_exp":true,"clock_skew_secs":60,"claims_to_headers":{},"assert_claims":{},"cache_ttl_secs":300}`)},
	{Kind: "hmac_auth", Phase: "pre_upstream", Category: "Auth", Description: "HMAC request signature validation", Default: json.RawMessage(`{"credentials":[],"clock_skew_secs":300}`)},
	{Kind: "oauth2_introspection", Phase: "pre_upstream", Category: "Auth", Description: "RFC 7662 OAuth2 token introspection via ETP", Default: json.RawMessage(`{"etp_id":"keycloak-main","cache_ttl_secs":60}`)},
	{Kind: "csrf", Phase: "pre_upstream", Category: "Security", Description: "Double-submit / origin CSRF protection", Default: json.RawMessage(`{"cookie_name":"csrf_token","header_name":"x-csrf-token"}`)},
	{Kind: "ja4_filter", Phase: "pre_upstream", Category: "Security", Description: "TLS JA4 fingerprint allow/block rules", Default: json.RawMessage(`{"mode":"deny","fingerprints":[]}`)},
	{Kind: "bot_detection", Phase: "pre_upstream", Category: "Security", Description: "Heuristic & rule-based bot mitigation", Default: json.RawMessage(`{"mode":"monitor","preset":"balanced"}`)},
	{Kind: "rate_limit", Phase: "pre_upstream", Category: "Traffic", Description: "Sharded local / ETP token-bucket rate limiter", Default: json.RawMessage(`{"algorithm":"token_bucket","rate_per_second":1000,"burst_capacity":2000,"overdraft_percent":5,"key_strategy":"hierarchical","key_headers":["x-tenant-id","client_ip"],"fallback_behavior":"memory","sync_interval_ms":200}`)},
	{Kind: "api_metering", Phase: "pre_upstream", Category: "Traffic", Description: "Tiered quota and micro-credit API metering", Default: json.RawMessage(`{"key_header":"x-tenant-id","tiers":[]}`)},
	{Kind: "header_mutation", Phase: "pre_upstream", Category: "Transform", Description: "Set, append, or remove upstream request headers", Default: json.RawMessage(`{"set_headers":{"x-gateway-proxy":"velda-edge"},"remove_headers":["x-powered-by"],"append_headers":{}}`)},
	{Kind: "url_rewrite", Phase: "pre_upstream", Category: "Transform", Description: "Path prefix/regex and query string rewrite", Default: json.RawMessage(`{"rules":[]}`)},
	{Kind: "canary", Phase: "pre_upstream", Category: "Routing", Description: "Header/ratio deterministic canary traffic split", Default: json.RawMessage(`{"canary_upstream":"canary-v2","ratio":100,"rules":[],"hash_headers":["x-user-id"]}`)},
	{Kind: "request_mirror", Phase: "pre_upstream", Category: "Routing", Description: "Asynchronous shadow traffic mirroring", Default: json.RawMessage(`{"mirror_upstream":"shadow-backend","sample_rate":0.1}`)},
	{Kind: "http_cache_lookup", Phase: "pre_upstream", Category: "Caching", Description: "Edge HTTP cache lookup (pairs with http_cache_store)", Default: json.RawMessage(`{"max_memory_mb":64,"default_ttl_secs":60}`)},
	{Kind: "fault_injection", Phase: "pre_upstream", Category: "Chaos", Description: "Deterministic abort/delay fault injection", Default: json.RawMessage(`{"abort":null,"delay":null}`)},
	{Kind: "request_termination", Phase: "pre_upstream", Category: "Traffic", Description: "Short-circuit request with static status & body", Default: json.RawMessage(`{"status_code":503,"body":"Service under maintenance","content_type":"text/plain"}`)},
	// post_response (6)
	{Kind: "security_headers", Phase: "post_response", Category: "Security", Description: "HSTS, CSP, Frame-Options, CORP/COOP/COEP headers", Default: json.RawMessage(`{"hsts":{"enable":true,"max_age_secs":31536000,"include_subdomains":true,"preload":false},"frame_options":"DENY","content_type_nosniff":true,"referrer_policy":"strict-origin-when-cross-origin","content_security_policy":null,"permissions_policy":null,"cross_origin_opener_policy":"same-origin","cross_origin_embedder_policy":"require-corp","cross_origin_resource_policy":"same-origin","cross_domain_policies":"none","xss_protection":"0"}`)},
	{Kind: "cors", Phase: "post_response", Category: "Traffic", Description: "CORS response headers for allowed origins", Default: json.RawMessage(`{"allow_origins":["https://app.velda.io"],"expose_headers":["x-request-id"],"allow_credentials":true}`)},
	{Kind: "http_cache_store", Phase: "post_response", Category: "Caching", Description: "Store cacheable upstream responses in edge cache", Default: json.RawMessage(`{"max_object_bytes":1048576,"default_ttl_secs":60}`)},
	{Kind: "response_header_mutation", Phase: "post_response", Category: "Transform", Description: "Set, append, or strip response headers", Default: json.RawMessage(`{"set_headers":{},"remove_headers":["server","x-powered-by"]}`)},
	{Kind: "response_compression", Phase: "post_response", Category: "Transform", Description: "On-the-fly zstd/brotli/gzip response compression", Default: json.RawMessage(`{"algorithms":["zstd","br","gzip"],"min_bytes":1024}`)},
	{Kind: "openai_token_quota", Phase: "post_response", Category: "AI", Description: "LLM token accounting and quota enforcement", Default: json.RawMessage(`{"key_header":"x-tenant-id","max_tokens_per_minute":100000}`)},
	// background (4)
	{Kind: "health_probe", Phase: "background", Category: "Observability", Description: "Node healthz/readyz HTTP probe server", Default: json.RawMessage(`{"bind":"127.0.0.1:9090"}`)},
	{Kind: "log_exporter", Phase: "background", Category: "Observability", Description: "Structured access log exporter (stdout/Loki/OTLP)", Default: json.RawMessage(`{"targets":[{"mode":"local","target":"stdout","format":"json","flush_interval_ms":1000,"max_batch_size":1000}]}`)},
	{Kind: "metrics_exporter", Phase: "background", Category: "Observability", Description: "Prometheus scrape / OTLP / StatsD metrics exporter", Default: json.RawMessage(`{"targets":[{"mode":"prometheus_pull","bind":"0.0.0.0:9100","path":"/metrics"}]}`)},
	{Kind: "trace_exporter", Phase: "background", Category: "Observability", Description: "OpenTelemetry OTLP trace span exporter", Default: json.RawMessage(`{"etp_id":"otlp-main","service_name":"velda-edge"}`)},
}

var kindToPhase = func() map[string]string {
	m := make(map[string]string, len(Catalog))
	for _, c := range Catalog {
		m[c.Kind] = c.Phase
	}
	return m
}()

func PhaseForKind(kind string) (string, bool) {
	p, ok := kindToPhase[kind]
	return p, ok
}

type Plugin struct {
	ID        string          `json:"id"`
	Kind      string          `json:"kind"`
	Phase     string          `json:"phase"`
	Config    json.RawMessage `json:"config"`
	Enabled   bool            `json:"enabled"`
	Version   int64           `json:"version"`
	CreatedAt time.Time       `json:"created_at"`
	UpdatedAt time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID      string          `json:"id,omitempty"`
	Kind    string          `json:"kind"`
	Config  json.RawMessage `json:"config"`
	Enabled *bool           `json:"enabled,omitempty"`
}

func ValidateAndNormalize(id string, req *UpsertRequest) (string, error) {
	if err := httpx.ValidateSlugID(id); err != nil {
		return "", err
	}
	req.Kind = strings.ToLower(strings.TrimSpace(req.Kind))
	phase, ok := kindToPhase[req.Kind]
	if !ok {
		return "", httpx.Validation("unknown_plugin_kind", fmt.Sprintf("unknown Velda plugin kind %q", req.Kind))
	}
	if len(req.Config) == 0 || string(req.Config) == "null" {
		req.Config = json.RawMessage(`{}`)
	} else if !json.Valid(req.Config) {
		return "", httpx.Validation("invalid_config", "plugin config must be valid JSON")
	}
	return phase, nil
}

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) List(ctx context.Context, q httpx.PageQuery) ([]Plugin, int64, error) {
	where := ""
	var args []any
	if q.Enabled != nil {
		where = " WHERE enabled = ?"
		args = append(args, *q.Enabled)
	}

	var total int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM plugins"+where, args...).Scan(&total); err != nil {
		return nil, 0, httpx.Internal("count plugins", err)
	}

	listArgs := append(append([]any{}, args...), q.Limit, q.Offset)
	rows, err := r.store.Query(ctx, `
		SELECT id, kind, phase, config_json, enabled, version, created_at, updated_at
		FROM plugins`+where+`
		ORDER BY id ASC
		LIMIT ? OFFSET ?
	`, listArgs...)
	if err != nil {
		return nil, 0, httpx.Internal("list plugins", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Plugin
	for rows.Next() {
		var p Plugin
		if err := rows.Scan(&p.ID, &p.Kind, &p.Phase, db.ScanJSON(&p.Config), &p.Enabled, &p.Version, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt)); err != nil {
			return nil, 0, httpx.Internal("scan plugin", err)
		}
		out = append(out, p)
	}
	if out == nil {
		out = []Plugin{}
	}
	return out, total, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*Plugin, error) {
	var p Plugin
	err := r.store.QueryRow(ctx, `
		SELECT id, kind, phase, config_json, enabled, version, created_at, updated_at
		FROM plugins WHERE id = ?
	`, id).Scan(&p.ID, &p.Kind, &p.Phase, db.ScanJSON(&p.Config), &p.Enabled, &p.Version, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("plugin_not_found", fmt.Sprintf("plugin %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get plugin", err)
	}
	return &p, nil
}

func (r *Repository) Upsert(ctx context.Context, id, phase string, req UpsertRequest, ifMatch *int64) (*Plugin, bool, error) {
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}

	var existingVer int64
	err := r.store.QueryRow(ctx, `SELECT version FROM plugins WHERE id = ?`, id).Scan(&existingVer)
	exists := err == nil
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, false, httpx.Internal("check plugin", err)
	}
	if exists && ifMatch != nil && *ifMatch != existingVer {
		return nil, false, httpx.PreconditionFailed("version_mismatch", fmt.Sprintf("expected version %d, current is %d", *ifMatch, existingVer))
	}

	var p Plugin
	if !exists {
		err = r.store.QueryRow(ctx, `
			INSERT INTO plugins (id, kind, phase, config_json, enabled, version)
			VALUES (?,?,?,?,?,1)
			RETURNING id, kind, phase, config_json, enabled, version, created_at, updated_at
		`, id, req.Kind, phase, string(req.Config), enabled).Scan(
			&p.ID, &p.Kind, &p.Phase, db.ScanJSON(&p.Config), &p.Enabled, &p.Version, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt),
		)
	} else {
		err = r.store.QueryRow(ctx, `
			UPDATE plugins SET
				kind = ?,
				phase = ?,
				config_json = ?,
				enabled = ?,
				version = version + 1,
				updated_at = ?
			WHERE id = ?
			RETURNING id, kind, phase, config_json, enabled, version, created_at, updated_at
		`, req.Kind, phase, string(req.Config), enabled, r.store.NowArg(), id).Scan(
			&p.ID, &p.Kind, &p.Phase, db.ScanJSON(&p.Config), &p.Enabled, &p.Version, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt),
		)
	}
	if err != nil {
		return nil, false, httpx.Internal("upsert plugin", err)
	}
	return &p, !exists, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM plugins WHERE id = ?`, id)
	if err != nil {
		return httpx.Internal("delete plugin", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return httpx.NotFound("plugin_not_found", fmt.Sprintf("plugin %q not found", id))
	}
	return nil
}

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	g := v1.Group("/plugins", mw.Admin)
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
			id = httpx.NewID("plg")
		}
		phase, err := ValidateAndNormalize(id, &req)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		item, created, err := repo.Upsert(c.Request.Context(), id, phase, req, nil)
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
		phase, err := ValidateAndNormalize(id, &req)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		item, created, err := repo.Upsert(c.Request.Context(), id, phase, req, ifMatch)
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
