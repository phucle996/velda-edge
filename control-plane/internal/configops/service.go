package configops

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/container"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type ImportStager func(ctx context.Context, actor user.Actor, req ImportRequest) (string, error)

type Service struct {
	repo         *Repository
	syncSvc      *syncbranch.Service
	importStager ImportStager
}

func NewService(store *db.Store, secrets *secretbox.Box, dpSealer *secretbox.DPSealer, syncSvc *syncbranch.Service) *Service {
	return &Service{
		repo:    NewRepository(store, secrets, dpSealer),
		syncSvc: syncSvc,
	}
}

func (s *Service) SetImportStager(fn ImportStager) {
	s.importStager = fn
}

func (s *Service) Export(ctx context.Context, actor user.Actor, include map[string]bool) (*ExportBundle, error) {
	if len(include) == 0 {
		include = map[string]bool{
			"active_release": true,
			"listeners":      true,
			"upstreams":      true,
			"containers":     true,
			"tls":            true,
			"etp":            true,
			"plugins":        true,
			"routes":         true,
		}
	}
	bundle := &ExportBundle{
		SchemaVersion: 1,
		ExportedAt:    time.Now().UTC(),
	}

	var draft *syncbranch.WorkingDraft
	needDraft := include["listeners"] || include["upstreams"] || include["containers"] || include["tls"] || include["etp"] || include["plugins"] || include["routes"] ||
		(actor.EffectiveLevel() != user.RootLevel && (include["commits"] || include["prs"]))
	if needDraft {
		d, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			return nil, err
		}
		draft = &d
		if include["listeners"] {
			v := draft.Listeners
			if v == nil {
				v = []listener.Listener{}
			}
			bundle.Listeners = &v
		}
		if include["upstreams"] {
			v := make([]upstream.Upstream, len(draft.Upstreams))
			for i, u := range draft.Upstreams {
				v[i] = upstream.Redact(u)
			}
			bundle.Upstreams = &v
		}
		if include["containers"] {
			v := make([]container.Container, len(draft.Containers))
			for i, c := range draft.Containers {
				v[i] = container.Redact(c)
			}
			bundle.Containers = &v
		}
		if include["tls"] {
			v := make([]tlspkg.Profile, len(draft.TLS))
			for i, t := range draft.TLS {
				v[i] = tlspkg.Redact(t)
			}
			bundle.TLS = &v
		}
		if include["etp"] {
			v := make([]etp.ETP, 0, len(draft.ETPs))
			for _, e := range draft.ETPs {
				if !etp.CanAccess(actor, e.OwnerID, e.OwnerLevel) {
					continue
				}
				v = append(v, etp.Redact(e))
			}
			bundle.ETPs = &v
		}
		if include["plugins"] {
			v := make([]plugin.Plugin, len(draft.Plugins))
			for i, p := range draft.Plugins {
				v[i] = plugin.Redact(p)
			}
			bundle.Plugins = &v
		}
		if include["routes"] {
			v := draft.Routes
			if v == nil {
				v = []route.Route{}
			}
			bundle.Routes = &v
		}
	}

	var owners map[string]etpOwnerInfo
	if draft != nil && actor.EffectiveLevel() != user.RootLevel {
		owners = buildETPOwnerMap(draft.ETPs)
	}

	if include["active_release"] {
		if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
			s.syncSvc.FilterReleaseForActor(ctx, actor, active)
			bundle.ActiveRelease = active
		}
	}
	if include["releases"] {
		rels, err := s.syncSvc.ListReleases(ctx, 50)
		if err != nil {
			return nil, err
		}
		if rels == nil {
			rels = []syncbranch.Release{}
		}
		for i := range rels {
			s.syncSvc.FilterReleaseForActor(ctx, actor, &rels[i])
		}
		bundle.Releases = &rels
	}
	if include["commits"] {
		commits, err := s.repo.ExportCommits(ctx)
		if err != nil {
			return nil, err
		}
		commits = filterExportCommitsForActor(actor, commits, owners)
		bundle.Commits = &commits
	}
	if include["prs"] {
		prs, err := s.repo.ExportPRs(ctx)
		if err != nil {
			return nil, err
		}
		prs = filterExportPRsForActor(actor, prs, owners)
		bundle.PRs = &prs
	}
	if include["discussions"] {
		discussions, err := s.repo.ExportDiscussions(ctx)
		if err != nil {
			return nil, err
		}
		bundle.Discussions = &discussions
	}
	if include["roles"] {
		roles, err := s.repo.ExportRoles(ctx, actor)
		if err != nil {
			return nil, err
		}
		bundle.Roles = &roles
	}
	if include["obs_connections"] {
		conns, err := s.repo.ExportObsConnections(ctx)
		if err != nil {
			return nil, err
		}
		bundle.ObsConnections = &conns
	}
	return bundle, nil
}

