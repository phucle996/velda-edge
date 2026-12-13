package db

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/jackc/pgx/v5/stdlib"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db/migrations"
	_ "modernc.org/sqlite"
)

type Dialect string

const (
	DialectSQLite   Dialect = "sqlite"
	DialectPostgres Dialect = "postgres"

	MigrationAdvisoryLockID  int64 = 7_482_101
	ReleaseAdvisoryLockID    int64 = 7_482_102
	AuditPruneAdvisoryLockID int64 = 7_482_103
	ReleaseNotifyChannel           = "velda_release_published"
	AuthNotifyChannel              = "velda_auth_invalidate"
)

type Store struct {
	SQL     *sql.DB
	Pool    *pgxpool.Pool
	Dialect Dialect
	DSN     string
	writeMu sync.Mutex
}

type Tx struct {
	tx      *sql.Tx
	dialect Dialect
}

func Open(ctx context.Context, databaseURL, sqlitePath string) (*Store, error) {
	rawURL := strings.TrimSpace(databaseURL)
	if isPostgresURL(rawURL) {
		return openPostgres(ctx, rawURL)
	}
	if strings.HasPrefix(strings.ToLower(rawURL), "sqlite://") {
		sqlitePath = strings.TrimPrefix(rawURL, "sqlite://")
	} else if rawURL == ":memory:" {
		sqlitePath = ":memory:"
	}
	return openSQLite(ctx, sqlitePath)
}

func isPostgresURL(dsn string) bool {
	lower := strings.ToLower(strings.TrimSpace(dsn))
	return strings.HasPrefix(lower, "postgres://") || strings.HasPrefix(lower, "postgresql://")
}

func openPostgres(ctx context.Context, dsn string) (*Store, error) {
	poolCfg, err := pgxpool.ParseConfig(dsn)
	if err != nil {
		return nil, fmt.Errorf("parse postgres config: %w", err)
	}
	poolCfg.MaxConns = 25
	poolCfg.MinConns = 5
	poolCfg.MaxConnLifetime = 30 * time.Minute
	poolCfg.MaxConnIdleTime = 5 * time.Minute
	poolCfg.HealthCheckPeriod = time.Minute

	pool, err := pgxpool.NewWithConfig(ctx, poolCfg)
	if err != nil {
		return nil, fmt.Errorf("open pgxpool: %w", err)
	}
	if err := pool.Ping(ctx); err != nil {
		pool.Close()
		return nil, fmt.Errorf("ping postgres: %w", err)
	}

	sqlDB := stdlib.OpenDBFromPool(pool)
	s := &Store{SQL: sqlDB, Pool: pool, Dialect: DialectPostgres, DSN: dsn}
	if err := s.Migrate(ctx); err != nil {
		_ = sqlDB.Close()
		pool.Close()
		return nil, err
	}
	return s, nil
}

func openSQLite(ctx context.Context, dbPath string) (*Store, error) {
	dbPath = strings.TrimSpace(dbPath)
	if dbPath == "" {
		dbPath = "./data/velda-cp.db"
	}
	if dbPath != ":memory:" && !strings.HasPrefix(dbPath, "file:") {
		dir := filepath.Dir(dbPath)
		if dir != "" && dir != "." {
			if err := os.MkdirAll(dir, 0o750); err != nil {
				return nil, fmt.Errorf("create sqlite data dir %q: %w", dir, err)
			}
		}
	}

	sqlDB, err := sql.Open("sqlite", dbPath)
	if err != nil {
		return nil, fmt.Errorf("open sqlite %q: %w", dbPath, err)
	}
	// Single connection serializes SQLite writers and keeps in-memory DB state pinned to one pool slot.
	sqlDB.SetMaxOpenConns(1)
	sqlDB.SetMaxIdleConns(1)
	sqlDB.SetConnMaxLifetime(0)

	pragmas := []string{
		"PRAGMA foreign_keys = ON",
		"PRAGMA busy_timeout = 5000",
	}
	if dbPath != ":memory:" {
		pragmas = append(pragmas, "PRAGMA journal_mode = WAL", "PRAGMA synchronous = NORMAL")
	}
	for _, p := range pragmas {
		if _, err := sqlDB.ExecContext(ctx, p); err != nil {
			_ = sqlDB.Close()
			return nil, fmt.Errorf("sqlite pragma %q: %w", p, err)
		}
	}

	s := &Store{SQL: sqlDB, Dialect: DialectSQLite, DSN: dbPath}
	if err := s.Migrate(ctx); err != nil {
		_ = sqlDB.Close()
		return nil, err
	}
	return s, nil
}

func (s *Store) Close() {
	if s == nil {
		return
	}
	if s.SQL != nil {
		_ = s.SQL.Close()
	}
	if s.Pool != nil {
		s.Pool.Close()
	}
}

