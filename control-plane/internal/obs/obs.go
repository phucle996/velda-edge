package obs

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

type Connection struct {
	ID        string          `json:"id"`
	Name      string          `json:"name"`
	Signal    string          `json:"signal"`   // "metrics", "logs", "traces"
	Provider  string          `json:"provider"` // "prometheus", "loki", "tempo", "clickhouse"
	Endpoint  string          `json:"endpoint"`
	Auth      json.RawMessage `json:"auth"`
	TLS       json.RawMessage `json:"tls"`
	IsDefault bool            `json:"is_default"`
	Enabled   bool            `json:"enabled"`
	CreatedAt time.Time       `json:"created_at"`
	UpdatedAt time.Time       `json:"updated_at"`
}

type UpsertConnectionRequest struct {
	ID        string          `json:"id,omitempty"`
	Name      string          `json:"name"`
	Signal    string          `json:"signal"`
	Provider  string          `json:"provider"`
	Endpoint  string          `json:"endpoint"`
	Auth      json.RawMessage `json:"auth,omitempty"`
	TLS       json.RawMessage `json:"tls,omitempty"`
	IsDefault bool            `json:"is_default"`
	Enabled   *bool           `json:"enabled,omitempty"`
}

type Service struct {
	store *db.Store
}

func NewService(store *db.Store) *Service {
	return &Service{store: store}
}

func validateConn(req *UpsertConnectionRequest) error {
	req.Name = strings.TrimSpace(req.Name)
	req.Signal = strings.ToLower(strings.TrimSpace(req.Signal))
	req.Provider = strings.ToLower(strings.TrimSpace(req.Provider))
	req.Endpoint = strings.TrimRight(strings.TrimSpace(req.Endpoint), "/")

	if req.Name == "" {
		return httpx.Validation("invalid_name", "connection name is required")
	}
	if req.Signal != "metrics" && req.Signal != "logs" && req.Signal != "traces" {
		return httpx.Validation("invalid_signal", "signal must be metrics, logs, or traces")
	}
	if req.Provider != "prometheus" && req.Provider != "loki" && req.Provider != "tempo" && req.Provider != "clickhouse" {
		return httpx.Validation("invalid_provider", "provider must be prometheus, loki, tempo, or clickhouse")
	}
	if _, err := url.ParseRequestURI(req.Endpoint); err != nil {
		return httpx.Validation("invalid_endpoint", fmt.Sprintf("invalid endpoint URL: %v", err))
	}
	if len(req.Auth) == 0 || string(req.Auth) == "null" {
		req.Auth = json.RawMessage(`{}`)
	}
	if len(req.TLS) == 0 || string(req.TLS) == "null" {
		req.TLS = json.RawMessage(`{}`)
	}
	return nil
}

func (s *Service) ListConnections(ctx context.Context, signal string) ([]Connection, error) {
	sig := strings.ToLower(strings.TrimSpace(signal))
	rows, err := s.store.Query(ctx, `
		SELECT id, name, signal, provider, endpoint, auth_json, tls_json, is_default, enabled, created_at, updated_at
		FROM obs_connections
		WHERE (? = '' OR signal = ?)
		ORDER BY signal ASC, is_default DESC, name ASC
	`, sig, sig)
	if err != nil {
		return nil, httpx.Internal("list obs connections", err)
	}
	defer func() { _ = rows.Close() }()
	var out []Connection
	for rows.Next() {
		var conn Connection
		if err := rows.Scan(&conn.ID, &conn.Name, &conn.Signal, &conn.Provider, &conn.Endpoint, db.ScanJSON(&conn.Auth), db.ScanJSON(&conn.TLS), &conn.IsDefault, &conn.Enabled, db.ScanTime(&conn.CreatedAt), db.ScanTime(&conn.UpdatedAt)); err != nil {
			return nil, httpx.Internal("scan obs connection", err)
		}
		out = append(out, conn)
	}
	if out == nil {
		out = []Connection{}
	}
	return out, nil
}

