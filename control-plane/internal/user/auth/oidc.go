package auth

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type oidcEndpoints struct {
	AuthURL     string
	TokenURL    string
	UserInfoURL string
}

type oidcIdentity struct {
	Subject string
	Email   string
	Name    string
}

func generatePKCE() (verifier, challenge string, err error) {
	var buf [32]byte
	if _, err := rand.Read(buf[:]); err != nil {
		return "", "", err
	}
	verifier = base64.RawURLEncoding.EncodeToString(buf[:])
	sum := sha256.Sum256([]byte(verifier))
	challenge = base64.RawURLEncoding.EncodeToString(sum[:])
	return verifier, challenge, nil
}

func resolveOIDCEndpoints(ctx context.Context, p user.OIDCProvider) (oidcEndpoints, error) {
	ep := oidcEndpoints{
		AuthURL:     strings.TrimSpace(p.AuthURL),
		TokenURL:    strings.TrimSpace(p.TokenURL),
		UserInfoURL: strings.TrimSpace(p.UserInfoURL),
	}
	if p.ProviderType == "github" {
		if ep.AuthURL == "" {
			ep.AuthURL = "https://github.com/login/oauth/authorize"
		}
		if ep.TokenURL == "" {
			ep.TokenURL = "https://github.com/login/oauth/access_token"
		}
		if ep.UserInfoURL == "" {
			ep.UserInfoURL = "https://api.github.com/user"
		}
		return ep, nil
	}
	if ep.AuthURL != "" && ep.TokenURL != "" {
		return ep, nil
	}
	issuer := strings.TrimRight(strings.TrimSpace(p.IssuerURL), "/")
	if issuer == "" {
		return ep, fmt.Errorf("provider %q missing issuer_url or explicit auth_url/token_url", p.Slug)
	}
	client := &http.Client{Timeout: 8 * time.Second}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, issuer+"/.well-known/openid-configuration", nil)
	if err != nil {
		return ep, err
	}
	resp, err := client.Do(req)
	if err != nil {
		return ep, fmt.Errorf("oidc discovery failed: %w", err)
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		return ep, fmt.Errorf("oidc discovery returned HTTP %d", resp.StatusCode)
	}
	var doc struct {
		AuthEndpoint     string `json:"authorization_endpoint"`
		TokenEndpoint    string `json:"token_endpoint"`
		UserInfoEndpoint string `json:"userinfo_endpoint"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&doc); err != nil {
		return ep, fmt.Errorf("decode discovery document: %w", err)
	}
	if ep.AuthURL == "" {
		ep.AuthURL = doc.AuthEndpoint
	}
	if ep.TokenURL == "" {
		ep.TokenURL = doc.TokenEndpoint
	}
	if ep.UserInfoURL == "" {
		ep.UserInfoURL = doc.UserInfoEndpoint
	}
	if ep.AuthURL == "" || ep.TokenURL == "" {
		return ep, fmt.Errorf("oidc discovery missing authorization_endpoint or token_endpoint")
	}
	return ep, nil
}

func exchangeOIDCCode(ctx context.Context, p user.OIDCProvider, clientSecret string, ep oidcEndpoints, code, redirectURI, verifier string) (oidcIdentity, error) {
	form := url.Values{}
	form.Set("grant_type", "authorization_code")
	form.Set("code", code)
	form.Set("redirect_uri", redirectURI)
	form.Set("client_id", p.ClientID)
	if clientSecret != "" {
		form.Set("client_secret", clientSecret)
	}
	if verifier != "" {
		form.Set("code_verifier", verifier)
	}

	client := &http.Client{Timeout: 10 * time.Second}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, ep.TokenURL, strings.NewReader(form.Encode()))
	if err != nil {
		return oidcIdentity{}, err
	}
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	req.Header.Set("Accept", "application/json")

	resp, err := client.Do(req)
	if err != nil {
		return oidcIdentity{}, fmt.Errorf("token exchange failed: %w", err)
	}
	defer func() { _ = resp.Body.Close() }()
	raw, _ := io.ReadAll(io.LimitReader(resp.Body, 1<<20))
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return oidcIdentity{}, fmt.Errorf("token endpoint returned HTTP %d", resp.StatusCode)
	}

	var tok struct {
		AccessToken string `json:"access_token"`
		IDToken     string `json:"id_token"`
		Error       string `json:"error"`
		ErrorDesc   string `json:"error_description"`
	}
	if err := json.Unmarshal(raw, &tok); err != nil {
		return oidcIdentity{}, fmt.Errorf("decode token response: %w", err)
	}
	if tok.Error != "" {
		return oidcIdentity{}, fmt.Errorf("oauth2 error %s: %s", tok.Error, tok.ErrorDesc)
	}

	var ident oidcIdentity
	var idTokenSub string
	if tok.IDToken != "" {
		if claims := decodeJWTPayload(tok.IDToken); claims != nil {
			if err := validateIDTokenClaims(claims, p); err != nil {
				return oidcIdentity{}, err
			}
			idTokenSub = stringClaim(claims, "sub")
			ident.Subject = idTokenSub
			ident.Email = stringClaim(claims, "email")
			ident.Name = firstNonEmpty(stringClaim(claims, "name"), stringClaim(claims, "preferred_username"))
		}
	}

	if ep.UserInfoURL != "" && tok.AccessToken != "" {
		uReq, err := http.NewRequestWithContext(ctx, http.MethodGet, ep.UserInfoURL, nil)
		if err != nil {
			return oidcIdentity{}, fmt.Errorf("build userinfo request: %w", err)
		}
		uReq.Header.Set("Authorization", "Bearer "+tok.AccessToken)
		uReq.Header.Set("Accept", "application/json")
		uReq.Header.Set("User-Agent", "velda-edge-control-plane")
		uResp, err := client.Do(uReq)
		if err != nil {
			return oidcIdentity{}, fmt.Errorf("userinfo request failed: %w", err)
		}
		defer func() { _ = uResp.Body.Close() }()
		if uResp.StatusCode < 200 || uResp.StatusCode >= 300 {
			return oidcIdentity{}, fmt.Errorf("userinfo endpoint returned HTTP %d", uResp.StatusCode)
		}
		var info map[string]any
		if err := json.NewDecoder(io.LimitReader(uResp.Body, 1<<20)).Decode(&info); err != nil {
			return oidcIdentity{}, fmt.Errorf("decode userinfo response: %w", err)
		}
		if sub := firstNonEmpty(stringClaim(info, "sub"), idClaim(info, "id")); sub != "" {
			if idTokenSub != "" && sub != idTokenSub {
				return oidcIdentity{}, fmt.Errorf("userinfo subject does not match id_token subject")
			}
			ident.Subject = sub
		}
		if email := stringClaim(info, "email"); email != "" {
			ident.Email = email
		}
		if name := firstNonEmpty(stringClaim(info, "name"), stringClaim(info, "preferred_username"), stringClaim(info, "login")); name != "" {
			ident.Name = name
		}
	}

	if ident.Subject == "" {
		return oidcIdentity{}, fmt.Errorf("provider did not return a user subject identifier")
	}
	return ident, nil
}

func validateIDTokenClaims(claims map[string]any, p user.OIDCProvider) error {
	if exp, ok := claims["exp"].(float64); ok && exp > 0 {
		if time.Now().Unix() > int64(exp)+60 {
			return fmt.Errorf("id_token has expired")
		}
	}
	if p.IssuerURL != "" {
		wantIss := strings.TrimRight(strings.TrimSpace(p.IssuerURL), "/")
		gotIss := strings.TrimRight(stringClaim(claims, "iss"), "/")
		if gotIss != "" && gotIss != wantIss {
			return fmt.Errorf("id_token issuer mismatch")
		}
	}
	if p.ClientID != "" {
		audMatched := false
		switch aud := claims["aud"].(type) {
		case string:
			audMatched = aud == p.ClientID
		case []any:
			for _, item := range aud {
				if s, ok := item.(string); ok && s == p.ClientID {
					audMatched = true
					break
				}
			}
		}
		if claims["aud"] != nil && !audMatched {
			return fmt.Errorf("id_token audience mismatch")
		}
	}
	return nil
}

func decodeJWTPayload(jwt string) map[string]any {
	parts := strings.Split(jwt, ".")
	if len(parts) < 2 {
		return nil
	}
	raw, err := base64.RawURLEncoding.DecodeString(parts[1])
	if err != nil {
		return nil
	}
	var m map[string]any
	if json.Unmarshal(raw, &m) != nil {
		return nil
	}
	return m
}

func stringClaim(m map[string]any, key string) string {
	v, ok := m[key]
	if !ok || v == nil {
		return ""
	}
	s, ok := v.(string)
	if !ok {
		return ""
	}
	return strings.TrimSpace(s)
}

func idClaim(m map[string]any, key string) string {
	v, ok := m[key]
	if !ok || v == nil {
		return ""
	}
	switch t := v.(type) {
	case string:
		return strings.TrimSpace(t)
	case float64:
		return strconv.FormatInt(int64(t), 10)
	default:
		return ""
	}
}

func firstNonEmpty(vals ...string) string {
	for _, v := range vals {
		if strings.TrimSpace(v) != "" {
			return strings.TrimSpace(v)
		}
	}
	return ""
}
