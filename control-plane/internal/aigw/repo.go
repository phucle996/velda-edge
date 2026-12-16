package aigw

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Repository struct {
	store    *db.Store
	secrets  *secretbox.Box
	dpSealer *secretbox.DPSealer
}

func NewRepository(store *db.Store, secrets *secretbox.Box, dpSealer *secretbox.DPSealer) *Repository {
	return &Repository{store: store, secrets: secrets, dpSealer: dpSealer}
}

func GenerateAiKeyToken() (plaintext, prefix, hashHex string, err error) {
	raw := make([]byte, 24)
	if _, err = rand.Read(raw); err != nil {
		return "", "", "", err
	}
	hexPart := hex.EncodeToString(raw)
	plaintext = "vda_" + hexPart
	prefix = "vda_" + hexPart[:8] + "..."
	sum := sha256.Sum256([]byte(plaintext))
	hashHex = hex.EncodeToString(sum[:])
	return plaintext, prefix, hashHex, nil
}

func (r *Repository) ListAllLlmUpstreamsForSync(ctx context.Context) ([]LlmUpstream, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, transport, base_path, endpoints_json, headers_json,
		       kv_cache_affinity, max_inflight_per_endpoint, ttft_timeout_ms,
		       owner_id, owner_level, enabled, version, created_at, updated_at
		FROM llm_upstreams
		ORDER BY id ASC
	`)
	if err != nil {
		return nil, errx.Internal("list llm upstreams for sync", err)
	}
	defer func() { _ = rows.Close() }()
	return scanLlmUpstreams(rows)
}

func (r *Repository) ListLlmUpstreams(ctx context.Context, actor user.Actor) ([]LlmUpstream, error) {
	eff := actor.EffectiveLevel()
	rows, err := r.store.Query(ctx, `
		SELECT id, transport, base_path, endpoints_json, headers_json,
		       kv_cache_affinity, max_inflight_per_endpoint, ttft_timeout_ms,
		       owner_id, owner_level, enabled, version, created_at, updated_at
		FROM llm_upstreams
		WHERE (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		ORDER BY id ASC
	`, eff, eff, actor.ID, eff)
	if err != nil {
		return nil, errx.Internal("list llm upstreams", err)
	}
	defer func() { _ = rows.Close() }()
	return scanLlmUpstreams(rows)
}

func (r *Repository) GetLlmUpstream(ctx context.Context, actor user.Actor, id string) (*LlmUpstream, error) {
	eff := actor.EffectiveLevel()
	row := r.store.QueryRow(ctx, `
		SELECT id, transport, base_path, endpoints_json, headers_json,
		       kv_cache_affinity, max_inflight_per_endpoint, ttft_timeout_ms,
		       owner_id, owner_level, enabled, version, created_at, updated_at
		FROM llm_upstreams
		WHERE id = ?
		  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
	`, strings.TrimSpace(id), eff, eff, actor.ID, eff)
	u, err := scanOneLlmUpstream(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("llm_upstream_not_found", "llm upstream "+id+" not found")
	}
	if err != nil {
		return nil, errx.Internal("get llm upstream", err)
	}
	return u, nil
}

func (r *Repository) sealHeaders(id string, inputs []LlmHeaderInput, existing []LlmSealedHeader) ([]LlmSealedHeader, error) {
	prevByName := make(map[string]string, len(existing))
	for _, h := range existing {
		prevByName[strings.ToLower(h.Name)] = h.ValueEnc
	}
	aad := secretbox.AADLlmUpstream(id)
	out := make([]LlmSealedHeader, 0, len(inputs))
	for _, h := range inputs {
		prevEnc := prevByName[strings.ToLower(h.Name)]
		if h.Value == "" {
			if prevEnc == "" {
				return nil, errx.Validation("missing_header_value", "header "+h.Name+" requires a non-empty value")
			}
			out = append(out, LlmSealedHeader{Name: h.Name, ValueEnc: prevEnc})
			continue
		}
		sealed, err := secretbox.SealDPString(r.dpSealer, r.secrets, h.Value, prevEnc, aad)
		if err != nil {
			return nil, errx.Internal("seal llm upstream header", err)
		}
		out = append(out, LlmSealedHeader{Name: h.Name, ValueEnc: sealed})
	}
	return out, nil
}

func (r *Repository) CreateLlmUpstream(ctx context.Context, actor user.Actor, id string, req LlmUpstreamUpsert) (*LlmUpstream, error) {
	if err := ValidateLlmUpstream(id, &req); err != nil {
		return nil, err
	}
	sealedHeaders, err := r.sealHeaders(id, req.Headers, nil)
	if err != nil {
		return nil, err
	}
	epJSON, _ := json.Marshal(req.Endpoints)
	hdrJSON, _ := json.Marshal(sealedHeaders)
	kvAff := *req.KVCacheAffinity
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	now := r.store.NowArg()
	_, err = r.store.Exec(ctx, `
		INSERT INTO llm_upstreams (
			id, transport, base_path, endpoints_json, headers_json,
			kv_cache_affinity, max_inflight_per_endpoint, ttft_timeout_ms,
			owner_id, owner_level, enabled, version, created_at, updated_at
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)
	`, id, req.Transport, req.BasePath, string(epJSON), string(hdrJSON),
		kvAff, req.MaxInflightPerEndpoint, req.TTFTTimeoutMs,
		actor.ID, actor.EffectiveLevel(), enabled, now, now)
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("llm_upstream_exists", "llm upstream "+id+" already exists", nil)
		}
		return nil, errx.Internal("create llm upstream", err)
	}
	return r.GetLlmUpstream(ctx, actor, id)
}

func (r *Repository) UpdateLlmUpstream(ctx context.Context, actor user.Actor, id string, req LlmUpstreamUpsert) (*LlmUpstream, error) {
	if err := ValidateLlmUpstream(id, &req); err != nil {
		return nil, err
	}
	existing, err := r.GetLlmUpstream(ctx, actor, id)
	if err != nil {
		return nil, err
	}
	sealedHeaders, err := r.sealHeaders(id, req.Headers, existing.SealedHeaders)
	if err != nil {
		return nil, err
	}
	epJSON, _ := json.Marshal(req.Endpoints)
	hdrJSON, _ := json.Marshal(sealedHeaders)
	kvAff := *req.KVCacheAffinity
	enabled := existing.Enabled
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	eff := actor.EffectiveLevel()
	res, err := r.store.Exec(ctx, `
		WITH authorized AS (
			SELECT id FROM llm_upstreams
			WHERE id = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		UPDATE llm_upstreams
		SET transport = ?, base_path = ?, endpoints_json = ?, headers_json = ?,
		    kv_cache_affinity = ?, max_inflight_per_endpoint = ?, ttft_timeout_ms = ?,
		    enabled = ?, version = version + 1, updated_at = ?
		WHERE id IN (SELECT id FROM authorized)
	`, id, eff, eff, actor.ID, eff,
		req.Transport, req.BasePath, string(epJSON), string(hdrJSON),
		kvAff, req.MaxInflightPerEndpoint, req.TTFTTimeoutMs,
		enabled, r.store.NowArg())
	if err != nil {
		return nil, errx.Internal("update llm upstream", err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return nil, errx.NotFound("llm_upstream_not_found", "llm upstream "+id+" not found")
	}
	return r.GetLlmUpstream(ctx, actor, id)
}

func (r *Repository) DeleteLlmUpstream(ctx context.Context, actor user.Actor, id string) error {
	eff := actor.EffectiveLevel()
	res, err := r.store.Exec(ctx, `
		WITH authorized AS (
			SELECT id FROM llm_upstreams
			WHERE id = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		DELETE FROM llm_upstreams WHERE id IN (SELECT id FROM authorized)
	`, strings.TrimSpace(id), eff, eff, actor.ID, eff)
	if err != nil {
		return errx.Internal("delete llm upstream", err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return errx.NotFound("llm_upstream_not_found", "llm upstream "+id+" not found")
	}
	return nil
}

func (r *Repository) ListAllAiModelsForSync(ctx context.Context) ([]AiModel, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, model_name, llm_upstream_id, guardrail_json, cache_json,
		       tokens_5h_limit, tokens_7d_limit, max_inflight,
		       owner_id, owner_level, enabled, version, created_at, updated_at
		FROM ai_models
		ORDER BY id ASC
	`)
	if err != nil {
		return nil, errx.Internal("list ai models for sync", err)
	}
	defer func() { _ = rows.Close() }()
	return scanAiModels(rows)
}

func (r *Repository) ListAiModels(ctx context.Context, actor user.Actor) ([]AiModel, error) {
	eff := actor.EffectiveLevel()
	rows, err := r.store.Query(ctx, `
		SELECT id, model_name, llm_upstream_id, guardrail_json, cache_json,
		       tokens_5h_limit, tokens_7d_limit, max_inflight,
		       owner_id, owner_level, enabled, version, created_at, updated_at
		FROM ai_models
		WHERE (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		ORDER BY id ASC
	`, eff, eff, actor.ID, eff)
	if err != nil {
		return nil, errx.Internal("list ai models", err)
	}
	defer func() { _ = rows.Close() }()
	return scanAiModels(rows)
}

func (r *Repository) GetAiModel(ctx context.Context, actor user.Actor, id string) (*AiModel, error) {
	eff := actor.EffectiveLevel()
	row := r.store.QueryRow(ctx, `
		SELECT id, model_name, llm_upstream_id, guardrail_json, cache_json,
		       tokens_5h_limit, tokens_7d_limit, max_inflight,
		       owner_id, owner_level, enabled, version, created_at, updated_at
		FROM ai_models
		WHERE id = ?
		  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
	`, strings.TrimSpace(id), eff, eff, actor.ID, eff)
	m, err := scanOneAiModel(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("ai_model_not_found", "ai model "+id+" not found")
	}
	if err != nil {
		return nil, errx.Internal("get ai model", err)
	}
	return m, nil
}

func canAccessOwner(actor user.Actor, ownerID string, ownerLevel int) bool {
	eff := actor.EffectiveLevel()
	if eff == user.RootLevel {
		return true
	}
	if eff < ownerLevel {
		return true
	}
	return ownerID != "" && ownerID == actor.ID && eff <= ownerLevel
}

func (r *Repository) checkModelReferences(ctx context.Context, actor user.Actor, req AiModelUpsert) error {
	if actor.EffectiveLevel() == user.RootLevel {
		return nil
	}
	checkOwner := func(table, id, code, label string) error {
		if id == "" {
			return nil
		}
		var ownerID string
		var ownerLevel int
		err := r.store.QueryRow(ctx, `SELECT owner_id, owner_level FROM `+table+` WHERE id = ?`, id).Scan(&ownerID, &ownerLevel)
		if errors.Is(err, sql.ErrNoRows) {
			return nil
		}
		if err != nil {
			return errx.Internal("verify "+label+" ownership", err)
		}
		if !canAccessOwner(actor, ownerID, ownerLevel) {
			return errx.Forbidden(code, "access denied to referenced "+label+" "+id)
		}
		return nil
	}
	if err := checkOwner("llm_upstreams", req.LlmUpstreamID, "llm_upstream_access_denied", "llm_upstream"); err != nil {
		return err
	}
	if req.Cache != nil && req.Cache.Enabled && req.Cache.SemanticEnabled {
		if err := checkOwner("ai_models", req.Cache.EmbeddingModelID, "embedding_model_access_denied", "embedding_model"); err != nil {
			return err
		}
		if err := checkOwner("etps", req.Cache.VectorETPID, "vector_etp_access_denied", "vector_etp"); err != nil {
			return err
		}
	}
	return nil
}

func (r *Repository) CreateAiModel(ctx context.Context, actor user.Actor, id string, req AiModelUpsert) (*AiModel, error) {
	if err := ValidateAiModel(id, &req); err != nil {
		return nil, err
	}
	if err := r.checkModelReferences(ctx, actor, req); err != nil {
		return nil, err
	}
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	var guardArg any
	if req.Guardrail != nil {
		raw, _ := json.Marshal(req.Guardrail)
		guardArg = string(raw)
	}
	var cacheArg any
	if req.Cache != nil {
		raw, _ := json.Marshal(req.Cache)
		cacheArg = string(raw)
	}
	now := r.store.NowArg()
	_, err := r.store.Exec(ctx, `
		INSERT INTO ai_models (
			id, model_name, llm_upstream_id, guardrail_json, cache_json,
			tokens_5h_limit, tokens_7d_limit, max_inflight,
			owner_id, owner_level, enabled, version, created_at, updated_at
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)
	`, id, req.ModelName, req.LlmUpstreamID, guardArg, cacheArg,
		req.Tokens5hLimit, req.Tokens7dLimit, req.MaxInflight,
		actor.ID, actor.EffectiveLevel(), enabled, now, now)
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("ai_model_exists", "ai model "+id+" already exists", nil)
		}
		return nil, errx.Internal("create ai model", err)
	}
	return r.GetAiModel(ctx, actor, id)
}

