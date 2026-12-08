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
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

const secretMask = "••••••••"

type Service struct {
	repo    *Repository
	secrets *secretbox.Box
}

func NewService(store *db.Store, secretKey ...string) *Service {
	key := ""
	if len(secretKey) > 0 {
		key = secretKey[0]
	}
	return &Service{
		repo:    NewRepository(store),
		secrets: secretbox.New(key),
	}
}

func (s *Service) SetSecrets(box *secretbox.Box) {
	if box != nil {
		s.secrets = box
	}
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

func (s *Service) sealJSONFields(raw, existing json.RawMessage, keys ...string) (json.RawMessage, error) {
	if len(raw) == 0 || string(raw) == "{}" {
		return raw, nil
	}
	var m map[string]any
	if err := json.Unmarshal(raw, &m); err != nil || len(m) == 0 {
		return raw, nil
	}
	var prev map[string]any
	if len(existing) > 0 {
		_ = json.Unmarshal(existing, &prev)
	}
	for _, k := range keys {
		val, ok := m[k].(string)
		if !ok {
			continue
		}
		if val == "" || val == secretMask {
			if prevVal, hasPrev := prev[k].(string); hasPrev && prevVal != "" {
				m[k] = prevVal
				continue
			}
			if val == secretMask {
				delete(m, k)
			}
			continue
		}
		sealed, err := s.secrets.Seal(val)
		if err != nil {
			return nil, errx.Internal("encrypt obs secret", err)
		}
		m[k] = sealed
	}
	out, err := json.Marshal(m)
	if err != nil {
		return nil, errx.Internal("marshal obs secret", err)
	}
	return json.RawMessage(out), nil
}

func (s *Service) openJSONFields(raw json.RawMessage, keys ...string) (json.RawMessage, error) {
	if len(raw) == 0 || string(raw) == "{}" {
		return raw, nil
	}
	var m map[string]any
	if err := json.Unmarshal(raw, &m); err != nil || len(m) == 0 {
		return raw, nil
	}
	changed := false
	for _, k := range keys {
		val, ok := m[k].(string)
		if !ok || val == "" {
			continue
		}
		plain, err := s.secrets.Open(val)
		if err != nil {
			return nil, errx.Internal("decrypt obs secret", err)
		}
		if plain != val {
			m[k] = plain
			changed = true
		}
	}
	if !changed {
		return raw, nil
	}
	out, err := json.Marshal(m)
	if err != nil {
		return nil, errx.Internal("marshal decrypted obs secret", err)
	}
	return json.RawMessage(out), nil
}

func maskJSONFields(raw json.RawMessage, keys ...string) json.RawMessage {
	if len(raw) == 0 || string(raw) == "{}" {
		return raw
	}
	var m map[string]any
	if err := json.Unmarshal(raw, &m); err != nil || len(m) == 0 {
		return raw
	}
	changed := false
	for _, k := range keys {
		if val, ok := m[k].(string); ok && val != "" {
			m[k] = secretMask
			changed = true
		}
	}
	if !changed {
		return raw
	}
	out, err := json.Marshal(m)
	if err != nil {
		return raw
	}
	return json.RawMessage(out)
}

func redactConnection(conn Connection) Connection {
	conn.Auth = maskJSONFields(conn.Auth, "token", "password", "api_key")
	conn.TLS = maskJSONFields(conn.TLS, "client_key_pem")
	return conn
}

func (s *Service) ListConnections(ctx context.Context, signal string) ([]Connection, error) {
	items, err := s.repo.List(ctx, signal)
	if err != nil {
		return nil, err
	}
	for i := range items {
		items[i] = redactConnection(items[i])
	}
	return items, nil
}

func (s *Service) GetConnection(ctx context.Context, id string) (*Connection, error) {
	conn, err := s.repo.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	conn.Auth, err = s.openJSONFields(conn.Auth, "token", "password", "api_key")
	if err != nil {
		return nil, err
	}
	conn.TLS, err = s.openJSONFields(conn.TLS, "client_key_pem")
	if err != nil {
		return nil, err
	}
	return conn, nil
}

func (s *Service) UpsertConnection(ctx context.Context, id string, req UpsertConnectionRequest) (*Connection, error) {
	if err := validateConn(&req); err != nil {
		return nil, err
	}
	var existingAuth, existingTLS json.RawMessage
	if prev, err := s.repo.Get(ctx, id); err == nil && prev != nil {
		existingAuth = prev.Auth
		existingTLS = prev.TLS
	}
	var err error
	req.Auth, err = s.sealJSONFields(req.Auth, existingAuth, "token", "password", "api_key")
	if err != nil {
		return nil, err
	}
	req.TLS, err = s.sealJSONFields(req.TLS, existingTLS, "client_key_pem")
	if err != nil {
		return nil, err
	}
	saved, err := s.repo.Upsert(ctx, id, req)
	if err != nil {
		return nil, err
	}
	masked := redactConnection(*saved)
	return &masked, nil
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
