package tls

import (
	"context"
	"crypto/x509"
	"encoding/pem"
	"math"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

type Service struct {
	repo    *Repository
	secrets *secretbox.Box
}

func NewService(repo *Repository, secrets *secretbox.Box) *Service {
	return &Service{repo: repo, secrets: secrets}
}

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

func (s *Service) List(ctx context.Context, limit, offset int, enabled *bool) ([]Profile, int64, error) {
	items, total, err := s.repo.List(ctx, limit, offset, enabled)
	if err != nil {
		return nil, 0, err
	}
	for i := range items {
		items[i] = Redact(items[i])
	}
	return items, total, nil
}

func (s *Service) Get(ctx context.Context, id string) (*Profile, error) {
	item, err := s.repo.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	redacted := Redact(*item)
	return &redacted, nil
}

func (s *Service) Create(ctx context.Context, req UpsertRequest) (*Profile, bool, error) {
	id := strings.TrimSpace(req.ID)
	if id == "" {
		id = errx.NewID("tls")
	}
	return s.save(ctx, id, req, nil)
}

func (s *Service) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Profile, bool, error) {
	return s.save(ctx, strings.TrimSpace(id), req, ifMatch)
}

func (s *Service) save(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Profile, bool, error) {
	if strings.TrimSpace(req.KeyPEM) == secretbox.Mask {
		prev, err := s.repo.Get(ctx, id)
		if err != nil || prev == nil {
			return nil, false, errx.Validation("missing_pem", "key_pem is required when creating a new TLS profile")
		}
		plainKey := prev.KeyPEM
		if s.secrets != nil {
			plainKey, err = s.secrets.Open(prev.KeyPEM)
			if err != nil {
				return nil, false, errx.Internal("decrypt existing tls key_pem", err)
			}
		}
		req.KeyPEM = plainKey
	}
	if err := ValidateAndNormalize(id, &req); err != nil {
		return nil, false, err
	}
	if s.secrets != nil {
		sealed, err := s.secrets.Seal(req.KeyPEM)
		if err != nil {
			return nil, false, errx.Internal("encrypt tls key_pem", err)
		}
		req.KeyPEM = sealed
	}
	saved, created, err := s.repo.Upsert(ctx, id, req, ifMatch)
	if err != nil {
		return nil, false, err
	}
	redacted := Redact(*saved)
	return &redacted, created, nil
}

func (s *Service) Delete(ctx context.Context, id string) error {
	return s.repo.Delete(ctx, id)
}
