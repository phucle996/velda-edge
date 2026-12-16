package auth

import (
	"context"
	"crypto"
	"crypto/ecdsa"
	"crypto/ed25519"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/sha512"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"math/big"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/netguard"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type oidcEndpoints struct {
	AuthURL     string
	TokenURL    string
	UserInfoURL string
	JWKSURI     string
}

type oidcIdentity struct {
	Subject string
	Email   string
	Name    string
}

type jwkKey struct {
	Kty string `json:"kty"`
	Kid string `json:"kid"`
	Use string `json:"use"`
	Alg string `json:"alg"`
	N   string `json:"n"`
	E   string `json:"e"`
	Crv string `json:"crv"`
	X   string `json:"x"`
	Y   string `json:"y"`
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
		if err := validateOIDCEndpoints(ep); err != nil {
			return ep, err
		}
		return ep, nil
	}

	issuer := strings.TrimRight(strings.TrimSpace(p.IssuerURL), "/")
	if issuer != "" {
		discURL := issuer + "/.well-known/openid-configuration"
		if err := netguard.ValidateOutboundURL(discURL, true); err != nil {
			return ep, fmt.Errorf("invalid oidc issuer_url: %w", err)
		}
		client := netguard.SafeHTTPClient(8*time.Second, nil)
		req, err := http.NewRequestWithContext(ctx, http.MethodGet, discURL, nil)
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
			JWKSURI          string `json:"jwks_uri"`
		}
		if err := json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&doc); err != nil {
			return ep, fmt.Errorf("decode discovery document: %w", err)
		}
		if ep.AuthURL == "" {
			ep.AuthURL = strings.TrimSpace(doc.AuthEndpoint)
		}
		if ep.TokenURL == "" {
			ep.TokenURL = strings.TrimSpace(doc.TokenEndpoint)
		}
		if ep.UserInfoURL == "" {
			ep.UserInfoURL = strings.TrimSpace(doc.UserInfoEndpoint)
		}
		ep.JWKSURI = strings.TrimSpace(doc.JWKSURI)
	}
	if ep.AuthURL == "" || ep.TokenURL == "" {
		return ep, fmt.Errorf("provider %q missing authorization_endpoint or token_endpoint", p.Slug)
	}
	if err := validateOIDCEndpoints(ep); err != nil {
		return ep, err
	}
	return ep, nil
}

func validateOIDCEndpoints(ep oidcEndpoints) error {
	for _, raw := range []string{ep.AuthURL, ep.TokenURL, ep.UserInfoURL, ep.JWKSURI} {
		if raw == "" {
			continue
		}
		if err := netguard.ValidateOutboundURL(raw, true); err != nil {
			return err
		}
	}
	return nil
}

