package audit

import (
	"context"
	"encoding/json"
	"fmt"
	"log"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type Repository struct {
	store    *db.Store
	opts     Options
	encMu    sync.Mutex
	zstdEnc  *zstd.Encoder
	zstdDec  *zstd.Decoder
	ch       chan Entry
	flushCh  chan chan struct{}
	stopCh   chan struct{}
	wg       sync.WaitGroup
	started  atomic.Bool
	closed   atomic.Bool
	dropped  atomic.Uint64
	stopOnce sync.Once
}

func NewRepository(store *db.Store, opts ...Options) *Repository {
	var cfg Options
	if len(opts) > 0 {
		cfg = opts[0]
	}
	cfg = normalizeOptions(cfg)

	enc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault), zstd.WithEncoderConcurrency(1))
	if err != nil {
		panic(fmt.Sprintf("audit zstd encoder: %v", err))
	}
	dec, err := zstd.NewReader(nil, zstd.WithDecoderConcurrency(1))
	if err != nil {
		panic(fmt.Sprintf("audit zstd decoder: %v", err))
	}

	return &Repository{
		store:   store,
		opts:    cfg,
		zstdEnc: enc,
		zstdDec: dec,
		ch:      make(chan Entry, cfg.QueueCapacity),
		flushCh: make(chan chan struct{}),
		stopCh:  make(chan struct{}),
	}
}

func (r *Repository) RetentionDays() int {
	return r.opts.RetentionDays
}

func (r *Repository) DroppedCount() uint64 {
	return r.dropped.Load()
}

func (r *Repository) Start(ctx context.Context) {
	if !r.started.CompareAndSwap(false, true) {
		return
	}
	if migrated, err := r.MigrateLegacy(ctx); err != nil {
		log.Printf("[Audit] legacy migration failed: %v", err)
	} else if migrated > 0 {
		log.Printf("[Audit] migrated %d legacy audit_logs rows into compressed audit_log_batches", migrated)
	}
	if pruned, err := r.PruneExpired(ctx); err != nil {
		log.Printf("[Audit] initial retention prune failed: %v", err)
	} else if pruned > 0 {
		log.Printf("[Audit] pruned %d expired audit batches (>%dd)", pruned, r.opts.RetentionDays)
	}

	r.wg.Add(2)
	go r.runFlusher()
	go r.runPruner()
}

func (r *Repository) Enqueue(e Entry) {
	if r.closed.Load() {
		return
	}
	if e.CreatedAt.IsZero() {
		e.CreatedAt = time.Now().UTC()
	}
	select {
	case r.ch <- e:
	default:
		n := r.dropped.Add(1)
		if n == 1 || n%100 == 0 {
			log.Printf("[Audit] batch queue full (cap=%d), dropped=%d", cap(r.ch), n)
		}
	}
}

