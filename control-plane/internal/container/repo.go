package container

import (
	"context"
	"database/sql"
	"errors"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) Put(ctx context.Context, rec ArtifactRecord) error {
	_, err := r.store.Exec(ctx, `
		INSERT INTO plugin_artifacts (
			sha256, wasm_zstd, source_zstd, language, meta_json,
			raw_size_bytes, compressed_size_bytes, created_by
		) VALUES (?, ?, NULL, ?, ?, ?, ?, ?)
		ON CONFLICT (sha256) DO NOTHING
	`, rec.SHA256, rec.WasmZstd, rec.Language, string(rec.Meta),
		rec.RawSizeBytes, rec.CompressedSizeBytes, rec.CreatedBy)
	if err != nil {
		return errx.Internal("store plugin artifact", err)
	}
	return nil
}

func (r *Repository) GetBlob(ctx context.Context, sha256 string) (ArtifactRecord, error) {
	var rec ArtifactRecord
	err := r.store.QueryRow(ctx, `
		SELECT sha256, wasm_zstd, language, meta_json,
		       raw_size_bytes, compressed_size_bytes, created_by, created_at
		FROM plugin_artifacts
		WHERE sha256 = ?
	`, sha256).Scan(
		&rec.SHA256, &rec.WasmZstd, &rec.Language, db.ScanJSON(&rec.Meta),
		&rec.RawSizeBytes, &rec.CompressedSizeBytes, &rec.CreatedBy, db.ScanTime(&rec.CreatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return ArtifactRecord{}, errx.NotFound("plugin_artifact", sha256)
	}
	if err != nil {
		return ArtifactRecord{}, errx.Internal("get plugin artifact", err)
	}
	return rec, nil
}

func (r *Repository) Exists(ctx context.Context, sha256 string) (bool, error) {
	var found int
	err := r.store.QueryRow(ctx, `SELECT 1 FROM plugin_artifacts WHERE sha256 = ?`, sha256).Scan(&found)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, errx.Internal("check plugin artifact", err)
	}
	return true, nil
}

func (r *Repository) List(ctx context.Context, limit int) ([]ArtifactMeta, error) {
	if limit <= 0 || limit > 200 {
		limit = 50
	}
	rows, err := r.store.Query(ctx, `
		SELECT sha256, language, meta_json, raw_size_bytes, compressed_size_bytes,
		       created_by, created_at
		FROM plugin_artifacts
		ORDER BY created_at DESC
		LIMIT ?
	`, limit)
	if err != nil {
		return nil, errx.Internal("list plugin artifacts", err)
	}
	defer func() { _ = rows.Close() }()

	out := []ArtifactMeta{}
	for rows.Next() {
		var m ArtifactMeta
		if err := rows.Scan(
			&m.SHA256, &m.Language, db.ScanJSON(&m.Meta),
			&m.RawSizeBytes, &m.CompressedSizeBytes,
			&m.CreatedBy, db.ScanTime(&m.CreatedAt),
		); err != nil {
			return nil, errx.Internal("scan plugin artifact", err)
		}
		out = append(out, m)
	}
	return out, nil
}

func (r *Repository) Delete(ctx context.Context, sha256 string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM plugin_artifacts WHERE sha256 = ?`, sha256)
	if err != nil {
		return errx.Internal("delete plugin artifact", err)
	}
	if n, err := res.RowsAffected(); err == nil && n == 0 {
		return errx.NotFound("plugin_artifact", sha256)
	}
	return nil
}