func exchangeOIDCCode(ctx context.Context, p user.OIDCProvider, clientSecret string, ep oidcEndpoints, code, redirectURI, verifier, expectedNonce string) (oidcIdentity, error) {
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

	client := netguard.SafeHTTPClient(10*time.Second, nil)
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
		claims, err := verifyIDToken(ctx, client, ep.JWKSURI, tok.IDToken, p, expectedNonce)
		if err != nil {
			return oidcIdentity{}, err
		}
		idTokenSub = stringClaim(claims, "sub")
		ident.Subject = idTokenSub
		ident.Email = stringClaim(claims, "email")
		ident.Name = firstNonEmpty(stringClaim(claims, "name"), stringClaim(claims, "preferred_username"))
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

func verifyIDToken(ctx context.Context, client *http.Client, jwksURI, token string, p user.OIDCProvider, expectedNonce string) (map[string]any, error) {
	if jwksURI == "" {
		return nil, fmt.Errorf("id_token verification requires jwks_uri from OIDC discovery")
	}
	parts := strings.Split(token, ".")
	if len(parts) != 3 {
		return nil, fmt.Errorf("malformed id_token")
	}
	hdrRaw, err := base64.RawURLEncoding.DecodeString(parts[0])
	if err != nil {
		return nil, fmt.Errorf("invalid id_token header")
	}
	var hdr struct {
		Alg string `json:"alg"`
		Kid string `json:"kid"`
	}
	if err := json.Unmarshal(hdrRaw, &hdr); err != nil {
		return nil, fmt.Errorf("decode id_token header: %w", err)
	}
	switch hdr.Alg {
	case "RS256", "RS384", "RS512", "ES256", "ES384", "ES512", "EdDSA":
	default:
		return nil, fmt.Errorf("unsupported id_token algorithm %q", hdr.Alg)
	}
	payloadRaw, err := base64.RawURLEncoding.DecodeString(parts[1])
	if err != nil {
		return nil, fmt.Errorf("invalid id_token payload")
	}
	sig, err := base64.RawURLEncoding.DecodeString(parts[2])
	if err != nil || len(sig) == 0 {
		return nil, fmt.Errorf("invalid id_token signature")
	}

	keys, err := fetchJWKS(ctx, client, jwksURI)
	if err != nil {
		return nil, err
	}
	signingInput := []byte(parts[0] + "." + parts[1])
	verified := false
	for _, k := range keys {
		if strings.EqualFold(k.Kty, "oct") {
			continue
		}
		if hdr.Kid != "" && k.Kid != "" && k.Kid != hdr.Kid {
			continue
		}
		if k.Use != "" && k.Use != "sig" {
			continue
		}
		if verifyJWKSignature(k, hdr.Alg, signingInput, sig) {
			verified = true
			break
		}
	}
	if !verified {
		return nil, fmt.Errorf("id_token signature verification failed")
	}

	var claims map[string]any
	if err := json.Unmarshal(payloadRaw, &claims); err != nil || claims == nil {
		return nil, fmt.Errorf("invalid id_token claims")
	}
	if err := validateIDTokenClaims(claims, p, expectedNonce); err != nil {
		return nil, err
	}
	return claims, nil
}

func fetchJWKS(ctx context.Context, client *http.Client, jwksURI string) ([]jwkKey, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, jwksURI, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Accept", "application/json")
	resp, err := client.Do(req)
	if err != nil {
		return nil, fmt.Errorf("fetch jwks failed: %w", err)
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("jwks endpoint returned HTTP %d", resp.StatusCode)
	}
	var doc struct {
		Keys []jwkKey `json:"keys"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&doc); err != nil {
		return nil, fmt.Errorf("decode jwks: %w", err)
	}
	return doc.Keys, nil
}

func verifyJWKSignature(k jwkKey, alg string, signingInput, sig []byte) bool {
	switch alg {
	case "RS256", "RS384", "RS512":
		if k.Kty != "RSA" {
			return false
		}
		nBytes, err := base64.RawURLEncoding.DecodeString(k.N)
		if err != nil || len(nBytes) < 128 {
			return false
		}
		eBytes, err := base64.RawURLEncoding.DecodeString(k.E)
		if err != nil || len(eBytes) == 0 || len(eBytes) > 4 {
			return false
		}
		var e int
		for _, b := range eBytes {
			e = (e << 8) | int(b)
		}
		if e < 3 {
			return false
		}
		pub := &rsa.PublicKey{N: new(big.Int).SetBytes(nBytes), E: e}
		var h crypto.Hash
		var digest []byte
		switch alg {
		case "RS256":
			h = crypto.SHA256
			s := sha256.Sum256(signingInput)
			digest = s[:]
		case "RS384":
			h = crypto.SHA384
			s := sha512.Sum384(signingInput)
			digest = s[:]
		case "RS512":
			h = crypto.SHA512
			s := sha512.Sum512(signingInput)
			digest = s[:]
		}
		return rsa.VerifyPKCS1v15(pub, h, digest, sig) == nil

	case "ES256", "ES384", "ES512":
		if k.Kty != "EC" {
			return false
		}
		var curve elliptic.Curve
		var keySize int
		var digest []byte
		switch alg {
		case "ES256":
			if k.Crv != "P-256" {
				return false
			}
			curve, keySize = elliptic.P256(), 32
			s := sha256.Sum256(signingInput)
			digest = s[:]
		case "ES384":
			if k.Crv != "P-384" {
				return false
			}
			curve, keySize = elliptic.P384(), 48
			s := sha512.Sum384(signingInput)
			digest = s[:]
		case "ES512":
			if k.Crv != "P-521" {
				return false
			}
			curve, keySize = elliptic.P521(), 66
			s := sha512.Sum512(signingInput)
			digest = s[:]
		}
		if len(sig) != 2*keySize {
			return false
		}
		xb, err1 := base64.RawURLEncoding.DecodeString(k.X)
		yb, err2 := base64.RawURLEncoding.DecodeString(k.Y)
		if err1 != nil || err2 != nil {
			return false
		}
		pub := &ecdsa.PublicKey{
			Curve: curve,
			X:     new(big.Int).SetBytes(xb),
			Y:     new(big.Int).SetBytes(yb),
		}
		if !curve.IsOnCurve(pub.X, pub.Y) {
			return false
		}
		r := new(big.Int).SetBytes(sig[:keySize])
		s := new(big.Int).SetBytes(sig[keySize:])
		return ecdsa.Verify(pub, digest, r, s)

	case "EdDSA":
		if k.Kty != "OKP" || k.Crv != "Ed25519" {
			return false
		}
		xb, err := base64.RawURLEncoding.DecodeString(k.X)
		if err != nil || len(xb) != ed25519.PublicKeySize {
			return false
		}
		return ed25519.Verify(ed25519.PublicKey(xb), signingInput, sig)
	}
	return false
}

func validateIDTokenClaims(claims map[string]any, p user.OIDCProvider, expectedNonce string) error {
	exp, ok := claims["exp"].(float64)
	if !ok || exp <= 0 {
		return fmt.Errorf("id_token missing required exp claim")
	}
	if time.Now().Unix() > int64(exp)+60 {
		return fmt.Errorf("id_token has expired")
	}
	if nbf, ok := claims["nbf"].(float64); ok && time.Now().Unix()+60 < int64(nbf) {
		return fmt.Errorf("id_token not yet valid")
	}
	if p.IssuerURL != "" {
		wantIss := strings.TrimRight(strings.TrimSpace(p.IssuerURL), "/")
		gotIss := strings.TrimRight(stringClaim(claims, "iss"), "/")
		if gotIss == "" || gotIss != wantIss {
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
		if !audMatched {
			return fmt.Errorf("id_token audience mismatch")
		}
	}
	if expectedNonce != "" {
		gotNonce := stringClaim(claims, "nonce")
		if gotNonce == "" || subtle.ConstantTimeCompare([]byte(gotNonce), []byte(expectedNonce)) != 1 {
			return fmt.Errorf("id_token nonce mismatch")
		}
	}
	return nil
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
