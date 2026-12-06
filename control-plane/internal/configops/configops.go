package configops

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

type ExportBundle struct {
	SchemaVersion int                  `json:"schema_version"`
	ExportedAt    time.Time            `json:"exported_at"`
	ActiveRelease *syncbranch.Release  `json:"active_release,omitempty"`
	Listeners     []listener.Listener  `json:"listeners"`
	Upstreams     []upstream.Upstream  `json:"upstreams"`
	TLS           []tlspkg.Profile     `json:"tls"`
	ETPs          []etp.ETP            `json:"etp"`
	Plugins       []plugin.Plugin      `json:"plugins"`
	Routes        []route.Route        `json:"routes"`
	Releases      []syncbranch.Release `json:"releases,omitempty"`
}

type ImportRequest struct {
	Mode      string                   `json:"mode"` // "merge" or "replace"
	Listeners []listener.UpsertRequest `json:"listeners,omitempty"`
	Upstreams []upstream.UpsertRequest `json:"upstreams,omitempty"`
	TLS       []tlspkg.UpsertRequest   `json:"tls,omitempty"`
	ETPs      []etp.UpsertRequest      `json:"etp,omitempty"`
	Plugins   []plugin.UpsertRequest   `json:"plugins,omitempty"`
	Routes    []route.UpsertRequest    `json:"routes,omitempty"`
}

type ImportResult struct {
	Mode      string `json:"mode"`
	Listeners int    `json:"listeners"`
	Upstreams int    `json:"upstreams"`
	TLS       int    `json:"tls"`
	ETPs      int    `json:"etp"`
	Plugins   int    `json:"plugins"`
	Routes    int    `json:"routes"`
	Note      string `json:"note"`
}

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

// ApplyToDraft validates and applies a declarative ImportRequest to the PostgreSQL working draft.
// It never auto-publishes a release; operators review diff and approve/merge a ChangeOps PR.
func (s *Service) ApplyToDraft(ctx context.Context, req ImportRequest) (*ImportResult, error) {
	mode := strings.ToLower(strings.TrimSpace(req.Mode))
	if mode == "" {
		mode = "merge"
	}
	if mode != "merge" && mode != "replace" {
		return nil, httpx.Validation("invalid_mode", "mode must be 'merge' or 'replace'")
	}

	// Pre-validate every item before touching PostgreSQL.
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

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	g := v1.Group("/config", mw.Admin)
	g.GET("/export", mw.Perm("config:read"), func(c *gin.Context) {
		includeRels := strings.EqualFold(c.Query("include_releases"), "true") || c.Query("include_releases") == "1"
		bundle, err := svc.Export(c.Request.Context(), includeRels)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		if strings.EqualFold(c.Query("download"), "true") || c.Query("download") == "1" {
			raw, _ := json.MarshalIndent(bundle, "", "  ")
			c.Header("Content-Disposition", fmt.Sprintf(`attachment; filename="velda-config-%s.json"`, time.Now().UTC().Format("20060102-150405")))
			c.Data(http.StatusOK, "application/json", raw)
			return
		}
		c.JSON(http.StatusOK, bundle)
	})

	g.POST("/import", mw.Perm("config:write"), mw.Audit, func(c *gin.Context) {
		var req ImportRequest
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		res, err := svc.ApplyToDraft(c.Request.Context(), req)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, res)
	})
}
