package configops

import (
	"context"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

type Service struct {
	store     *db.Store
	syncSvc   *syncbranch.Service
	listeners *listener.Repository
	upstreams *upstream.Repository
	tlsRepo   *tlspkg.Repository
	etps      *etp.Repository
	plugins   *plugin.Repository
	routes    *route.Repository
}

func NewService(
	store *db.Store,
	syncSvc *syncbranch.Service,
	listeners *listener.Repository,
	upstreams *upstream.Repository,
	tlsRepo *tlspkg.Repository,
	etps *etp.Repository,
	plugins *plugin.Repository,
	routes *route.Repository,
) *Service {
	return &Service{
		store:     store,
		syncSvc:   syncSvc,
		listeners: listeners,
		upstreams: upstreams,
		tlsRepo:   tlsRepo,
		etps:      etps,
		plugins:   plugins,
		routes:    routes,
	}
}

func (s *Service) Export(ctx context.Context, includeReleases bool) (*ExportBundle, error) {
	draft, err := s.syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		return nil, err
	}
	active, _ := s.syncSvc.GetActiveRelease(ctx)
	bundle := &ExportBundle{
		SchemaVersion: 1,
		ExportedAt:    time.Now().UTC(),
		ActiveRelease: active,
		Listeners:     draft.Listeners,
		Upstreams:     draft.Upstreams,
		TLS:           draft.TLS,
		ETPs:          draft.ETPs,
		Plugins:       draft.Plugins,
		Routes:        draft.Routes,
	}
	if includeReleases {
		if rels, err := s.syncSvc.ListReleases(ctx, 50); err == nil {
			bundle.Releases = rels
		}
	}
	return bundle, nil
}

func (s *Service) ApplyToDraft(ctx context.Context, req ImportRequest) (*ImportResult, error) {
	mode := strings.ToLower(strings.TrimSpace(req.Mode))
	if mode == "" {
		mode = "merge"
	}
	if mode != "merge" && mode != "replace" {
		return nil, httpx.Validation("invalid_mode", "mode must be 'merge' or 'replace'")
	}

	for i := range req.Listeners {
		if err := listener.ValidateAndNormalize(strings.TrimSpace(req.Listeners[i].ID), &req.Listeners[i]); err != nil {
			return nil, err
		}
	}
	for i := range req.Upstreams {
		if err := upstream.ValidateAndNormalize(strings.TrimSpace(req.Upstreams[i].ID), &req.Upstreams[i]); err != nil {
			return nil, err
		}
	}
	for i := range req.TLS {
		if err := tlspkg.ValidateAndNormalize(strings.TrimSpace(req.TLS[i].ID), &req.TLS[i]); err != nil {
			return nil, err
		}
	}
	for i := range req.ETPs {
		if err := etp.ValidateAndNormalize(strings.TrimSpace(req.ETPs[i].ID), &req.ETPs[i]); err != nil {
			return nil, err
		}
	}
	phases := make([]string, len(req.Plugins))
	for i := range req.Plugins {
		p, err := plugin.ValidateAndNormalize(strings.TrimSpace(req.Plugins[i].ID), &req.Plugins[i])
		if err != nil {
			return nil, err
		}
		phases[i] = p
	}
	for i := range req.Routes {
		if err := route.ValidateAndNormalize(strings.TrimSpace(req.Routes[i].ID), &req.Routes[i]); err != nil {
			return nil, err
		}
	}

	if mode == "replace" {
		tx, err := s.store.Begin(ctx)
		if err != nil {
			return nil, httpx.Internal("begin replace draft tx", err)
		}
		for _, tbl := range []string{"routes", "plugins", "etps", "tls_profiles", "upstreams", "listeners"} {
			if _, err := tx.Exec(ctx, "DELETE FROM "+tbl); err != nil {
				_ = tx.Rollback()
				return nil, httpx.Internal("clear "+tbl, err)
			}
		}
		if err := tx.Commit(); err != nil {
			return nil, httpx.Internal("commit replace clear", err)
		}
	}

	for _, item := range req.Listeners {
		if _, _, err := s.listeners.Upsert(ctx, strings.TrimSpace(item.ID), item, nil); err != nil {
			return nil, err
		}
	}
	for _, item := range req.Upstreams {
		if _, _, err := s.upstreams.Upsert(ctx, strings.TrimSpace(item.ID), item, nil); err != nil {
			return nil, err
		}
	}
	for _, item := range req.TLS {
		if _, _, err := s.tlsRepo.Upsert(ctx, strings.TrimSpace(item.ID), item, nil); err != nil {
			return nil, err
		}
	}
	for _, item := range req.ETPs {
		if _, _, err := s.etps.Upsert(ctx, strings.TrimSpace(item.ID), item, nil); err != nil {
			return nil, err
		}
	}
	for i, item := range req.Plugins {
		if _, _, err := s.plugins.Upsert(ctx, strings.TrimSpace(item.ID), phases[i], item, nil); err != nil {
			return nil, err
		}
	}
	for _, item := range req.Routes {
		if _, _, err := s.routes.Upsert(ctx, strings.TrimSpace(item.ID), item, nil); err != nil {
			return nil, err
		}
	}

	return &ImportResult{
		Mode:      mode,
		Listeners: len(req.Listeners),
		Upstreams: len(req.Upstreams),
		TLS:       len(req.TLS),
		ETPs:      len(req.ETPs),
		Plugins:   len(req.Plugins),
		Routes:    len(req.Routes),
		Note:      "Imported into working draft. Open and approve a Change Request (PR) to publish to velda-sync.",
	}, nil
}