func (r *Repository) Flush(ctx context.Context) error {
	if !r.started.Load() || r.closed.Load() {
		return nil
	}
	done := make(chan struct{})
	select {
	case r.flushCh <- done:
	case <-r.stopCh:
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
	select {
	case <-done:
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
}

func (r *Repository) Close() {
	r.stopOnce.Do(func() {
		r.closed.Store(true)
		close(r.stopCh)
		r.wg.Wait()
		_ = r.zstdEnc.Close()
		r.zstdDec.Close()
	})
}

func (r *Repository) Insert(ctx context.Context, e Entry) {
	if e.CreatedAt.IsZero() {
		e.CreatedAt = time.Now().UTC()
	}
	_ = r.InsertBatch(ctx, []Entry{e})
}

func (r *Repository) InsertBatch(ctx context.Context, entries []Entry) error {
	if len(entries) == 0 {
		return nil
	}
	if len(entries) <= r.opts.BatchSize {
		return r.writeEncodedBatch(ctx, nil, entries)
	}
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin audit batch tx", err)
	}
	defer func() { _ = tx.Rollback() }()
	for start := 0; start < len(entries); start += r.opts.BatchSize {
		end := start + r.opts.BatchSize
		if end > len(entries) {
			end = len(entries)
		}
		if err := r.writeEncodedBatch(ctx, tx, entries[start:end]); err != nil {
			return err
		}
	}
	if err := tx.Commit(); err != nil {
		return errx.Internal("commit audit batch tx", err)
	}
	return nil
}

func (r *Repository) runFlusher() {
	defer r.wg.Done()
	buf := make([]Entry, 0, r.opts.BatchSize)
	ticker := time.NewTicker(r.opts.FlushInterval)
	defer ticker.Stop()

	flush := func() {
		if len(buf) == 0 {
			return
		}
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		err := r.writeEncodedBatch(ctx, nil, buf)
		cancel()
		if err != nil {
			log.Printf("[Audit] flush batch (%d events) failed: %v", len(buf), err)
		}
		buf = buf[:0]
	}

	drainAndFlush := func() {
		for {
			select {
			case e := <-r.ch:
				buf = append(buf, e)
				if len(buf) >= r.opts.BatchSize {
					flush()
				}
			default:
				flush()
				return
			}
		}
	}

	for {
		select {
		case e := <-r.ch:
			buf = append(buf, e)
			if len(buf) >= r.opts.BatchSize {
				flush()
			}
		case <-ticker.C:
			flush()
		case done := <-r.flushCh:
			drainAndFlush()
			close(done)
		case <-r.stopCh:
			drainAndFlush()
			return
		}
	}
}

func (r *Repository) runPruner() {
	defer r.wg.Done()
	ticker := time.NewTicker(r.opts.PruneInterval)
	defer ticker.Stop()

	for {
		select {
		case <-ticker.C:
			ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
			pruned, err := r.PruneExpired(ctx)
			cancel()
			if err != nil {
				log.Printf("[Audit] retention prune failed: %v", err)
			} else if pruned > 0 {
				log.Printf("[Audit] pruned %d expired audit batches (>%dd)", pruned, r.opts.RetentionDays)
			}
		case <-r.stopCh:
			return
		}
	}
}

func (r *Repository) writeEncodedBatch(ctx context.Context, tx *db.Tx, entries []Entry) error {
	minTS, maxTS, actors, mask, compressed, err := r.encodeBatch(entries)
	if err != nil {
		return errx.Internal("encode audit batch", err)
	}
	const q = `
		INSERT INTO audit_log_batches (min_ts, max_ts, event_count, actors, methods_mask, codec, payload)
		VALUES (?, ?, ?, ?, ?, ?, ?)
	`
	if tx != nil {
		_, err = tx.Exec(ctx, q, minTS, maxTS, len(entries), actors, mask, codecZstdV1, compressed)
	} else {
		_, err = r.store.Exec(ctx, q, minTS, maxTS, len(entries), actors, mask, codecZstdV1, compressed)
	}
	if err != nil {
		return errx.Internal("insert audit batch", err)
	}
	return nil
}

func (r *Repository) encodeBatch(entries []Entry) (int64, int64, string, int16, []byte, error) {
	wire := make([]wireEntry, len(entries))
	actorSet := make(map[string]struct{}, 4)
	var minTS, maxTS int64
	var mask int16

	for i, e := range entries {
		ts := e.CreatedAt.UTC()
		if ts.IsZero() {
			ts = time.Now().UTC()
		}
		tsMs := ts.UnixMilli()
		if i == 0 || tsMs < minTS {
			minTS = tsMs
		}
		if i == 0 || tsMs > maxTS {
			maxTS = tsMs
		}
		method := strings.ToUpper(strings.TrimSpace(e.Method))
		mask |= methodBit(method)
		if name := strings.ToLower(strings.TrimSpace(e.ActorName)); name != "" {
			actorSet[name] = struct{}{}
		}
		wire[i] = wireEntry{
			T: tsMs,
			R: e.RequestID,
			I: e.ActorID,
			A: e.ActorName,
			M: method,
			P: e.Path,
			S: e.StatusCode,
			C: e.RemoteIP,
			D: e.DurationMs,
			X: e.Detail,
		}
	}

	var actors string
	if len(actorSet) > 0 {
		names := make([]string, 0, len(actorSet))
		for name := range actorSet {
			names = append(names, name)
		}
		sort.Strings(names)
		actors = "|" + strings.Join(names, "|") + "|"
	}

	raw, err := json.Marshal(wire)
	if err != nil {
		return 0, 0, "", 0, nil, err
	}
	r.encMu.Lock()
	compressed := r.zstdEnc.EncodeAll(raw, make([]byte, 0, len(raw)/2))
	r.encMu.Unlock()

	return minTS, maxTS, actors, mask, compressed, nil
}

func (r *Repository) decodeBatch(codec int16, payload []byte) ([]wireEntry, error) {
	if codec != codecZstdV1 {
		return nil, fmt.Errorf("unsupported audit batch codec %d", codec)
	}
	raw, err := r.zstdDec.DecodeAll(payload, nil)
	if err != nil {
		return nil, err
	}
	var wire []wireEntry
	if err := json.Unmarshal(raw, &wire); err != nil {
		return nil, err
	}
	return wire, nil
}

func (r *Repository) List(ctx context.Context, q ListQuery) ([]Entry, int64, error) {
	if q.Limit <= 0 {
		q.Limit = 50
	}
	if q.Limit > 500 {
		q.Limit = 500
	}
	if q.Offset < 0 {
		q.Offset = 0
	}
	since := q.Since.UTC()
	if since.IsZero() {
		since = time.Now().UTC().AddDate(0, 0, -r.opts.RetentionDays)
	}
	sinceMs := since.UnixMilli()

	actorLower := strings.ToLower(strings.TrimSpace(q.Actor))
	actorPattern := "%" + actorLower + "%"
	method := strings.ToUpper(strings.TrimSpace(q.Method))
	var mask int16
	if method != "" {
		mask = methodBit(method)
	}

	rows, err := r.store.Query(ctx, `
		SELECT id, codec, payload
		FROM audit_log_batches
		WHERE max_ts >= ?
		  AND (? = '' OR actors LIKE ?)
		  AND (? = 0 OR (methods_mask & ?) != 0)
		ORDER BY max_ts DESC, id DESC
	`, sinceMs, actorLower, actorPattern, mask, mask)
	if err != nil {
		return nil, 0, errx.Internal("list audit batches", err)
	}
	defer func() { _ = rows.Close() }()

	out := make([]Entry, 0, q.Limit)
	var total int64

	for rows.Next() {
		var batchID int64
		var codec int16
		var payload []byte
		if err := rows.Scan(&batchID, &codec, &payload); err != nil {
			return nil, 0, errx.Internal("scan audit batch", err)
		}
		wire, err := r.decodeBatch(codec, payload)
		if err != nil {
			return nil, 0, errx.Internal("decode audit batch", err)
		}
		for i := len(wire) - 1; i >= 0; i-- {
			w := wire[i]
			if w.T < sinceMs {
				continue
			}
			if method != "" && w.M != method {
				continue
			}
			if actorLower != "" && !strings.Contains(strings.ToLower(w.A), actorLower) {
				continue
			}
			idx := total
			total++
			if idx >= int64(q.Offset) && len(out) < q.Limit {
				out = append(out, Entry{
					ID:         (batchID << 12) | int64(i&0xfff),
					RequestID:  w.R,
					ActorID:    w.I,
					ActorName:  w.A,
					Method:     w.M,
					Path:       w.P,
					StatusCode: w.S,
					RemoteIP:   w.C,
					DurationMs: w.D,
					Detail:     w.X,
					CreatedAt:  time.UnixMilli(w.T).UTC(),
				})
			}
		}
	}
	if err := rows.Err(); err != nil {
		return nil, 0, errx.Internal("iterate audit batches", err)
	}
	return out, total, nil
}

func (r *Repository) PruneExpired(ctx context.Context) (int64, error) {
	cutoffMs := time.Now().UTC().AddDate(0, 0, -r.opts.RetentionDays).UnixMilli()

	if r.store.IsPostgres() {
		conn, err := r.store.SQL.Conn(ctx)
		if err != nil {
			return 0, err
		}
		defer func() { _ = conn.Close() }()
		var locked bool
		if err := conn.QueryRowContext(ctx, "SELECT pg_try_advisory_lock($1)", db.AuditPruneAdvisoryLockID).Scan(&locked); err != nil {
			return 0, err
		}
		if !locked {
			return 0, nil
		}
		defer func() {
			_, _ = conn.ExecContext(context.Background(), "SELECT pg_advisory_unlock($1)", db.AuditPruneAdvisoryLockID)
		}()
	}

	const chunkSize = 500
	var totalDeleted int64
	for range 100 {
		res, err := r.store.Exec(ctx, `
			DELETE FROM audit_log_batches
			WHERE id IN (
				SELECT id FROM audit_log_batches WHERE max_ts < ? LIMIT ?
			)
		`, cutoffMs, chunkSize)
		if err != nil {
			return totalDeleted, err
		}
		n, _ := res.RowsAffected()
		totalDeleted += n
		if n < chunkSize {
			break
		}
	}
	return totalDeleted, nil
}

func (r *Repository) MigrateLegacy(ctx context.Context) (int, error) {
	var exists bool
	var checkQuery string
	if r.store.IsPostgres() {
		checkQuery = `SELECT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_schema = current_schema() AND table_name = 'audit_logs')`
	} else {
		checkQuery = `SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'audit_logs')`
	}
	if err := r.store.QueryRow(ctx, checkQuery).Scan(&exists); err != nil || !exists {
		return 0, err
	}

	rows, err := r.store.Query(ctx, `
		SELECT request_id, actor_id, actor_name, method, path, status_code, remote_ip, duration_ms, detail, created_at
		FROM audit_logs
		ORDER BY created_at ASC, id ASC
	`)
	if err != nil {
		return 0, err
	}
	var legacy []Entry
	for rows.Next() {
		var e Entry
		if err := rows.Scan(&e.RequestID, &e.ActorID, &e.ActorName, &e.Method, &e.Path, &e.StatusCode, &e.RemoteIP, &e.DurationMs, &e.Detail, db.ScanTime(&e.CreatedAt)); err != nil {
			_ = rows.Close()
			return 0, err
		}
		legacy = append(legacy, e)
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return 0, err
	}
	_ = rows.Close()

	tx, err := r.store.Begin(ctx)
	if err != nil {
		return 0, err
	}
	defer func() { _ = tx.Rollback() }()

	for start := 0; start < len(legacy); start += r.opts.BatchSize {
		end := start + r.opts.BatchSize
		if end > len(legacy) {
			end = len(legacy)
		}
		if err := r.writeEncodedBatch(ctx, tx, legacy[start:end]); err != nil {
			return 0, err
		}
	}
	if _, err := tx.Exec(ctx, `DROP TABLE audit_logs`); err != nil {
		return 0, err
	}
	if err := tx.Commit(); err != nil {
		return 0, err
	}
	return len(legacy), nil
}
