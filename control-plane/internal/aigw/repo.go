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
		SELECT id, transport, tls_enabled, tls_sni, tls_insecure_skip_verify, base_path,
		       endpoints_json, models_json, kv_cache_affinity, max_inflight_per_endpoint,
		       ttft_timeout_ms, provider_api_key_enc, owner_id, owner_level, enabled, version,
		       created_at, updated_at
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
		SELECT id, transport, tls_enabled, tls_sni, tls_insecure_skip_verify, base_path,
		       endpoints_json, models_json, kv_cache_affinity, max_inflight_per_endpoint,
		       ttft_timeout_ms, provider_api_key_enc, owner_id, owner_level, enabled, version,
		       created_at, updated_at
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
		SELECT id, transport, tls_enabled, tls_sni, tls_insecure_skip_verify, base_path,
		       endpoints_json, models_json, kv_cache_affinity, max_inflight_per_endpoint,
		       ttft_timeout_ms, provider_api_key_enc, owner_id, owner_level, enabled, version,
		       created_at, updated_at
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

func (r *Repository) CreateLlmUpstream(ctx context.Context, actor user.Actor, id string, req LlmUpstreamUpsert) (*LlmUpstream, error) {
	if err := ValidateLlmUpstream(id, &req); err != nil {
		return nil, err
	}
	epJSON, _ := json.Marshal(req.Endpoints)
	modelsJSON, _ := json.Marshal(req.Models)
	kvAff := true
	if req.KVCacheAffinity != nil {
		kvAff = *req.KVCacheAffinity
	}
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	encKey := ""
	if req.ProviderAPIKey != nil && strings.TrimSpace(*req.ProviderAPIKey) != "" {
		sealed, err := secretbox.SealDPString(r.dpSealer, r.secrets, strings.TrimSpace(*req.ProviderAPIKey), "", secretbox.AADLlmUpstream(id))
		if err != nil {
			return nil, errx.Internal("seal llm provider api key", err)
		}
		encKey = sealed
	}
	now := r.store.NowArg()
	_, err := r.store.Exec(ctx, `
		INSERT INTO llm_upstreams (
			id, transport, tls_enabled, tls_sni, tls_insecure_skip_verify, base_path,
			endpoints_json, models_json, kv_cache_affinity, max_inflight_per_endpoint,
			ttft_timeout_ms, provider_api_key_enc, owner_id, owner_level, enabled, version,
			created_at, updated_at
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)
	`, id, req.Transport, req.TLSEnabled, req.TLSSNI, req.TLSInsecureSkipVerify, req.BasePath,
		string(epJSON), string(modelsJSON), kvAff, req.MaxInflightPerEndpoint,
		req.TTFTTimeoutMs, encKey, actor.ID, actor.EffectiveLevel(), enabled, now, now)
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
	epJSON, _ := json.Marshal(req.Endpoints)
	modelsJSON, _ := json.Marshal(req.Models)
	kvAff := existing.KVCacheAffinity
	if req.KVCacheAffinity != nil {
		kvAff = *req.KVCacheAffinity
	}
	enabled := existing.Enabled
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	encKey := existing.ProviderAPIKeyEnc
	if req.ClearProviderAPIKey {
		encKey = ""
	} else if req.ProviderAPIKey != nil && strings.TrimSpace(*req.ProviderAPIKey) != "" {
		sealed, err := secretbox.SealDPString(r.dpSealer, r.secrets, strings.TrimSpace(*req.ProviderAPIKey), existing.ProviderAPIKeyEnc, secretbox.AADLlmUpstream(id))
		if err != nil {
			return nil, errx.Internal("seal llm provider api key", err)
		}
		encKey = sealed
	}
	eff := actor.EffectiveLevel()
	res, err := r.store.Exec(ctx, `
		WITH authorized AS (
			SELECT id FROM llm_upstreams
			WHERE id = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		UPDATE llm_upstreams
		SET transport = ?, tls_enabled = ?, tls_sni = ?, tls_insecure_skip_verify = ?,
		    base_path = ?, endpoints_json = ?, models_json = ?, kv_cache_affinity = ?,
		    max_inflight_per_endpoint = ?, ttft_timeout_ms = ?, provider_api_key_enc = ?,
		    enabled = ?, version = version + 1, updated_at = ?
		WHERE id IN (SELECT id FROM authorized)
	`, id, eff, eff, actor.ID, eff,
		req.Transport, req.TLSEnabled, req.TLSSNI, req.TLSInsecureSkipVerify,
		req.BasePath, string(epJSON), string(modelsJSON), kvAff,
		req.MaxInflightPerEndpoint, req.TTFTTimeoutMs, encKey,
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

func (r *Repository) ListAllAiKeysForSync(ctx context.Context) ([]AiKey, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, name, key_prefix, key_hash, allow_all_models, allowed_models_json,
		       tokens_5h_limit, tokens_7d_limit, max_inflight, expires_at,
		       owner_id, owner_level, enabled, version, created_at, updated_at
		FROM ai_keys
		ORDER BY id ASC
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
		SELECT id, name, key_prefix, key_hash, allow_all_models, allowed_models_json,
		       tokens_5h_limit, tokens_7d_limit, max_inflight, expires_at,
		       owner_id, owner_level, enabled, version, created_at, updated_at
		FROM ai_keys
		WHERE (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		ORDER BY id ASC
	`, eff, eff, actor.ID, eff)
	if err != nil {
		return nil, errx.Internal("list ai keys", err)
	}
	defer func() { _ = rows.Close() }()
	return scanAiKeys(rows)
}

func (r *Repository) GetAiKey(ctx context.Context, actor user.Actor, id string) (*AiKey, error) {
	eff := actor.EffectiveLevel()
	row := r.store.QueryRow(ctx, `
		SELECT id, name, key_prefix, key_hash, allow_all_models, allowed_models_json,
		       tokens_5h_limit, tokens_7d_limit, max_inflight, expires_at,
		       owner_id, owner_level, enabled, version, created_at, updated_at
		FROM ai_keys
		WHERE id = ?
		  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
	`, strings.TrimSpace(id), eff, eff, actor.ID, eff)
	k, err := scanOneAiKey(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("ai_key_not_found", "ai key "+id+" not found")
	}
	if err != nil {
		return nil, errx.Internal("get ai key", err)
	}
	return k, nil
}

func (r *Repository) CreateAiKey(ctx context.Context, actor user.Actor, id string, req AiKeyUpsert) (*AiKeySecretResponse, error) {
	if err := ValidateAiKey(id, &req); err != nil {
		return nil, err
	}
	plaintext, prefix, hashHex, err := GenerateAiKeyToken()
	if err != nil {
		return nil, errx.Internal("generate ai key", err)
	}
	modelsJSON, _ := json.Marshal(req.AllowedModels)
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	var expArg any
	if req.ExpiresAt != nil {
		expArg = r.store.TimeArg(req.ExpiresAt.UTC())
	}
	now := r.store.NowArg()
	_, err = r.store.Exec(ctx, `
		INSERT INTO ai_keys (
			id, name, key_prefix, key_hash, allow_all_models, allowed_models_json,
			tokens_5h_limit, tokens_7d_limit, max_inflight, expires_at,
			owner_id, owner_level, enabled, version, created_at, updated_at
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)
	`, id, req.Name, prefix, hashHex, req.AllowAllModels, string(modelsJSON),
		req.Tokens5hLimit, req.Tokens7dLimit, req.MaxInflight, expArg,
		actor.ID, actor.EffectiveLevel(), enabled, now, now)
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("ai_key_exists", "ai key "+id+" already exists", nil)
		}
		return nil, errx.Internal("create ai key", err)
	}
	created, err := r.GetAiKey(ctx, actor, id)
	if err != nil {
		return nil, err
	}
	return &AiKeySecretResponse{Key: *created, PlaintextKey: plaintext}, nil
}

func (r *Repository) UpdateAiKey(ctx context.Context, actor user.Actor, id string, req AiKeyUpsert) (*AiKey, error) {
	if err := ValidateAiKey(id, &req); err != nil {
		return nil, err
	}
	existing, err := r.GetAiKey(ctx, actor, id)
	if err != nil {
		return nil, err
	}
	modelsJSON, _ := json.Marshal(req.AllowedModels)
	enabled := existing.Enabled
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	var expArg any
	if req.ExpiresAt != nil {
		expArg = r.store.TimeArg(req.ExpiresAt.UTC())
	}
	eff := actor.EffectiveLevel()
	res, err := r.store.Exec(ctx, `
		WITH authorized AS (
			SELECT id FROM ai_keys
			WHERE id = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		UPDATE ai_keys
		SET name = ?, allow_all_models = ?, allowed_models_json = ?,
		    tokens_5h_limit = ?, tokens_7d_limit = ?, max_inflight = ?,
		    expires_at = ?, enabled = ?, version = version + 1, updated_at = ?
		WHERE id IN (SELECT id FROM authorized)
	`, id, eff, eff, actor.ID, eff,
		req.Name, req.AllowAllModels, string(modelsJSON),
		req.Tokens5hLimit, req.Tokens7dLimit, req.MaxInflight,
		expArg, enabled, r.store.NowArg())
	if err != nil {
		return nil, errx.Internal("update ai key", err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return nil, errx.NotFound("ai_key_not_found", "ai key "+id+" not found")
	}
	return r.GetAiKey(ctx, actor, id)
}

func (r *Repository) RotateAiKey(ctx context.Context, actor user.Actor, id string) (*AiKeySecretResponse, error) {
	plaintext, prefix, hashHex, err := GenerateAiKeyToken()
	if err != nil {
		return nil, errx.Internal("generate rotated ai key", err)
	}
	eff := actor.EffectiveLevel()
	res, err := r.store.Exec(ctx, `
		WITH authorized AS (
			SELECT id FROM ai_keys
			WHERE id = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		UPDATE ai_keys
		SET key_prefix = ?, key_hash = ?, version = version + 1, updated_at = ?
		WHERE id IN (SELECT id FROM authorized)
	`, strings.TrimSpace(id), eff, eff, actor.ID, eff, prefix, hashHex, r.store.NowArg())
	if err != nil {
		return nil, errx.Internal("rotate ai key", err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return nil, errx.NotFound("ai_key_not_found", "ai key "+id+" not found")
	}
	updated, err := r.GetAiKey(ctx, actor, id)
	if err != nil {
		return nil, err
	}
	return &AiKeySecretResponse{Key: *updated, PlaintextKey: plaintext}, nil
}

func (r *Repository) DeleteAiKey(ctx context.Context, actor user.Actor, id string) error {
	eff := actor.EffectiveLevel()
	res, err := r.store.Exec(ctx, `
		WITH authorized AS (
			SELECT id FROM ai_keys
			WHERE id = ?
			  AND (? = 0 OR ? < owner_level OR (owner_id <> '' AND owner_id = ? AND ? <= owner_level))
		)
		DELETE FROM ai_keys WHERE id IN (SELECT id FROM authorized)
	`, strings.TrimSpace(id), eff, eff, actor.ID, eff)
	if err != nil {
		return errx.Internal("delete ai key", err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return errx.NotFound("ai_key_not_found", "ai key "+id+" not found")
	}
	return nil
}

func (r *Repository) RekeyProviderKeys(ctx context.Context) (int, error) {
	list, err := r.ListAllLlmUpstreamsForSync(ctx)
	if err != nil {
		return 0, err
	}
	rekeyed := 0
	for _, u := range list {
		if strings.TrimSpace(u.ProviderAPIKeyEnc) == "" {
			continue
		}
		if secretbox.IsVSealed(u.ProviderAPIKeyEnc) {
			continue
		}
		migrated, err := secretbox.MigrateStringToDP(r.dpSealer, r.secrets, u.ProviderAPIKeyEnc, secretbox.AADLlmUpstream(u.ID))
		if err != nil || migrated == u.ProviderAPIKeyEnc {
			continue
		}
		if _, err := r.store.Exec(ctx, `UPDATE llm_upstreams SET provider_api_key_enc = ?, updated_at = ? WHERE id = ?`,
			migrated, r.store.NowArg(), u.ID); err != nil {
			return rekeyed, errx.Internal("rekey llm upstream", err)
		}
		rekeyed++
	}
	return rekeyed, nil
}

type rowScanner interface {
	Scan(dest ...any) error
}

func scanOneLlmUpstream(row rowScanner) (*LlmUpstream, error) {
	var u LlmUpstream
	var epRaw, modelsRaw json.RawMessage
	if err := row.Scan(
		&u.ID, &u.Transport, &u.TLSEnabled, &u.TLSSNI, &u.TLSInsecureSkipVerify, &u.BasePath,
		db.ScanJSON(&epRaw), db.ScanJSON(&modelsRaw), &u.KVCacheAffinity, &u.MaxInflightPerEndpoint,
		&u.TTFTTimeoutMs, &u.ProviderAPIKeyEnc, &u.OwnerID, &u.OwnerLevel, &u.Enabled, &u.Version,
		db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
	); err != nil {
		return nil, err
	}
	u.Endpoints = []LlmEndpoint{}
	if len(epRaw) > 0 {
		_ = json.Unmarshal(epRaw, &u.Endpoints)
	}
	u.Models = []string{}
	if len(modelsRaw) > 0 {
		_ = json.Unmarshal(modelsRaw, &u.Models)
	}
	u.HasProviderAPIKey = strings.TrimSpace(u.ProviderAPIKeyEnc) != ""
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

func scanOneAiKey(row rowScanner) (*AiKey, error) {
	var k AiKey
	var modelsRaw json.RawMessage
	var expTime *time.Time
	if err := row.Scan(
		&k.ID, &k.Name, &k.KeyPrefix, &k.KeyHash, &k.AllowAllModels, db.ScanJSON(&modelsRaw),
		&k.Tokens5hLimit, &k.Tokens7dLimit, &k.MaxInflight, db.ScanNullTime(&expTime),
		&k.OwnerID, &k.OwnerLevel, &k.Enabled, &k.Version,
		db.ScanTime(&k.CreatedAt), db.ScanTime(&k.UpdatedAt),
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
