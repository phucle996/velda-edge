package obs

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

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

func proxyGET(ctx context.Context, conn *Connection, fullURL string) (json.RawMessage, error) {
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
