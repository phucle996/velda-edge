package tls

import (
	"crypto/x509"
	"encoding/pem"
	"math"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func ParseCertInfo(certPEM string) *CertInfo {
	block, _ := pem.Decode([]byte(certPEM))
	if block == nil {
		return nil
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		return nil
	}
	days := int(math.Floor(time.Until(cert.NotAfter).Hours() / 24))
	status := "valid"
	switch {
	case time.Now().UTC().After(cert.NotAfter):
		status = "expired"
	case days < 7:
		status = "critical"
	case days < 30:
		status = "expiring_soon"
	}
	return &CertInfo{
		Subject:       cert.Subject.String(),
		Issuer:        cert.Issuer.String(),
		NotBefore:     cert.NotBefore.UTC(),
		NotAfter:      cert.NotAfter.UTC(),
		DaysRemaining: days,
		Status:        status,
	}
}

func Redact(item Profile) Profile {
	if item.KeyPEM != "" {
		item.KeyPEM = secretbox.Mask
	}
	if item.CertInfo == nil && item.CertPEM != "" {
		item.CertInfo = ParseCertInfo(item.CertPEM)
	}
	return item
}
