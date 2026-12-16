package sync

import (
	"bytes"
	"context"
	"encoding/json"
	"log"
	"sync/atomic"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/aigw"
	"github.com/phucle/velda-edge/control-plane/internal/container"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

const (
	HeaderConfigHash = "X-Velda-Config-Hash"
	HeaderRevision   = "X-Velda-Revision"
)

type Release struct {
	Revision     uint64          `json:"revision"`
	ConfigHash   string          `json:"config_hash"`
	ManifestJSON json.RawMessage `json:"manifest_json,omitempty"`
	DomainsJSON  json.RawMessage `json:"domains_json,omitempty"`
	Summary      string          `json:"summary"`
	SourcePRID   *string         `json:"source_pr_id,omitempty"`
	CreatedBy    string          `json:"created_by"`
	IsActive     bool            `json:"is_active"`
	CreatedAt    time.Time       `json:"created_at"`
}

type StatusReport struct {
	ActiveRelease         *Release `json:"active_release"`
	HasUnpublishedChanges bool     `json:"has_unpublished_changes"`
	DraftValidationError  string   `json:"draft_validation_error"`
}

type cachedSnapshot struct {
	Revision    uint64
	ConfigHash  string
	BundleJSON  []byte
	ZstdPayload []byte
	GzipPayload []byte
}

type Service struct {
	repo                 *Repository
	listeners            *listener.Repository
	upstreams            *upstream.Repository
	containers           *container.Repository
	aigwRepo             *aigw.Repository
	tlsRepo              *tlspkg.Repository
	etps                 *etp.Repository
	plugins              *plugin.Repository
	routes               *route.Repository
	cached               atomic.Pointer[cachedSnapshot]
	syncPollsOK          atomic.Uint64
	syncPollsNotModified atomic.Uint64
	syncPollsError       atomic.Uint64
}

func NewService(
	store *db.Store,
	secrets *secretbox.Box,
	dpSealer *secretbox.DPSealer,
	listeners *listener.Repository,
	upstreams *upstream.Repository,
	tlsRepo *tlspkg.Repository,
	etps *etp.Repository,
	plugins *plugin.Repository,
	routes *route.Repository,
) *Service {
	return &Service{
		repo:       NewRepository(store, secrets, dpSealer),
		listeners:  listeners,
		upstreams:  upstreams,
		containers: container.NewRepository(store),
		aigwRepo:   aigw.NewRepository(store, secrets, dpSealer),
		tlsRepo:    tlsRepo,
		etps:       etps,
		plugins:    plugins,
		routes:     routes,
	}
}

func (s *Service) Healthy(ctx context.Context) bool {
	if s == nil {
		return false
	}
	if s.repo != nil && s.repo.store != nil {
		return s.repo.Ping(ctx)
	}
	return s.cached.Load() != nil
}

func (s *Service) LoadActiveCache(ctx context.Context) error {
	if s.repo == nil {
		return nil
	}
	snap, err := s.repo.LoadActiveSnapshot(ctx)
	if err != nil {
		return err
	}
	s.cached.Store(snap)
	return nil
}

func (s *Service) StartReplicaListener(ctx context.Context) {
	if s.repo == nil || !s.repo.IsPostgres() {
		return
	}
	go func() {
		for {
			if ctx.Err() != nil {
				return
			}
			err := s.repo.ListenReleases(ctx, func() {
				if err := s.LoadActiveCache(ctx); err != nil {
					log.Printf("[Sync] cache reload warning: %v", err)
				}
			}, func() {
				if err := s.LoadActiveCache(ctx); err != nil {
					log.Printf("[Sync] cache reload after NOTIFY failed: %v", err)
				}
			})
			if err != nil && ctx.Err() == nil {
				log.Printf("[Sync] PG LISTEN error (reconnecting in 2s): %v", err)
				select {
				case <-time.After(2 * time.Second):
				case <-ctx.Done():
					return
				}
			}
		}
	}()
}

func (s *Service) ReadWorkingDraft(ctx context.Context) (WorkingDraft, error) {
	lsns, _, err := s.listeners.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	ups, _, err := s.upstreams.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	ctrs, _, err := s.containers.ListContainers(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	tlsItems, _, err := s.tlsRepo.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	etpItems, _, err := s.etps.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	plgs, _, err := s.plugins.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	rts, _, err := s.routes.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	var aiModels []aigw.AiModel
	var llmUps []aigw.LlmUpstream
	var aiKeys []aigw.AiKey
	if s.aigwRepo != nil {
		aiModels, err = s.aigwRepo.ListAllAiModelsForSync(ctx)
		if err != nil {
			return WorkingDraft{}, err
		}
		llmUps, err = s.aigwRepo.ListAllLlmUpstreamsForSync(ctx)
		if err != nil {
			return WorkingDraft{}, err
		}
		aiKeys, err = s.aigwRepo.ListAllAiKeysForSync(ctx)
		if err != nil {
			return WorkingDraft{}, err
		}
	}
	return WorkingDraft{
		Listeners:    lsns,
		Upstreams:    ups,
		Containers:   ctrs,
		AiModels:     aiModels,
		LlmUpstreams: llmUps,
		AiKeys:       aiKeys,
		TLS:          tlsItems,
		ETPs:         etpItems,
		Plugins:      plgs,
		Routes:       rts,
	}, nil
}

func (s *Service) TriggerAIRefresh(ctx context.Context) {
	if s == nil || s.cached.Load() == nil || s.aigwRepo == nil {
		return
	}
	models, err := s.aigwRepo.ListAllAiModelsForSync(ctx)
	if err != nil {
		log.Printf("[Sync] AI refresh skipped (models): %v", err)
		return
	}
	ups, err := s.aigwRepo.ListAllLlmUpstreamsForSync(ctx)
	if err != nil {
		log.Printf("[Sync] AI refresh skipped (upstreams): %v", err)
		return
	}
	keys, err := s.aigwRepo.ListAllAiKeysForSync(ctx)
	if err != nil {
		log.Printf("[Sync] AI refresh skipped (keys): %v", err)
		return
	}
	dec, err := s.repo.DecryptDraft(WorkingDraft{LlmUpstreams: ups})
	if err != nil {
		log.Printf("[Sync] AI refresh skipped (seal): %v", err)
		return
	}
	aiDomain, err := buildAIDomain(models, dec.LlmUpstreams, keys)
	if err != nil {
		log.Printf("[Sync] AI refresh skipped (build): %v", err)
		return
	}
	rel, compiled, err := s.repo.PatchActiveDomains(ctx, "ai gateway config updated", "ai-gateway", func(domains map[string]json.RawMessage) (bool, error) {
		domains["ai"] = aiDomain
		return true, nil
	})
	if err != nil {
		log.Printf("[Sync] AI refresh skipped: %v", err)
		return
	}
	if rel != nil && compiled != nil {
		s.cached.Store(&cachedSnapshot{
			Revision:    compiled.Revision,
			ConfigHash:  compiled.ConfigHash,
			BundleJSON:  compiled.BundleJSON,
			ZstdPayload: compiled.ZstdPayload,
			GzipPayload: compiled.GzipPayload,
		})
	}
}

func (s *Service) RefreshActiveETPCredentials(ctx context.Context, etpID, newKey, newSecret, createdBy string) (*Release, error) {
	if s == nil || s.cached.Load() == nil {
		return nil, nil
	}
	syncSecret := newSecret
	if s.repo.dpSealer.Enabled() {
		sealed, err := s.repo.dpSealer.SealBytes([]byte(newSecret), secretbox.AADETP(etpID))
		if err != nil {
			return nil, err
		}
		syncSecret = sealed
	}
	rel, compiled, err := s.repo.PatchActiveDomains(ctx, "rotate etp key "+etpID, createdBy, func(domains map[string]json.RawMessage) (bool, error) {
		raw, ok := domains["etp"]
		if !ok || len(raw) == 0 {
			return false, nil
		}
		var doc struct {
			SchemaVersion uint32           `json:"schema_version"`
			ETPs          []map[string]any `json:"etps"`
		}
		if err := json.Unmarshal(raw, &doc); err != nil {
			return false, err
		}
		updated := false
		for i := range doc.ETPs {
			if id, _ := doc.ETPs[i]["id"].(string); id == etpID {
				doc.ETPs[i]["connection_key"] = newKey
				doc.ETPs[i]["connection_secret"] = syncSecret
				updated = true
				break
			}
		}
		if !updated {
			return false, nil
		}
		patched, err := json.Marshal(doc)
		if err != nil {
			return false, err
		}
		domains["etp"] = patched
		return true, nil
	})
	if err != nil {
		return nil, err
	}
	if rel != nil && compiled != nil {
		s.cached.Store(&cachedSnapshot{
			Revision:    compiled.Revision,
			ConfigHash:  compiled.ConfigHash,
			BundleJSON:  compiled.BundleJSON,
			ZstdPayload: compiled.ZstdPayload,
			GzipPayload: compiled.GzipPayload,
		})
		rel.DomainsJSON = secretbox.RedactJSON(rel.DomainsJSON, secretbox.AllConfigSecretKeys())
	}
	return rel, nil
}

func (s *Service) CompilePreview(ctx context.Context, draft WorkingDraft, nextRev uint64) (*CompiledBundle, error) {
	dec, err := s.repo.DecryptDraft(draft)
	if err != nil {
		return nil, err
	}
	return Compile(dec, nextRev)
}

func (s *Service) ValidateDryRun(ctx context.Context) (*CompiledBundle, error) {
	draft, err := s.ReadWorkingDraft(ctx)
	if err != nil {
		return nil, err
	}
	draft, err = s.repo.DecryptDraft(draft)
	if err != nil {
		return nil, err
	}
	nextRev := uint64(1)
	if cur := s.cached.Load(); cur != nil {
		nextRev = cur.Revision + 1
	}
	return Compile(draft, nextRev)
}

func (s *Service) PublishWorkingDraft(ctx context.Context, summary string, sourcePRID *string, createdBy string) (*Release, error) {
	return s.PublishWorkingDraftAtBase(ctx, nil, summary, sourcePRID, createdBy)
}

func (s *Service) PublishWorkingDraftAtBase(ctx context.Context, expectedBaseRev *uint64, summary string, sourcePRID *string, createdBy string) (*Release, error) {
	draft, err := s.ReadWorkingDraft(ctx)
	if err != nil {
		return nil, err
	}
	return s.PublishDraftAtBase(ctx, draft, expectedBaseRev, summary, sourcePRID, createdBy)
}

func (s *Service) PublishDraft(ctx context.Context, draft WorkingDraft, summary string, sourcePRID *string, createdBy string) (*Release, error) {
	return s.PublishDraftAtBase(ctx, draft, nil, summary, sourcePRID, createdBy)
}

func (s *Service) PublishDraftAtBase(ctx context.Context, draft WorkingDraft, expectedBaseRev *uint64, summary string, sourcePRID *string, createdBy string) (*Release, error) {
	rel, compiled, err := s.repo.PublishDraftAtBase(ctx, draft, expectedBaseRev, summary, sourcePRID, createdBy)
	if err != nil {
		return nil, err
	}
	s.cached.Store(&cachedSnapshot{
		Revision:    compiled.Revision,
		ConfigHash:  compiled.ConfigHash,
		BundleJSON:  compiled.BundleJSON,
		ZstdPayload: compiled.ZstdPayload,
		GzipPayload: compiled.GzipPayload,
	})
	rel.DomainsJSON = secretbox.RedactJSON(rel.DomainsJSON, secretbox.AllConfigSecretKeys())
	return rel, nil
}

func (s *Service) RollbackToRevision(ctx context.Context, targetRev uint64, createdBy string) (*Release, error) {
	rel, compiled, err := s.repo.RollbackToRevision(ctx, targetRev, createdBy)
	if err != nil {
		return nil, err
	}
	s.cached.Store(&cachedSnapshot{
		Revision:    compiled.Revision,
		ConfigHash:  compiled.ConfigHash,
		BundleJSON:  compiled.BundleJSON,
		ZstdPayload: compiled.ZstdPayload,
		GzipPayload: compiled.GzipPayload,
	})
	rel.DomainsJSON = secretbox.RedactJSON(rel.DomainsJSON, secretbox.AllConfigSecretKeys())
	return rel, nil
}

func (s *Service) GetActiveRelease(ctx context.Context) (*Release, error) {
	rel, err := s.repo.GetActiveRelease(ctx)
	if err != nil || rel == nil {
		return rel, err
	}
	rel.DomainsJSON = secretbox.RedactJSON(rel.DomainsJSON, secretbox.AllConfigSecretKeys())
	return rel, nil
}

func (s *Service) GetStatus(ctx context.Context) (*StatusReport, error) {
	active, err := s.GetActiveRelease(ctx)
	if err != nil {
		return nil, err
	}
	hasUnpublished := false
	var validationErr string
	if draft, derr := s.ReadWorkingDraft(ctx); derr == nil {
		rev := uint64(1)
		if active != nil {
			rev = active.Revision
		}
		compiled, cerr := Compile(draft, rev)
		if cerr != nil {
			validationErr = cerr.Error()
			hasUnpublished = true
		} else if active == nil {
			hasUnpublished = len(draft.Listeners)+len(draft.Upstreams)+len(draft.Containers)+len(draft.Routes)+len(draft.Plugins)+len(draft.TLS)+len(draft.ETPs) > 0
		} else {
			compiledRedacted := secretbox.RedactJSON(compiled.DomainsJSON, secretbox.AllConfigSecretKeys())
			var v1, v2 any
			c1, c2 := []byte(compiledRedacted), []byte(active.DomainsJSON)
			if json.Unmarshal(c1, &v1) == nil {
				if b, err := json.Marshal(v1); err == nil {
					c1 = b
				}
			}
			if json.Unmarshal(c2, &v2) == nil {
				if b, err := json.Marshal(v2); err == nil {
					c2 = b
				}
			}
			hasUnpublished = !bytes.Equal(c1, c2)
		}
	}
	return &StatusReport{
		ActiveRelease:         active,
		HasUnpublishedChanges: hasUnpublished,
		DraftValidationError:  validationErr,
	}, nil
}

func (s *Service) ListReleases(ctx context.Context, limit int) ([]Release, error) {
	if limit <= 0 || limit > 200 {
		limit = 50
	}
	return s.repo.ListReleases(ctx, limit)
}

func (s *Service) GetRelease(ctx context.Context, rev uint64) (*Release, error) {
	rel, err := s.repo.GetRelease(ctx, rev)
	if err != nil {
		return nil, err
	}
	rel.DomainsJSON = secretbox.RedactJSON(rel.DomainsJSON, secretbox.AllConfigSecretKeys())
	return rel, nil
}

func (s *Service) FilterReleaseForActor(ctx context.Context, actor user.Actor, rel *Release) {
	if rel == nil || len(rel.DomainsJSON) == 0 || actor.EffectiveLevel() == user.RootLevel {
		return
	}
	var domains map[string]json.RawMessage
	if json.Unmarshal(rel.DomainsJSON, &domains) != nil {
		return
	}
	etpRaw, ok := domains["etp"]
	if !ok || len(etpRaw) == 0 {
		return
	}
	var wrapper map[string]json.RawMessage
	if json.Unmarshal(etpRaw, &wrapper) != nil {
		return
	}
	var items []json.RawMessage
	if json.Unmarshal(wrapper["etps"], &items) != nil {
		return
	}
	etpList, _, err := s.etps.List(ctx, 10_000, 0, nil)
	if err != nil {
		return
	}
	owners := make(map[string]etp.ETP, len(etpList))
	for _, e := range etpList {
		owners[e.ID] = e
	}
	kept := make([]json.RawMessage, 0, len(items))
	for _, it := range items {
		var meta struct {
			ID string `json:"id"`
		}
		if json.Unmarshal(it, &meta) != nil {
			continue
		}
		if e, found := owners[meta.ID]; found && etp.CanAccess(actor, e.OwnerID, e.OwnerLevel) {
			kept = append(kept, it)
		}
	}
	wrapper["etps"], _ = json.Marshal(kept)
	domains["etp"], _ = json.Marshal(wrapper)
	if out, err := json.Marshal(domains); err == nil {
		rel.DomainsJSON = out
	}
}