func (s *Service) GetConnection(ctx context.Context, id string) (*Connection, error) {
	var conn Connection
	err := s.store.QueryRow(ctx, `
		SELECT id, name, signal, provider, endpoint, auth_json, tls_json, is_default, enabled, created_at, updated_at
		FROM obs_connections WHERE id = ?
	`, id).Scan(&conn.ID, &conn.Name, &conn.Signal, &conn.Provider, &conn.Endpoint, db.ScanJSON(&conn.Auth), db.ScanJSON(&conn.TLS), &conn.IsDefault, &conn.Enabled, db.ScanTime(&conn.CreatedAt), db.ScanTime(&conn.UpdatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("obs_connection_not_found", fmt.Sprintf("observability connection %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get obs connection", err)
	}
	return &conn, nil
}

func (s *Service) UpsertConnection(ctx context.Context, id string, req UpsertConnectionRequest) (*Connection, error) {
	if err := validateConn(&req); err != nil {
		return nil, err
	}
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	if req.IsDefault {
		_, _ = s.store.Exec(ctx, `UPDATE obs_connections SET is_default = FALSE WHERE signal = ? AND id <> ?`, req.Signal, id)
	}
	var conn Connection
	err := s.store.QueryRow(ctx, `
		INSERT INTO obs_connections (id, name, signal, provider, endpoint, auth_json, tls_json, is_default, enabled)
		VALUES (?,?,?,?,?,?,?,?,?)
		ON CONFLICT (id) DO UPDATE SET
			name = EXCLUDED.name,
			signal = EXCLUDED.signal,
			provider = EXCLUDED.provider,
			endpoint = EXCLUDED.endpoint,
			auth_json = EXCLUDED.auth_json,
			tls_json = EXCLUDED.tls_json,
			is_default = EXCLUDED.is_default,
			enabled = EXCLUDED.enabled,
			updated_at = ?
		RETURNING id, name, signal, provider, endpoint, auth_json, tls_json, is_default, enabled, created_at, updated_at
	`, id, req.Name, req.Signal, req.Provider, req.Endpoint, string(req.Auth), string(req.TLS), req.IsDefault, enabled, s.store.NowArg()).Scan(
		&conn.ID, &conn.Name, &conn.Signal, &conn.Provider, &conn.Endpoint, db.ScanJSON(&conn.Auth), db.ScanJSON(&conn.TLS), &conn.IsDefault, &conn.Enabled, db.ScanTime(&conn.CreatedAt), db.ScanTime(&conn.UpdatedAt),
	)
	if err != nil {
		return nil, httpx.Internal("upsert obs connection", err)
	}
	return &conn, nil
}

func (s *Service) DeleteConnection(ctx context.Context, id string) error {
	res, err := s.store.Exec(ctx, `DELETE FROM obs_connections WHERE id = ?`, id)
	if err != nil {
		return httpx.Internal("delete obs connection", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return httpx.NotFound("obs_connection_not_found", fmt.Sprintf("observability connection %q not found", id))
	}
	return nil
}

func buildHTTPClient(tlsRaw json.RawMessage) (*http.Client, error) {
	var cfg struct {
		InsecureSkipVerify bool   `json:"insecure_skip_verify"`
		CAPEM              string `json:"ca_pem"`
		ClientCertPEM      string `json:"client_cert_pem"`
		ClientKeyPEM       string `json:"client_key_pem"`
	}
	if len(tlsRaw) > 0 {
		_ = json.Unmarshal(tlsRaw, &cfg)
	}
	tCfg := &tls.Config{
		MinVersion:         tls.VersionTLS12,
		InsecureSkipVerify: cfg.InsecureSkipVerify,
	}
	if strings.TrimSpace(cfg.CAPEM) != "" {
		pool := x509.NewCertPool()
		if pool.AppendCertsFromPEM([]byte(cfg.CAPEM)) {
			tCfg.RootCAs = pool
		}
	}
	if strings.TrimSpace(cfg.ClientCertPEM) != "" && strings.TrimSpace(cfg.ClientKeyPEM) != "" {
		cert, err := tls.X509KeyPair([]byte(cfg.ClientCertPEM), []byte(cfg.ClientKeyPEM))
		if err != nil {
			return nil, httpx.Validation("invalid_obs_mtls", err.Error())
		}
		tCfg.Certificates = []tls.Certificate{cert}
	}
	return &http.Client{
		Timeout:   15 * time.Second,
		Transport: &http.Transport{TLSClientConfig: tCfg},
	}, nil
}

func applyAuth(req *http.Request, authRaw json.RawMessage) {
	var a struct {
		Type     string `json:"type"`
		Token    string `json:"token"`
		Username string `json:"username"`
		Password string `json:"password"`
	}
	if len(authRaw) == 0 || json.Unmarshal(authRaw, &a) != nil {
		return
	}
	switch strings.ToLower(a.Type) {
	case "bearer":
		if a.Token != "" {
			req.Header.Set("Authorization", "Bearer "+a.Token)
		}
	case "basic":
		if a.Username != "" {
			req.SetBasicAuth(a.Username, a.Password)
		}
	}
}

func (s *Service) proxyGET(ctx context.Context, conn *Connection, fullURL string) (json.RawMessage, error) {
	client, err := buildHTTPClient(conn.TLS)
	if err != nil {
		return nil, err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, fullURL, nil)
	if err != nil {
		return nil, httpx.Validation("invalid_proxy_url", err.Error())
	}
	applyAuth(req, conn.Auth)
	resp, err := client.Do(req)
	if err != nil {
		return nil, httpx.BadGateway("obs_upstream_unreachable", err.Error())
	}
	defer func() { _ = resp.Body.Close() }()
	body, err := io.ReadAll(io.LimitReader(resp.Body, 8<<20))
	if err != nil {
		return nil, httpx.BadGateway("obs_read_failed", err.Error())
	}
	if resp.StatusCode >= 400 {
		return nil, httpx.BadGateway("obs_upstream_error", fmt.Sprintf("upstream returned %d: %s", resp.StatusCode, strings.TrimSpace(string(body))))
	}
	return json.RawMessage(body), nil
}

func (s *Service) TestConnection(ctx context.Context, conn *Connection) (map[string]any, error) {
	start := time.Now()
	probePath := "/-/ready"
	switch conn.Provider {
	case "loki", "tempo":
		probePath = "/ready"
	case "clickhouse":
		probePath = "/ping"
	}
	client, err := buildHTTPClient(conn.TLS)
	if err != nil {
		return nil, err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, conn.Endpoint+probePath, nil)
	if err != nil {
		return nil, httpx.Validation("invalid_endpoint", err.Error())
	}
	applyAuth(req, conn.Auth)
	resp, err := client.Do(req)
	if err != nil {
		return map[string]any{"ok": false, "latency_ms": time.Since(start).Milliseconds(), "error": err.Error()}, nil
	}
	defer func() { _ = resp.Body.Close() }()
	return map[string]any{
		"ok":          resp.StatusCode < 400,
		"status_code": resp.StatusCode,
		"latency_ms":  time.Since(start).Milliseconds(),
	}, nil
}

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	g := v1.Group("/obs", mw.Admin)
	g.GET("/connections", mw.Perm("obs:read"), func(c *gin.Context) {
		items, err := svc.ListConnections(c.Request.Context(), c.Query("signal"))
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
	})
	g.POST("/connections", mw.Perm("obs:write"), mw.Audit, func(c *gin.Context) {
		var req UpsertConnectionRequest
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		id := strings.TrimSpace(req.ID)
		if id == "" {
			id = httpx.NewID("obs")
		}
		item, err := svc.UpsertConnection(c.Request.Context(), id, req)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusCreated, item)
	})
	g.PUT("/connections/:id", mw.Perm("obs:write"), mw.Audit, func(c *gin.Context) {
		var req UpsertConnectionRequest
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		item, err := svc.UpsertConnection(c.Request.Context(), c.Param("id"), req)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, item)
	})
	g.DELETE("/connections/:id", mw.Perm("obs:write"), mw.Audit, func(c *gin.Context) {
		if err := svc.DeleteConnection(c.Request.Context(), c.Param("id")); err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.Status(http.StatusNoContent)
	})
	g.POST("/connections/:id/test", mw.Perm("obs:read"), func(c *gin.Context) {
		conn, err := svc.GetConnection(c.Request.Context(), c.Param("id"))
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		res, err := svc.TestConnection(c.Request.Context(), conn)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, res)
	})

	g.POST("/metrics/query", mw.Perm("obs:read"), func(c *gin.Context) {
		var req struct {
			ConnectionID string `json:"connection_id"`
			Query        string `json:"query"`
			Start        string `json:"start"`
			End          string `json:"end"`
			Step         string `json:"step"`
		}
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		conn, err := svc.GetConnection(c.Request.Context(), req.ConnectionID)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		params := url.Values{"query": {req.Query}, "start": {req.Start}, "end": {req.End}, "step": {req.Step}}
		raw, err := svc.proxyGET(c.Request.Context(), conn, conn.Endpoint+"/api/v1/query_range?"+params.Encode())
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.Data(http.StatusOK, "application/json", raw)
	})

	g.POST("/logs/query", mw.Perm("obs:read"), func(c *gin.Context) {
		var req struct {
			ConnectionID string `json:"connection_id"`
			Query        string `json:"query"`
			Start        string `json:"start"`
			End          string `json:"end"`
			Limit        int    `json:"limit"`
		}
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		if req.Limit <= 0 {
			req.Limit = 200
		}
		conn, err := svc.GetConnection(c.Request.Context(), req.ConnectionID)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		params := url.Values{
			"query": {req.Query},
			"start": {req.Start},
			"end":   {req.End},
			"limit": {fmt.Sprintf("%d", req.Limit)},
		}
		raw, err := svc.proxyGET(c.Request.Context(), conn, conn.Endpoint+"/loki/api/v1/query_range?"+params.Encode())
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.Data(http.StatusOK, "application/json", raw)
	})

	g.POST("/traces/search", mw.Perm("obs:read"), func(c *gin.Context) {
		var req struct {
			ConnectionID string `json:"connection_id"`
			Query        string `json:"q"`
			Limit        int    `json:"limit"`
		}
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		if req.Limit <= 0 {
			req.Limit = 50
		}
		conn, err := svc.GetConnection(c.Request.Context(), req.ConnectionID)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		params := url.Values{"q": {req.Query}, "limit": {fmt.Sprintf("%d", req.Limit)}}
		raw, err := svc.proxyGET(c.Request.Context(), conn, conn.Endpoint+"/api/search?"+params.Encode())
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.Data(http.StatusOK, "application/json", raw)
	})
}