func (r *Repository) UpdateAiModel(ctx context.Context, actor user.Actor, id string, req AiModelUpsert) (*AiModel, error) {
	if err := ValidateAiModel(id, &req); err != nil {
		return nil, err
	}
	if err := r.checkModelReferences(ctx, actor, req); err != nil {
		return nil, err
	}
	existing, err := r.GetAiModel(ctx, actor, id)
	if err != nil {
		return nil, err
	}
	enabled := existing.Enabled
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	var guardArg any
	if req.Guardrail != nil {
		raw, _ := json.Marshal(req.Guardrail)
		guardArg = string(raw)
	}
	var cacheArg any
	if req.Cache != nil {
		raw, _ := json.Marshal(req.Cache)
		cacheArg = string(raw)
	}
	eff := actor.EffectiveLevel()
	res, err := r.store.Exec(ctx, `
		WITH authorized AS (
			SELECT id FROM ai_models
			WHERE id = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		UPDATE ai_models
		SET model_name = ?, llm_upstream_id = ?, guardrail_json = ?, cache_json = ?,
		    tokens_5h_limit = ?, tokens_7d_limit = ?, max_inflight = ?,
		    enabled = ?, version = version + 1, updated_at = ?
		WHERE id IN (SELECT id FROM authorized)
	`, id, eff, eff, actor.ID, eff,
		req.ModelName, req.LlmUpstreamID, guardArg, cacheArg,
		req.Tokens5hLimit, req.Tokens7dLimit, req.MaxInflight,
		enabled, r.store.NowArg())
	if err != nil {
		return nil, errx.Internal("update ai model", err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return nil, errx.NotFound("ai_model_not_found", "ai model "+id+" not found")
	}
	return r.GetAiModel(ctx, actor, id)
}

func (r *Repository) DeleteAiModel(ctx context.Context, actor user.Actor, id string) error {
	eff := actor.EffectiveLevel()
	res, err := r.store.Exec(ctx, `
		WITH authorized AS (
			SELECT id FROM ai_models
			WHERE id = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		DELETE FROM ai_models WHERE id IN (SELECT id FROM authorized)
	`, strings.TrimSpace(id), eff, eff, actor.ID, eff)
	if err != nil {
		return errx.Internal("delete ai model", err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return errx.NotFound("ai_model_not_found", "ai model "+id+" not found")
	}
	return nil
}

func (r *Repository) ListAllAiKeysForSync(ctx context.Context) ([]AiKey, error) {
	rows, err := r.store.Query(ctx, `
		SELECT key_hash, name, key_prefix, allowed_models_json,
		       tokens_5h_limit, tokens_7d_limit, max_inflight, expires_at,
		       owner_id, owner_level, created_at
		FROM ai_keys
		ORDER BY key_hash ASC
	`)
	if err != nil {
		return nil, errx.Internal("list ai keys for sync", err)
	}
	defer func() { _ = rows.Close() }()
	return scanAiKeys(rows)
}

func (r *Repository) ListAiKeys(ctx context.Context, actor user.Actor) ([]AiKey, error) {
	eff := actor.EffectiveLevel()
	rows, err := r.store.Query(ctx, `
		SELECT key_hash, name, key_prefix, allowed_models_json,
		       tokens_5h_limit, tokens_7d_limit, max_inflight, expires_at,
		       owner_id, owner_level, created_at
		FROM ai_keys
		WHERE (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		ORDER BY created_at DESC, key_hash ASC
	`, eff, eff, actor.ID, eff)
	if err != nil {
		return nil, errx.Internal("list ai keys", err)
	}
	defer func() { _ = rows.Close() }()
	return scanAiKeys(rows)
}

func (r *Repository) CreateAiKey(ctx context.Context, actor user.Actor, req AiKeyCreate) (*AiKeySecretResponse, error) {
	if err := ValidateAiKey(&req); err != nil {
		return nil, err
	}
	if !actor.IsAdmin() {
		for _, mid := range req.AllowedModels {
			if mid == "*" {
				return nil, errx.Forbidden("wildcard_models_forbidden", "only admins may create wildcard ('*') AI keys")
			}
			var ownerID string
			var ownerLevel int
			err := r.store.QueryRow(ctx, `SELECT owner_id, owner_level FROM ai_models WHERE id = ? OR model_name = ? LIMIT 1`, mid, mid).Scan(&ownerID, &ownerLevel)
			if err == nil && !canAccessOwner(actor, ownerID, ownerLevel) {
				return nil, errx.Forbidden("ai_model_access_denied", "access denied to AI model "+mid)
			}
		}
	}
	plaintext, prefix, hashHex, err := GenerateAiKeyToken()
	if err != nil {
		return nil, errx.Internal("generate ai key", err)
	}
	modelsJSON, _ := json.Marshal(req.AllowedModels)
	var expArg any
	if req.ExpiresAt != nil {
		expArg = r.store.TimeArg(req.ExpiresAt.UTC())
	}
	now := r.store.NowArg()
	_, err = r.store.Exec(ctx, `
		INSERT INTO ai_keys (
			key_hash, name, key_prefix, allowed_models_json,
			tokens_5h_limit, tokens_7d_limit, max_inflight, expires_at,
			owner_id, owner_level, created_at
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
	`, hashHex, req.Name, prefix, string(modelsJSON),
		req.Tokens5hLimit, req.Tokens7dLimit, req.MaxInflight, expArg,
		actor.ID, actor.EffectiveLevel(), now)
	if err != nil {
		return nil, errx.Internal("create ai key", err)
	}
	eff := actor.EffectiveLevel()
	row := r.store.QueryRow(ctx, `
		SELECT key_hash, name, key_prefix, allowed_models_json,
		       tokens_5h_limit, tokens_7d_limit, max_inflight, expires_at,
		       owner_id, owner_level, created_at
		FROM ai_keys
		WHERE key_hash = ?
		  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
	`, hashHex, eff, eff, actor.ID, eff)
	created, err := scanOneAiKey(row)
	if err != nil {
		return nil, errx.Internal("read created ai key", err)
	}
	return &AiKeySecretResponse{Key: *created, PlaintextKey: plaintext}, nil
}

func (r *Repository) DeleteAiKey(ctx context.Context, actor user.Actor, keyHash string) error {
	eff := actor.EffectiveLevel()
	res, err := r.store.Exec(ctx, `
		WITH authorized AS (
			SELECT key_hash FROM ai_keys
			WHERE key_hash = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		DELETE FROM ai_keys WHERE key_hash IN (SELECT key_hash FROM authorized)
	`, strings.TrimSpace(keyHash), eff, eff, actor.ID, eff)
	if err != nil {
		return errx.Internal("delete ai key", err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return errx.NotFound("ai_key_not_found", "ai key not found")
	}
	return nil
}

type rowScanner interface {
	Scan(dest ...any) error
}

func scanOneLlmUpstream(row rowScanner) (*LlmUpstream, error) {
	var u LlmUpstream
	var epRaw json.RawMessage
	var hdrRaw json.RawMessage
	if err := row.Scan(
		&u.ID, &u.Transport, &u.BasePath, db.ScanJSON(&epRaw), db.ScanJSON(&hdrRaw),
		&u.KVCacheAffinity, &u.MaxInflightPerEndpoint, &u.TTFTTimeoutMs,
		&u.OwnerID, &u.OwnerLevel, &u.Enabled, &u.Version,
		db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
	); err != nil {
		return nil, err
	}
	u.Endpoints = []LlmEndpoint{}
	if len(epRaw) > 0 {
		_ = json.Unmarshal(epRaw, &u.Endpoints)
	}
	u.SealedHeaders = []LlmSealedHeader{}
	if len(hdrRaw) > 0 {
		_ = json.Unmarshal(hdrRaw, &u.SealedHeaders)
	}
	u.Headers = make([]LlmHeader, len(u.SealedHeaders))
	for i, h := range u.SealedHeaders {
		u.Headers[i] = LlmHeader{Name: h.Name}
	}
	return &u, nil
}

func scanLlmUpstreams(rows *sql.Rows) ([]LlmUpstream, error) {
	out := []LlmUpstream{}
	for rows.Next() {
		u, err := scanOneLlmUpstream(rows)
		if err != nil {
			return nil, errx.Internal("scan llm upstream", err)
		}
		out = append(out, *u)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate llm upstreams", err)
	}
	return out, nil
}

func scanOneAiModel(row rowScanner) (*AiModel, error) {
	var m AiModel
	var guardRaw sql.NullString
	var cacheRaw sql.NullString
	if err := row.Scan(
		&m.ID, &m.ModelName, &m.LlmUpstreamID, &guardRaw, &cacheRaw,
		&m.Tokens5hLimit, &m.Tokens7dLimit, &m.MaxInflight,
		&m.OwnerID, &m.OwnerLevel, &m.Enabled, &m.Version,
		db.ScanTime(&m.CreatedAt), db.ScanTime(&m.UpdatedAt),
	); err != nil {
		return nil, err
	}
	if guardRaw.Valid && strings.TrimSpace(guardRaw.String) != "" && strings.TrimSpace(guardRaw.String) != "null" {
		var g AiGuardrailConfig
		if err := json.Unmarshal([]byte(guardRaw.String), &g); err == nil {
			if g.BlockedTerms == nil {
				g.BlockedTerms = []string{}
			}
			m.Guardrail = &g
		}
	}
	if cacheRaw.Valid && strings.TrimSpace(cacheRaw.String) != "" && strings.TrimSpace(cacheRaw.String) != "null" {
		var c AiCacheConfig
		if err := json.Unmarshal([]byte(cacheRaw.String), &c); err == nil {
			m.Cache = &c
		}
	}
	return &m, nil
}

func scanAiModels(rows *sql.Rows) ([]AiModel, error) {
	out := []AiModel{}
	for rows.Next() {
		m, err := scanOneAiModel(rows)
		if err != nil {
			return nil, errx.Internal("scan ai model", err)
		}
		out = append(out, *m)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate ai models", err)
	}
	return out, nil
}

func scanOneAiKey(row rowScanner) (*AiKey, error) {
	var k AiKey
	var modelsRaw json.RawMessage
	var expTime *time.Time
	if err := row.Scan(
		&k.KeyHash, &k.Name, &k.KeyPrefix, db.ScanJSON(&modelsRaw),
		&k.Tokens5hLimit, &k.Tokens7dLimit, &k.MaxInflight, db.ScanNullTime(&expTime),
		&k.OwnerID, &k.OwnerLevel, db.ScanTime(&k.CreatedAt),
	); err != nil {
		return nil, err
	}
	k.AllowedModels = []string{}
	if len(modelsRaw) > 0 {
		_ = json.Unmarshal(modelsRaw, &k.AllowedModels)
	}
	k.ExpiresAt = expTime
	return &k, nil
}

func scanAiKeys(rows *sql.Rows) ([]AiKey, error) {
	out := []AiKey{}
	for rows.Next() {
		k, err := scanOneAiKey(rows)
		if err != nil {
			return nil, errx.Internal("scan ai key", err)
		}
		out = append(out, *k)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate ai keys", err)
	}
	return out, nil
}
