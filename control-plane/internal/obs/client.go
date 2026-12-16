package obs

import (
	"bytes"
	"context"
	"crypto/tls"
	"crypto/x509"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/netguard"
)

type connSettings struct {
	HTTPMethod        string `json:"http_method"`
	DefaultStep       string `json:"default_step"`
	CustomQueryParams string `json:"custom_query_params"`
	QueryTimeoutSec   int    `json:"query_timeout_sec"`
	TenantID          string `json:"tenant_id"`
	OrgID             string `json:"org_id"`
	MaxLines          int    `json:"max_lines"`
	SearchLimit       int    `json:"search_limit"`
	Database          string `json:"database"`
	Table             string `json:"table"`
	TimeColumn        string `json:"time_column"`
	IndexPattern      string `json:"index_pattern"`
	TimeField         string `json:"time_field"`
}

func parseSettings(raw json.RawMessage) connSettings {
	var s connSettings
	if len(raw) > 0 {
		_ = json.Unmarshal(raw, &s)
	}
	return s
}

func buildHTTPClient(tlsRaw, settingsRaw json.RawMessage) (*http.Client, error) {
	var cfg struct {
		InsecureSkipVerify bool   `json:"insecure_skip_verify"`
		CAPEM              string `json:"ca_pem"`
		ClientCertPEM      string `json:"client_cert_pem"`
		ClientKeyPEM       string `json:"client_key_pem"`
	}
	if len(tlsRaw) > 0 {
		_ = json.Unmarshal(tlsRaw, &cfg)
	}
	s := parseSettings(settingsRaw)
	timeout := 15 * time.Second
	if s.QueryTimeoutSec >= 1 && s.QueryTimeoutSec <= 120 {
		timeout = time.Duration(s.QueryTimeoutSec) * time.Second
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
			return nil, errx.Validation("invalid_obs_mtls", err.Error())
		}
		tCfg.Certificates = []tls.Certificate{cert}
	}
	return netguard.SafeHTTPClient(timeout, tCfg), nil
}

func applyAuthAndSettings(req *http.Request, authRaw, settingsRaw json.RawMessage) {
	if len(authRaw) > 0 {
		var a struct {
			Type          string `json:"type"`
			Token         string `json:"token"`
			Username      string `json:"username"`
			Password      string `json:"password"`
			HeaderName    string `json:"header_name"`
			APIKey        string `json:"api_key"`
			CustomHeaders []struct {
				Key   string `json:"key"`
				Value string `json:"value"`
			} `json:"custom_headers"`
		}
		if json.Unmarshal(authRaw, &a) == nil {
			switch strings.ToLower(strings.TrimSpace(a.Type)) {
			case "bearer":
				if a.Token != "" {
					req.Header.Set("Authorization", "Bearer "+a.Token)
				}
			case "basic":
				if a.Username != "" {
					req.SetBasicAuth(a.Username, a.Password)
				}
			case "api_key":
				hdr := strings.TrimSpace(a.HeaderName)
				if hdr == "" {
					hdr = "X-API-Key"
				}
				if a.APIKey != "" {
					req.Header.Set(hdr, a.APIKey)
				}
			}
			for _, h := range a.CustomHeaders {
				k := strings.TrimSpace(h.Key)
				if k != "" {
					req.Header.Set(k, h.Value)
				}
			}
		}
	}

	s := parseSettings(settingsRaw)
	org := strings.TrimSpace(s.TenantID)
	if org == "" {
		org = strings.TrimSpace(s.OrgID)
	}
	if org != "" && req.Header.Get("X-Scope-OrgID") == "" {
		req.Header.Set("X-Scope-OrgID", org)
	}
}

func proxyRequest(ctx context.Context, conn *Connection, method, fullURL, contentType string, payload []byte) (json.RawMessage, error) {
	if err := netguard.ValidateOutboundURL(fullURL, false); err != nil {
		return nil, errx.Validation("blocked_proxy_url", err.Error())
	}
	client, err := buildHTTPClient(conn.TLS, conn.Settings)
	if err != nil {
		return nil, err
	}
	var bodyReader io.Reader
	if len(payload) > 0 {
		bodyReader = bytes.NewReader(payload)
	}
	req, err := http.NewRequestWithContext(ctx, method, fullURL, bodyReader)
	if err != nil {
		return nil, errx.Validation("invalid_proxy_url", err.Error())
	}
	if contentType != "" {
		req.Header.Set("Content-Type", contentType)
	}
	applyAuthAndSettings(req, conn.Auth, conn.Settings)
	resp, err := client.Do(req)
	if err != nil {
		return nil, errx.BadGateway("obs_upstream_unreachable", err.Error())
	}
	defer func() { _ = resp.Body.Close() }()
	body, err := io.ReadAll(io.LimitReader(resp.Body, 8<<20))
	if err != nil {
		return nil, errx.BadGateway("obs_read_failed", err.Error())
	}
	if resp.StatusCode >= 400 {
		return nil, errx.BadGateway("obs_upstream_error", fmt.Sprintf("upstream returned %d: %s", resp.StatusCode, strings.TrimSpace(string(body))))
	}
	return json.RawMessage(body), nil
}

func proxyGET(ctx context.Context, conn *Connection, fullURL string) (json.RawMessage, error) {
	return proxyRequest(ctx, conn, http.MethodGet, fullURL, "", nil)
}