func (s *Store) Ping(ctx context.Context) error {
	if s == nil {
		return errors.New("store not initialized")
	}
	if s.Pool != nil {
		return s.Pool.Ping(ctx)
	}
	if s.SQL == nil {
		return errors.New("database not initialized")
	}
	return s.SQL.PingContext(ctx)
}

func (s *Store) IsPostgres() bool {
	return s != nil && s.Dialect == DialectPostgres
}

func (s *Store) TimeArg(t time.Time) any {
	u := t.UTC()
	if s.IsPostgres() {
		return u
	}
	return u.Format("2006-01-02T15:04:05.000000000Z")
}

func (s *Store) NowArg() any {
	return s.TimeArg(time.Now())
}

func (s *Store) Rebind(query string) string {
	return rebind(s.Dialect, query)
}

func (s *Store) Exec(ctx context.Context, query string, args ...any) (sql.Result, error) {
	return s.SQL.ExecContext(ctx, rebind(s.Dialect, query), args...)
}

func (s *Store) Query(ctx context.Context, query string, args ...any) (*sql.Rows, error) {
	return s.SQL.QueryContext(ctx, rebind(s.Dialect, query), args...)
}

func (s *Store) QueryRow(ctx context.Context, query string, args ...any) *sql.Row {
	return s.SQL.QueryRowContext(ctx, rebind(s.Dialect, query), args...)
}

func (s *Store) Begin(ctx context.Context) (*Tx, error) {
	tx, err := s.SQL.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	return &Tx{tx: tx, dialect: s.Dialect}, nil
}

func (t *Tx) Exec(ctx context.Context, query string, args ...any) (sql.Result, error) {
	return t.tx.ExecContext(ctx, rebind(t.dialect, query), args...)
}

func (t *Tx) Query(ctx context.Context, query string, args ...any) (*sql.Rows, error) {
	return t.tx.QueryContext(ctx, rebind(t.dialect, query), args...)
}

func (t *Tx) QueryRow(ctx context.Context, query string, args ...any) *sql.Row {
	return t.tx.QueryRowContext(ctx, rebind(t.dialect, query), args...)
}

func (t *Tx) Commit() error   { return t.tx.Commit() }
func (t *Tx) Rollback() error { return t.tx.Rollback() }

func (s *Store) WithReleaseLock(ctx context.Context, fn func(tx *Tx) error) error {
	if !s.IsPostgres() {
		s.writeMu.Lock()
		defer s.writeMu.Unlock()
	}
	tx, err := s.Begin(ctx)
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()

	if s.IsPostgres() {
		if _, err := tx.Exec(ctx, "SELECT pg_advisory_xact_lock(?)", ReleaseAdvisoryLockID); err != nil {
			return err
		}
	}
	if err := fn(tx); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) NotifyRelease(ctx context.Context, tx *Tx, revision uint64) error {
	if !s.IsPostgres() {
		return nil
	}
	_, err := tx.Exec(ctx, "SELECT pg_notify(?, ?)", ReleaseNotifyChannel, strconv.FormatUint(revision, 10))
	return err
}

func (s *Store) Migrate(ctx context.Context) error {
	var migFS fs.FS
	var subdir string
	if s.IsPostgres() {
		migFS = migrations.PostgresFS
		subdir = "postgres"
	} else {
		migFS = migrations.SQLiteFS
		subdir = "sqlite"
	}

	if s.IsPostgres() {
		conn, err := s.Pool.Acquire(ctx)
		if err != nil {
			return fmt.Errorf("acquire migration conn: %w", err)
		}
		defer conn.Release()
		if _, err := conn.Exec(ctx, "SELECT pg_advisory_lock($1)", MigrationAdvisoryLockID); err != nil {
			return fmt.Errorf("acquire migration advisory lock: %w", err)
		}
		defer func() {
			_, _ = conn.Exec(context.Background(), "SELECT pg_advisory_unlock($1)", MigrationAdvisoryLockID)
		}()
	}

	if _, err := s.Exec(ctx, `
		CREATE TABLE IF NOT EXISTS schema_migrations (
			version    TEXT PRIMARY KEY,
			applied_at TEXT NOT NULL
		)
	`); err != nil {
		return fmt.Errorf("ensure schema_migrations: %w", err)
	}

	entries, err := fs.ReadDir(migFS, subdir)
	if err != nil {
		return fmt.Errorf("read migrations: %w", err)
	}
	sort.Slice(entries, func(i, j int) bool { return entries[i].Name() < entries[j].Name() })

	for _, entry := range entries {
		if entry.IsDir() || !strings.HasSuffix(entry.Name(), ".sql") {
			continue
		}
		version := entry.Name()
		var exists int
		err := s.QueryRow(ctx, "SELECT 1 FROM schema_migrations WHERE version = ?", version).Scan(&exists)
		if err == nil {
			continue
		}
		if !errors.Is(err, sql.ErrNoRows) {
			return fmt.Errorf("check migration %s: %w", version, err)
		}

		sqlBytes, err := fs.ReadFile(migFS, subdir+"/"+version)
		if err != nil {
			return fmt.Errorf("read migration %s: %w", version, err)
		}

		tx, err := s.Begin(ctx)
		if err != nil {
			return fmt.Errorf("begin migration %s: %w", version, err)
		}
		if _, err := tx.tx.ExecContext(ctx, string(sqlBytes)); err != nil {
			_ = tx.Rollback()
			return fmt.Errorf("apply migration %s: %w", version, err)
		}
		if _, err := tx.Exec(ctx, "INSERT INTO schema_migrations (version, applied_at) VALUES (?, ?)", version, time.Now().UTC().Format(time.RFC3339Nano)); err != nil {
			_ = tx.Rollback()
			return fmt.Errorf("record migration %s: %w", version, err)
		}
		if err := tx.Commit(); err != nil {
			return fmt.Errorf("commit migration %s: %w", version, err)
		}
	}
	return nil
}

