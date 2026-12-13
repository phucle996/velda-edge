package tls

import (
	"crypto"
	cryptotls "crypto/tls"
	"crypto/x509"
	"encoding/pem"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := errx.ValidateSlugID(id); err != nil {
		return err
	}
	req.CertPEM = strings.TrimSpace(req.CertPEM)
	req.KeyPEM = strings.TrimSpace(req.KeyPEM)
	if req.CertPEM == "" || req.KeyPEM == "" {
		return errx.Validation("missing_pem", "cert_pem and key_pem are required")
	}

	if !secretbox.IsSealed(req.KeyPEM) && req.KeyPEM != secretbox.Mask {
		if _, err := cryptotls.X509KeyPair([]byte(req.CertPEM), []byte(req.KeyPEM)); err != nil {
			return errx.Validation("invalid_keypair", fmt.Sprintf("cert_pem/key_pem mismatch or invalid: %v", err))
		}
	}

	extractedSNIs, err := extractSNIsFromPEM(req.CertPEM)
	if err != nil {
		return errx.Validation("invalid_cert", err.Error())
	}
	if len(extractedSNIs) == 0 {
		return errx.Validation("missing_sni", "certificate must declare at least one DNS SAN or Common Name")
	}
	if len(req.SNI) == 0 {
		req.SNI = extractedSNIs
	}

	if req.ClientCAPEM != nil {
		trimmed := strings.TrimSpace(*req.ClientCAPEM)
		if trimmed == "" {
			req.ClientCAPEM = nil
		} else {
			pool := x509.NewCertPool()
			if !pool.AppendCertsFromPEM([]byte(trimmed)) {
				return errx.Validation("invalid_client_ca", "client_ca_pem contains no valid PEM certificate")
			}
			req.ClientCAPEM = &trimmed
		}
	}

	if len(req.Versions) == 0 {
		req.Versions = []string{"tls1.3"}
	} else {
		clean := make([]string, 0, len(req.Versions))
		for _, v := range req.Versions {
			lv := strings.ToLower(strings.TrimSpace(v))
			if lv != "tls1.2" && lv != "tls1.3" {
				return errx.Validation("invalid_tls_version", fmt.Sprintf("unsupported TLS version %q (expected tls1.2 or tls1.3)", v))
			}
			clean = append(clean, lv)
		}
		req.Versions = clean
	}

	if len(req.ALPN) == 0 {
		req.ALPN = []string{"h2", "http/1.1"}
	} else {
		clean := make([]string, 0, len(req.ALPN))
		for _, a := range req.ALPN {
			la := strings.ToLower(strings.TrimSpace(a))
			if la != "" {
				clean = append(clean, la)
			}
		}
		req.ALPN = clean
	}
	return nil
}

func ValidateCertPublicKeyMatch(existingCertPEM, newCertPEM string) error {
	parsePub := func(raw string) (interface{ Equal(crypto.PublicKey) bool }, error) {
		block, _ := pem.Decode([]byte(raw))
		if block == nil {
			return nil, fmt.Errorf("failed to decode certificate PEM")
		}
		cert, err := x509.ParseCertificate(block.Bytes)
		if err != nil {
			return nil, err
		}
		eq, ok := cert.PublicKey.(interface{ Equal(crypto.PublicKey) bool })
		if !ok {
			return nil, fmt.Errorf("unsupported public key type")
		}
		return eq, nil
	}
	oldPub, err := parsePub(existingCertPEM)
	if err != nil {
		return errx.Validation("invalid_keypair", "existing certificate cannot be verified; provide key_pem explicitly when replacing cert_pem")
	}
	newPub, err := parsePub(newCertPEM)
	if err != nil {
		return errx.Validation("invalid_cert", err.Error())
	}
	if !oldPub.Equal(newPub) {
		return errx.Validation("invalid_keypair", "cert_pem public key does not match the stored key_pem; provide the matching key_pem when changing certificates")
	}
	return nil
}

func ExtractSNIsFromPEM(certPEM string) ([]string, error) {
	return extractSNIsFromPEM(certPEM)
}

func extractSNIsFromPEM(certPEM string) ([]string, error) {
	block, _ := pem.Decode([]byte(certPEM))
	if block == nil {
		return nil, fmt.Errorf("failed to decode certificate PEM")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("parse x509 certificate: %w", err)
	}
	seen := map[string]bool{}
	var snis []string
	for _, dns := range cert.DNSNames {
		d := strings.ToLower(strings.TrimSpace(dns))
		if d != "" && !seen[d] {
			seen[d] = true
			snis = append(snis, d)
		}
	}
	if len(snis) == 0 {
		cn := strings.ToLower(strings.TrimSpace(cert.Subject.CommonName))
		if cn != "" {
			snis = append(snis, cn)
		}
	}
	return snis, nil
}
