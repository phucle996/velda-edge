package obs

import (
	"context"
	"encoding/json"
	"net/http"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

type Service struct {
	repo   *Repository
	alerts *AlertRepository
}

func NewService(store *db.Store, secrets *secretbox.Box) *Service {
	return &Service{
		repo:   NewRepository(store, secrets),
		alerts: NewAlertRepository(store, secrets),
	}
}

func (s *Service) ListConnections(ctx context.Context, signal string) ([]Connection, error) {
	items, err := s.repo.List(ctx, signal)
	if err != nil {
		return nil, err
	}
	for i := range items {
		items[i].Auth = secretbox.RedactJSON(items[i].Auth, secretbox.ObsSecretKeys)
		items[i].TLS = secretbox.RedactJSON(items[i].TLS, secretbox.TLSSecretKeys)
	}
	return items, nil
}

func (s *Service) GetConnection(ctx context.Context, id string) (*Connection, error) {
	return s.repo.Get(ctx, id)
}

func (s *Service) UpsertConnection(ctx context.Context, id, name, signal, provider, endpoint string, auth, tlsCfg, settings json.RawMessage, isDefault, enabled bool) (*Connection, error) {
	saved, err := s.repo.Upsert(ctx, id, name, signal, provider, endpoint, auth, tlsCfg, settings, isDefault, enabled)
	if err != nil {
		return nil, err
	}
	saved.Auth = secretbox.RedactJSON(saved.Auth, secretbox.ObsSecretKeys)
	saved.TLS = secretbox.RedactJSON(saved.TLS, secretbox.TLSSecretKeys)
	return saved, nil
}

func (s *Service) DeleteConnection(ctx context.Context, id string) error {
	return s.repo.Delete(ctx, id)
}

func (s *Service) TestConnection(ctx context.Context, conn *Connection) (map[string]any, error) {
	start := time.Now()
	probePath := "/-/ready"
	switch conn.Provider {
	case "victoriametrics":
		probePath = "/health"
	case "mimir", "loki", "tempo":
		probePath = "/ready"
	case "clickhouse":
		probePath = "/ping"
	case "elasticsearch":
		probePath = "/_cluster/health"
	case "jaeger":
		probePath = "/"
	}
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
