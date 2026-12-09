package copilot

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

const maxMessagesPerUser = 100

type storedSettings struct {
	Provider    string
	Endpoint    string
	Model       string
	APIKey      string
	Temperature float64
	MaxTokens   int
	Enabled     bool
	UpdatedAt   time.Time
}

type Repository struct {
	store   *db.Store
	secrets *secretbox.Box
}

func NewRepository(store *db.Store, secrets *secretbox.Box) *Repository {
	if secrets == nil {
		secrets = secretbox.New("")
	}
	return &Repository{store: store, secrets: secrets}
}

func (r *Repository) Get(ctx context.Context) (*storedSettings, error) {
	if r == nil || r.store == nil {
		return nil, nil
	}
	var s storedSettings
	err := r.store.QueryRow(ctx, `
		SELECT provider, endpoint, model, api_key, temperature, max_tokens, enabled, updated_at
		FROM copilot_settings
		WHERE id = ?
	`, defaultSettingsID).Scan(
		&s.Provider, &s.Endpoint, &s.Model, &s.APIKey,
		&s.Temperature, &s.MaxTokens, &s.Enabled, db.ScanTime(&s.UpdatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	plainKey, err := r.secrets.Open(s.APIKey)
	if err != nil {
		return nil, err
	}
	s.APIKey = plainKey
	return &s, nil
}

func (r *Repository) Upsert(ctx context.Context, s storedSettings) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()

	var existingSealed string
	_ = tx.QueryRow(ctx, `SELECT api_key FROM copilot_settings WHERE id = ?`, defaultSettingsID).Scan(&existingSealed)
	sealedKey, err := r.secrets.SealString(s.APIKey, existingSealed)
	if err != nil {
		return err
	}
	now := r.store.NowArg()
	if _, err := tx.Exec(ctx, `
		INSERT INTO copilot_settings (id, provider, endpoint, model, api_key, temperature, max_tokens, enabled, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(id) DO UPDATE SET
			provider = excluded.provider,
			endpoint = excluded.endpoint,
			model = excluded.model,
			api_key = excluded.api_key,
			temperature = excluded.temperature,
			max_tokens = excluded.max_tokens,
			enabled = excluded.enabled,
			updated_at = excluded.updated_at
	`, defaultSettingsID, s.Provider, s.Endpoint, s.Model, sealedKey, s.Temperature, s.MaxTokens, s.Enabled, now); err != nil {
		return err
	}
	return tx.Commit()
}

func (r *Repository) ListMessages(ctx context.Context, userID string) ([]StoredMessage, error) {
	if r == nil || r.store == nil || strings.TrimSpace(userID) == "" {
		return []StoredMessage{}, nil
	}
	rows, err := r.store.Query(ctx, `
		SELECT id, role, content, bundle_json, validation_json, repaired, loaded_docs, lookup_rounds, applied, provider, model, created_at
		FROM copilot_messages
		WHERE user_id = ?
		ORDER BY id ASC
	`, userID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := make([]StoredMessage, 0)
	for rows.Next() {
		var m StoredMessage
		var bundleRaw, valRaw, docsRaw string
		if err := rows.Scan(
			&m.ID, &m.Role, &m.Content,
			&bundleRaw, &valRaw, &m.Repaired, &docsRaw, &m.LookupRounds,
			&m.Applied, &m.Provider, &m.Model, db.ScanTime(&m.CreatedAt),
		); err != nil {
			return nil, err
		}
		if bundleRaw != "" {
			m.Bundle = json.RawMessage(bundleRaw)
		}
		if valRaw != "" {
			var v ValidationReport
			if json.Unmarshal([]byte(valRaw), &v) == nil {
				m.Validation = &v
			}
		}
		if docsRaw != "" {
			var docs []string
			if json.Unmarshal([]byte(docsRaw), &docs) == nil {
				m.LoadedDocs = docs
			}
		}
		out = append(out, m)
	}
	return out, rows.Err()
}

func (r *Repository) InsertMessage(ctx context.Context, userID string, m StoredMessage) (int64, error) {
	if r == nil || r.store == nil || strings.TrimSpace(userID) == "" {
		return 0, nil
	}
	bundleRaw := ""
	if len(m.Bundle) > 0 {
		bundleRaw = string(m.Bundle)
	}
	valRaw := ""
	if m.Validation != nil {
		if b, err := json.Marshal(m.Validation); err == nil {
			valRaw = string(b)
		}
	}
	docsRaw := ""
	if len(m.LoadedDocs) > 0 {
		if b, err := json.Marshal(m.LoadedDocs); err == nil {
			docsRaw = string(b)
		}
	}

	var id int64
	err := r.store.QueryRow(ctx, `
		INSERT INTO copilot_messages
			(user_id, role, content, bundle_json, validation_json, repaired, loaded_docs, lookup_rounds, applied, provider, model, created_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		RETURNING id
	`, userID, m.Role, m.Content, bundleRaw, valRaw, m.Repaired, docsRaw, m.LookupRounds, m.Applied, m.Provider, m.Model, r.store.NowArg()).Scan(&id)
	if err != nil {
		return 0, err
	}

	_, _ = r.store.Exec(ctx, `
		DELETE FROM copilot_messages
		WHERE user_id = ?
		  AND id NOT IN (
			SELECT id FROM copilot_messages
			WHERE user_id = ?
			ORDER BY id DESC
			LIMIT ?
		  )
	`, userID, userID, maxMessagesPerUser)

	return id, nil
}

func (r *Repository) MarkApplied(ctx context.Context, userID string, messageID int64) error {
	if r == nil || r.store == nil || strings.TrimSpace(userID) == "" || messageID <= 0 {
		return nil
	}
	_, err := r.store.Exec(ctx, `
		UPDATE copilot_messages
		SET applied = ?
		WHERE id = ? AND user_id = ?
	`, true, messageID, userID)
	return err
}

func (r *Repository) ClearMessages(ctx context.Context, userID string) error {
	if r == nil || r.store == nil || strings.TrimSpace(userID) == "" {
		return nil
	}
	_, err := r.store.Exec(ctx, `DELETE FROM copilot_messages WHERE user_id = ?`, userID)
	return err
}