func (s *Service) Import(ctx context.Context, actor user.Actor, req ImportRequest, dryRun bool) (*ImportResult, error) {
	if dryRun {
		return s.DryRunApply(ctx, req)
	}
	if s.importStager != nil {
		res, err := s.DryRunApply(ctx, req)
		if err != nil {
			return nil, err
		}
		cid, err := s.importStager(ctx, actor, req)
		if err != nil {
			return nil, err
		}
		res.DryRun = false
		res.CommitID = cid
		res.Note = fmt.Sprintf("Staged as personal commit %s. Open a Pull Request to validate and publish.", cid)
		return res, nil
	}
	return s.ApplyToDraft(ctx, req)
}

func (s *Service) ApplyToDraft(ctx context.Context, req ImportRequest) (*ImportResult, error) {
	mode := strings.ToLower(strings.TrimSpace(req.Mode))
	if mode == "" {
		mode = "merge"
	}
	if mode != "merge" && mode != "replace" {
		return nil, errx.Validation("invalid_mode", "mode must be 'merge' or 'replace'")
	}
	phases, err := validateImportItems(&req)
	if err != nil {
		return nil, err
	}
	if err := s.repo.ApplyDraft(ctx, mode, req, phases, false); err != nil {
		return nil, err
	}
	return &ImportResult{
		Mode:       mode,
		Listeners:  len(req.Listeners),
		Upstreams:  len(req.Upstreams),
		Containers: len(req.Containers),
		TLS:        len(req.TLS),
		ETPs:       len(req.ETPs),
		Plugins:    len(req.Plugins),
		Routes:     len(req.Routes),
		Note:       "Imported into working draft. Open and approve a Change Request (PR) to publish to velda-sync.",
	}, nil
}

func (s *Service) DryRunApply(ctx context.Context, req ImportRequest) (*ImportResult, error) {
	mode := strings.ToLower(strings.TrimSpace(req.Mode))
	if mode == "" {
		mode = "merge"
	}
	if mode != "merge" && mode != "replace" {
		return nil, errx.Validation("invalid_mode", "mode must be 'merge' or 'replace'")
	}
	phases, err := validateImportItems(&req)
	if err != nil {
		return nil, err
	}
	if err := s.repo.ApplyDraft(ctx, mode, req, phases, true); err != nil {
		return nil, err
	}
	return &ImportResult{
		Mode:       mode,
		DryRun:     true,
		Listeners:  len(req.Listeners),
		Upstreams:  len(req.Upstreams),
		Containers: len(req.Containers),
		TLS:        len(req.TLS),
		ETPs:       len(req.ETPs),
		Plugins:    len(req.Plugins),
		Routes:     len(req.Routes),
		Note:       "Dry-run validation passed (no changes written to working draft).",
	}, nil
}

func validateImportItems(req *ImportRequest) ([]string, error) {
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
	for i := range req.Containers {
		if err := container.ValidateAndNormalize(strings.TrimSpace(req.Containers[i].ID), &req.Containers[i]); err != nil {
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
	return phases, nil
}

func (s *Service) RekeySecrets(ctx context.Context) (*RekeyResult, error) {
	return s.repo.RekeySecrets(ctx)
}