func IsUniqueViolation(err error) bool {
	if err == nil {
		return false
	}
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "23505" {
		return true
	}
	msg := err.Error()
	return strings.Contains(msg, "UNIQUE constraint failed") ||
		strings.Contains(msg, "PRIMARY KEY constraint failed") ||
		strings.Contains(msg, "duplicate key value")
}

func MatchIn(col string, vals []string) (string, []any) {
	if len(vals) == 0 {
		return "1 = 0", nil
	}
	if len(vals) == 1 {
		return col + " = ?", []any{vals[0]}
	}
	qs := make([]string, len(vals))
	args := make([]any, len(vals))
	for i, v := range vals {
		qs[i] = "?"
		args[i] = v
	}
	return col + " IN (" + strings.Join(qs, ",") + ")", args
}

func rebind(dialect Dialect, query string) string {
	if dialect != DialectPostgres || !strings.ContainsRune(query, '?') {
		return query
	}
	var b strings.Builder
	b.Grow(len(query) + 16)
	inSingleQuote := false
	idx := 1
	for i := 0; i < len(query); i++ {
		ch := query[i]
		if ch == '\'' {
			inSingleQuote = !inSingleQuote
			b.WriteByte(ch)
			continue
		}
		if ch == '?' && !inSingleQuote {
			b.WriteByte('$')
			b.WriteString(strconv.Itoa(idx))
			idx++
			continue
		}
		b.WriteByte(ch)
	}
	return b.String()
}

type jsonScanner struct {
	dst *json.RawMessage
}

func ScanJSON(dst *json.RawMessage) sql.Scanner {
	return jsonScanner{dst: dst}
}

func (s jsonScanner) Scan(src any) error {
	if src == nil {
		*s.dst = nil
		return nil
	}
	switch v := src.(type) {
	case []byte:
		cp := make([]byte, len(v))
		copy(cp, v)
		*s.dst = cp
		return nil
	case string:
		*s.dst = json.RawMessage(v)
		return nil
	default:
		return fmt.Errorf("cannot scan %T into json.RawMessage", src)
	}
}

type timeScanner struct {
	dst *time.Time
}

func ScanTime(dst *time.Time) sql.Scanner {
	return timeScanner{dst: dst}
}

func (s timeScanner) Scan(src any) error {
	t, err := parseTimestamp(src)
	if err != nil {
		return err
	}
	*s.dst = t
	return nil
}

type nullTimeScanner struct {
	dst **time.Time
}

func ScanNullTime(dst **time.Time) sql.Scanner {
	return nullTimeScanner{dst: dst}
}

func (s nullTimeScanner) Scan(src any) error {
	if src == nil {
		*s.dst = nil
		return nil
	}
	t, err := parseTimestamp(src)
	if err != nil {
		return err
	}
	*s.dst = &t
	return nil
}

func parseTimestamp(src any) (time.Time, error) {
	switch v := src.(type) {
	case nil:
		return time.Time{}, nil
	case time.Time:
		return v.UTC(), nil
	case []byte:
		return parseTimeString(string(v))
	case string:
		return parseTimeString(v)
	default:
		return time.Time{}, fmt.Errorf("cannot scan %T into time.Time", src)
	}
}

func parseTimeString(s string) (time.Time, error) {
	s = strings.TrimSpace(s)
	if s == "" {
		return time.Time{}, nil
	}
	layouts := []string{
		time.RFC3339Nano,
		time.RFC3339,
		"2006-01-02 15:04:05.999999999-07:00",
		"2006-01-02 15:04:05.999999999Z07:00",
		"2006-01-02 15:04:05.999999999",
		"2006-01-02 15:04:05",
	}
	for _, layout := range layouts {
		if t, err := time.Parse(layout, s); err == nil {
			return t.UTC(), nil
		}
	}
	return time.Time{}, fmt.Errorf("unsupported timestamp format %q", s)
}
