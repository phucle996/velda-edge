package obs

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type Service struct {
	repo *Repository
}

func NewService(store *db.Store) *Service {
	return &Service{repo: NewRepository(store)}
}

func isValidProvider(p string) bool {
	switch p {
	case "prometheus", "victoriametrics", "mimir", "loki", "tempo", "jaeger", "clickhouse", "elasticsearch":
		return true
	default:
		return false
	}
}

func probePathForProvider(p string) string {
	switch p {
	case "prometheus":
		return "/-/ready"
	case "victoriametrics":
		return "/health"
	case "mimir", "loki", "tempo":
		return "/ready"
	case "clickhouse":
		return "/ping"
	case "elasticsearch":
		return "/_cluster/health"
	case "jaeger":
		return "/"
	default:
		return "/-/ready"
	}
}

func validateConn(req *UpsertConnectionRequest) error {
	req.Name = strings.TrimSpace(req.Name)
	req.Signal = strings.ToLower(strings.TrimSpace(req.Signal))
	req.Provider = strings.ToLower(strings.TrimSpace(req.Provider))
	req.Endpoint = strings.TrimRight(strings.TrimSpace(req.Endpoint), "/")

	if req.Name == "" {
		return errx.Validation("invalid_name", "connection name is required")
	}
	if req.Signal != "metrics" && req.Signal != "logs" && req.Signal != "traces" {
		return errx.Validation("invalid_signal", "signal must be metrics, logs, or traces")
	}
	if !isValidProvider(req.Provider) {
		return errx.Validation("invalid_provider", "unsupported provider: "+req.Provider)
	}
	if _, err := url.ParseRequestURI(req.Endpoint); err != nil {
		return errx.Validation("invalid_endpoint", fmt.Sprintf("invalid endpoint URL: %v", err))
	}
	if len(req.Auth) == 0 || string(req.Auth) == "null" {
		req.Auth = json.RawMessage(`{}`)
	}
	if len(req.TLS) == 0 || string(req.TLS) == "null" {
		req.TLS = json.RawMessage(`{}`)
	}
	if len(req.Settings) == 0 || string(req.Settings) == "null" {
		req.Settings = json.RawMessage(`{}`)
	}
	return nil
}

func (s *Service) ListConnections(ctx context.Context, signal string) ([]Connection, error) {
	return s.repo.List(ctx, signal)
}

func (s *Service) GetConnection(ctx context.Context, id string) (*Connection, error) {
	return s.repo.Get(ctx, id)
}

func (s *Service) UpsertConnection(ctx context.Context, id string, req UpsertConnectionRequest) (*Connection, error) {
	if err := validateConn(&req); err != nil {
		return nil, err
	}
	return s.repo.Upsert(ctx, id, req)
}

func (s *Service) DeleteConnection(ctx context.Context, id string) error {
	return s.repo.Delete(ctx, id)
}

func (s *Service) TestConnection(ctx context.Context, conn *Connection) (map[string]any, error) {
	start := time.Now()
	probePath := probePathForProvider(conn.Provider)
	probeURL := conn.Endpoint + probePath

	client, err := buildHTTPClient(conn.TLS, conn.Settings)
	if err != nil {
		return nil, err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, probeURL, nil)
	if err != nil {
		return nil, errx.Validation("invalid_endpoint", err.Error())
	}
	applyAuthAndSettings(req, conn.Auth, conn.Settings)
	resp, err := client.Do(req)
	if err != nil {
		return map[string]any{
			"ok":         false,
			"probe_url":  probeURL,
			"latency_ms": time.Since(start).Milliseconds(),
			"error":      err.Error(),
		}, nil
	}
	defer func() { _ = resp.Body.Close() }()
	return map[string]any{
		"ok":          resp.StatusCode < 400,
		"probe_url":   probeURL,
		"status_code": resp.StatusCode,
		"latency_ms":  time.Since(start).Milliseconds(),
	}, nil
}

func (s *Service) ProxyGET(ctx context.Context, conn *Connection, fullURL string) (json.RawMessage, error) {
	return proxyGET(ctx, conn, fullURL)
}
