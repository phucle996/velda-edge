package obs

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"sort"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

const maxRetainedAlertEvents = 500

type AlertRepository struct {
	store   *db.Store
	secrets *secretbox.Box
}

func NewAlertRepository(store *db.Store, secrets *secretbox.Box) *AlertRepository {
	return &AlertRepository{store: store, secrets: secrets}
}

func (r *AlertRepository) SeedBuiltinRules(ctx context.Context) error {
	now := r.store.NowArg()
	for _, rule := range BuiltinAlertRules() {
		_, err := r.store.Exec(ctx, `
			INSERT INTO obs_alert_rules (
				id, name, description, builtin, source, connection_id, query,
				operator, threshold, eval_interval_sec, for_duration_sec, cooldown_sec,
				severity, channel_ids_json, enabled, state, created_at, updated_at
			) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
			ON CONFLICT (id) DO NOTHING
		`,
			rule.ID, rule.Name, rule.Description, rule.Builtin, rule.Source, rule.ConnectionID, rule.Query,
			rule.Operator, rule.Threshold, rule.EvalIntervalSec, rule.ForDurationSec, rule.CooldownSec,
			rule.Severity, "[]", rule.Enabled, AlertStateOK, now, now,
		)
		if err != nil {
			return errx.Internal("seed builtin alert rule "+rule.ID, err)
		}
	}
	return nil
}

func (r *AlertRepository) decodeSecrets(enc string) (map[string]string, error) {
	if strings.TrimSpace(enc) == "" {
		return map[string]string{}, nil
	}
	plain := enc
	if r.secrets != nil && r.secrets.Enabled() {
		opened, err := r.secrets.Open(enc)
		if err != nil {
			return nil, errx.Internal("decrypt alert channel secrets", err)
		}
		plain = opened
	}
	out := map[string]string{}
	if err := json.Unmarshal([]byte(plain), &out); err != nil {
		return nil, errx.Internal("decode alert channel secrets", err)
	}
	return out, nil
}

func (r *AlertRepository) encodeSecrets(m map[string]string) (string, error) {
	clean := map[string]string{}
	for k, v := range m {
		v = strings.TrimSpace(v)
		if v != "" {
			clean[k] = v
		}
	}
	if len(clean) == 0 {
		return "", nil
	}
	raw, err := json.Marshal(clean)
	if err != nil {
		return "", errx.Internal("marshal alert channel secrets", err)
	}
	if r.secrets != nil && r.secrets.Enabled() {
		sealed, err := r.secrets.Seal(string(raw))
		if err != nil {
			return "", errx.Internal("seal alert channel secrets", err)
		}
		return sealed, nil
	}
	return string(raw), nil
}

func (r *AlertRepository) toChannelView(rec alertChannelRecord) (AlertChannelView, error) {
	sec, err := r.decodeSecrets(rec.SecretsEnc)
	if err != nil {
		return AlertChannelView{}, err
	}
	keys := make([]string, 0, len(sec))
	for k, v := range sec {
		if strings.TrimSpace(v) != "" {
			keys = append(keys, k)
		}
	}
	sort.Strings(keys)
	cfg := rec.Config
	if cfg == nil {
		cfg = map[string]any{}
	}
	return AlertChannelView{
		ID:                rec.ID,
		Name:              rec.Name,
		Kind:              rec.Kind,
		Config:            cfg,
		ConfiguredSecrets: keys,
		Enabled:           rec.Enabled,
		CreatedAt:         rec.CreatedAt,
		UpdatedAt:         rec.UpdatedAt,
	}, nil
}

func (r *AlertRepository) ListChannels(ctx context.Context) ([]AlertChannelView, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, name, kind, config_json, secrets_enc, enabled, created_at, updated_at
		FROM obs_alert_channels
		ORDER BY name ASC, id ASC
	`)
	if err != nil {
		return nil, errx.Internal("list obs_alert_channels", err)
	}
	defer func() { _ = rows.Close() }()

	out := []AlertChannelView{}
	for rows.Next() {
		var rec alertChannelRecord
		var cfgRaw json.RawMessage
		if err := rows.Scan(
			&rec.ID, &rec.Name, &rec.Kind, db.ScanJSON(&cfgRaw), &rec.SecretsEnc,
			&rec.Enabled, db.ScanTime(&rec.CreatedAt), db.ScanTime(&rec.UpdatedAt),
		); err != nil {
			return nil, errx.Internal("scan obs_alert_channel", err)
		}
		_ = json.Unmarshal(cfgRaw, &rec.Config)
		view, err := r.toChannelView(rec)
		if err != nil {
			return nil, err
		}
		out = append(out, view)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate obs_alert_channels", err)
	}
	return out, nil
}

func (r *AlertRepository) getChannelRecord(ctx context.Context, id string) (*alertChannelRecord, error) {
	var rec alertChannelRecord
	var cfgRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
		SELECT id, name, kind, config_json, secrets_enc, enabled, created_at, updated_at
		FROM obs_alert_channels WHERE id = ?
	`, id).Scan(
		&rec.ID, &rec.Name, &rec.Kind, db.ScanJSON(&cfgRaw), &rec.SecretsEnc,
		&rec.Enabled, db.ScanTime(&rec.CreatedAt), db.ScanTime(&rec.UpdatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("alert_channel_not_found", "alert channel not found")
	}
	if err != nil {
		return nil, errx.Internal("get obs_alert_channel", err)
	}
	_ = json.Unmarshal(cfgRaw, &rec.Config)
	if rec.Config == nil {
		rec.Config = map[string]any{}
	}
	return &rec, nil
}

func (r *AlertRepository) UpsertChannel(ctx context.Context, in AlertChannelInput, isUpdate bool) (*AlertChannelView, error) {
	existing, err := r.getChannelRecord(ctx, in.ID)
	if err != nil && !isNotFound(err) {
		return nil, err
	}
	if !isUpdate && existing != nil {
		return nil, errx.Conflict("alert_channel_exists", "alert channel ID already exists", nil)
	}
	if isUpdate && existing == nil {
		return nil, errx.NotFound("alert_channel_not_found", "alert channel not found")
	}

	mergedSecrets := map[string]string{}
	if existing != nil {
		prev, err := r.decodeSecrets(existing.SecretsEnc)
		if err != nil {
			return nil, err
		}
		for k, v := range prev {
			mergedSecrets[k] = v
		}
	}
	for k, v := range in.Secrets {
		k = strings.TrimSpace(k)
		v = strings.TrimSpace(v)
		if k == "" || v == "" || v == secretbox.Mask {
			continue
		}
		mergedSecrets[k] = v
	}

	if err := validateChannelSecrets(in.Kind, mergedSecrets); err != nil {
		return nil, err
	}

	encSecrets, err := r.encodeSecrets(mergedSecrets)
	if err != nil {
		return nil, err
	}

	enabled := true
	if in.Enabled != nil {
		enabled = *in.Enabled
	} else if existing != nil {
		enabled = existing.Enabled
	}
	cfg := in.Config
	if cfg == nil {
		cfg = map[string]any{}
	}
	cfgBytes, _ := json.Marshal(cfg)
	now := r.store.NowArg()

	if _, err := r.store.Exec(ctx, `
		INSERT INTO obs_alert_channels (id, name, kind, config_json, secrets_enc, enabled, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (id) DO UPDATE SET
			name = EXCLUDED.name,
			kind = EXCLUDED.kind,
			config_json = EXCLUDED.config_json,
			secrets_enc = EXCLUDED.secrets_enc,
			enabled = EXCLUDED.enabled,
			updated_at = EXCLUDED.updated_at
	`, in.ID, in.Name, in.Kind, string(cfgBytes), encSecrets, enabled, now, now); err != nil {
		return nil, errx.Internal("upsert obs_alert_channel", err)
	}

	saved, err := r.getChannelRecord(ctx, in.ID)
	if err != nil {
		return nil, err
	}
	view, err := r.toChannelView(*saved)
	if err != nil {
		return nil, err
	}
	return &view, nil
}

func (r *AlertRepository) DeleteChannel(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM obs_alert_channels WHERE id = ?`, id)
	if err != nil {
		return errx.Internal("delete obs_alert_channel", err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return errx.NotFound("alert_channel_not_found", "alert channel not found")
	}
	// Remove deleted channel ID from any rules referencing it so stale IDs don't accumulate.
	rules, err := r.ListRules(ctx)
	if err == nil {
		for _, rule := range rules {
			filtered := make([]string, 0, len(rule.ChannelIDs))
			changed := false
			for _, cid := range rule.ChannelIDs {
				if cid == id {
					changed = true
					continue
				}
				filtered = append(filtered, cid)
			}
			if changed {
				b, _ := json.Marshal(filtered)
				_, _ = r.store.Exec(ctx, `UPDATE obs_alert_rules SET channel_ids_json = ?, updated_at = ? WHERE id = ?`,
					string(b), r.store.NowArg(), rule.ID)
			}
		}
	}
	return nil
}

func scanAlertRule(scan func(dest ...any) error) (AlertRule, error) {
	var rule AlertRule
	var chRaw json.RawMessage
	var pendingStr, evalStr, firedStr, silencedStr sql.NullString
	var lastVal sql.NullFloat64
	err := scan(
		&rule.ID, &rule.Name, &rule.Description, &rule.Builtin, &rule.Source, &rule.ConnectionID, &rule.Query,
		&rule.Operator, &rule.Threshold, &rule.EvalIntervalSec, &rule.ForDurationSec, &rule.CooldownSec,
		&rule.Severity, db.ScanJSON(&chRaw), &rule.Enabled, &rule.State,
		&pendingStr, &evalStr, &firedStr, &silencedStr, &lastVal, &rule.LastDetail, &rule.LastError,
		db.ScanTime(&rule.CreatedAt), db.ScanTime(&rule.UpdatedAt),
	)
	if err != nil {
		return rule, err
	}
	_ = json.Unmarshal(chRaw, &rule.ChannelIDs)
	if rule.ChannelIDs == nil {
		rule.ChannelIDs = []string{}
	}
	rule.PendingSince = parseNullTime(pendingStr)
	rule.LastEvalAt = parseNullTime(evalStr)
	rule.LastFiredAt = parseNullTime(firedStr)
	rule.SilencedUntil = parseNullTime(silencedStr)
	if lastVal.Valid {
		v := lastVal.Float64
		rule.LastValue = &v
	}
	return rule, nil
}

func parseNullTime(s sql.NullString) *time.Time {
	if !s.Valid || strings.TrimSpace(s.String) == "" {
		return nil
	}
	for _, layout := range []string{time.RFC3339Nano, time.RFC3339, "2006-01-02 15:04:05.999999999-07:00", "2006-01-02 15:04:05"} {
		if t, err := time.Parse(layout, s.String); err == nil {
			u := t.UTC()
			return &u
		}
	}
	return nil
}

func (r *AlertRepository) nullableTimeArg(t *time.Time) any {
	if t == nil {
		return nil
	}
	return r.store.TimeArg(*t)
}

func (r *AlertRepository) ListRules(ctx context.Context) ([]AlertRule, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, name, description, builtin, source, connection_id, query,
		       operator, threshold, eval_interval_sec, for_duration_sec, cooldown_sec,
		       severity, channel_ids_json, enabled, state,
		       pending_since, last_eval_at, last_fired_at, silenced_until,
		       last_value, last_detail, last_error, created_at, updated_at
		FROM obs_alert_rules
		ORDER BY
			CASE state WHEN 'firing' THEN 0 WHEN 'pending' THEN 1 ELSE 2 END,
			CASE severity WHEN 'critical' THEN 0 WHEN 'warning' THEN 1 ELSE 2 END,
			builtin DESC,
			id ASC
	`)
	if err != nil {
		return nil, errx.Internal("list obs_alert_rules", err)
	}
	defer func() { _ = rows.Close() }()

	out := []AlertRule{}
	for rows.Next() {
		rule, err := scanAlertRule(rows.Scan)
		if err != nil {
			return nil, errx.Internal("scan obs_alert_rule", err)
		}
		out = append(out, rule)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate obs_alert_rules", err)
	}
	return out, nil
}

func (r *AlertRepository) GetRule(ctx context.Context, id string) (*AlertRule, error) {
	row := r.store.QueryRow(ctx, `
		SELECT id, name, description, builtin, source, connection_id, query,
		       operator, threshold, eval_interval_sec, for_duration_sec, cooldown_sec,
		       severity, channel_ids_json, enabled, state,
		       pending_since, last_eval_at, last_fired_at, silenced_until,
		       last_value, last_detail, last_error, created_at, updated_at
		FROM obs_alert_rules WHERE id = ?
	`, id)
	rule, err := scanAlertRule(row.Scan)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("alert_rule_not_found", "alert rule not found")
	}
	if err != nil {
		return nil, errx.Internal("get obs_alert_rule", err)
	}
	return &rule, nil
}

func (r *AlertRepository) UpsertRule(ctx context.Context, in AlertRuleInput, isUpdate bool) (*AlertRule, error) {
	existing, err := r.GetRule(ctx, in.ID)
	if err != nil && !isNotFound(err) {
		return nil, err
	}
	if !isUpdate && existing != nil {
		return nil, errx.Conflict("alert_rule_exists", "alert rule ID already exists", nil)
	}
	if isUpdate && existing == nil {
		return nil, errx.NotFound("alert_rule_not_found", "alert rule not found")
	}

	builtin := false
	enabled := true
	if existing != nil {
		builtin = existing.Builtin
		enabled = existing.Enabled
	}
	if in.Enabled != nil {
		enabled = *in.Enabled
	}
	chIDs := in.ChannelIDs
	if chIDs == nil {
		chIDs = []string{}
	}
	chBytes, _ := json.Marshal(chIDs)
	now := r.store.NowArg()

	if _, err := r.store.Exec(ctx, `
		INSERT INTO obs_alert_rules (
			id, name, description, builtin, source, connection_id, query,
			operator, threshold, eval_interval_sec, for_duration_sec, cooldown_sec,
			severity, channel_ids_json, enabled, state, created_at, updated_at
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (id) DO UPDATE SET
			name = EXCLUDED.name,
			description = EXCLUDED.description,
			source = EXCLUDED.source,
			connection_id = EXCLUDED.connection_id,
			query = EXCLUDED.query,
			operator = EXCLUDED.operator,
			threshold = EXCLUDED.threshold,
			eval_interval_sec = EXCLUDED.eval_interval_sec,
			for_duration_sec = EXCLUDED.for_duration_sec,
			cooldown_sec = EXCLUDED.cooldown_sec,
			severity = EXCLUDED.severity,
			channel_ids_json = EXCLUDED.channel_ids_json,
			enabled = EXCLUDED.enabled,
			updated_at = EXCLUDED.updated_at
	`,
		in.ID, in.Name, in.Description, builtin, in.Source, in.ConnectionID, in.Query,
		in.Operator, in.Threshold, in.EvalIntervalSec, in.ForDurationSec, in.CooldownSec,
		in.Severity, string(chBytes), enabled, AlertStateOK, now, now,
	); err != nil {
		return nil, errx.Internal("upsert obs_alert_rule", err)
	}
	return r.GetRule(ctx, in.ID)
}

func (r *AlertRepository) DeleteRule(ctx context.Context, id string) error {
	existing, err := r.GetRule(ctx, id)
	if err != nil {
		return err
	}
	if existing.Builtin {
		return errx.Validation("builtin_rule_protected", "built-in alert rules cannot be deleted; disable them instead")
	}
	if _, err := r.store.Exec(ctx, `DELETE FROM obs_alert_rules WHERE id = ?`, id); err != nil {
		return errx.Internal("delete obs_alert_rule", err)
	}
	return nil
}

func (r *AlertRepository) SetRuleSilence(ctx context.Context, id string, until *time.Time) (*AlertRule, error) {
	if _, err := r.GetRule(ctx, id); err != nil {
		return nil, err
	}
	if _, err := r.store.Exec(ctx, `UPDATE obs_alert_rules SET silenced_until = ?, updated_at = ? WHERE id = ?`,
		r.nullableTimeArg(until), r.store.NowArg(), id); err != nil {
		return nil, errx.Internal("update rule silence", err)
	}
	return r.GetRule(ctx, id)
}

func (r *AlertRepository) UpdateRuleEvalState(
	ctx context.Context,
	id, state string,
	pendingSince, lastEvalAt, lastFiredAt *time.Time,
	lastValue *float64,
	lastDetail, lastError string,
) error {
	var valArg any
	if lastValue != nil {
		valArg = *lastValue
	}
	_, err := r.store.Exec(ctx, `
		UPDATE obs_alert_rules
		SET state = ?, pending_since = ?, last_eval_at = ?, last_fired_at = ?,
		    last_value = ?, last_detail = ?, last_error = ?
		WHERE id = ?
	`, state, r.nullableTimeArg(pendingSince), r.nullableTimeArg(lastEvalAt), r.nullableTimeArg(lastFiredAt),
		valArg, lastDetail, lastError, id)
	if err != nil {
		return errx.Internal("update alert rule eval state", err)
	}
	return nil
}

func (r *AlertRepository) RecordEvent(ctx context.Context, ev AlertEvent) (AlertEvent, error) {
	delBytes, _ := json.Marshal(ev.Deliveries)
	if len(delBytes) == 0 {
		delBytes = []byte("[]")
	}
	var valArg any
	if ev.Value != nil {
		valArg = *ev.Value
	}
	now := time.Now().UTC()
	ev.CreatedAt = now
	var insertedID int64
	err := r.store.QueryRow(ctx, `
		INSERT INTO obs_alert_events (rule_id, rule_name, severity, event_type, value, summary, deliveries_json, created_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?)
		RETURNING id
	`, ev.RuleID, ev.RuleName, ev.Severity, ev.EventType, valArg, ev.Summary, string(delBytes), r.store.TimeArg(now)).Scan(&insertedID)
	if err != nil {
		return ev, errx.Internal("insert obs_alert_event", err)
	}
	ev.ID = insertedID

	_, _ = r.store.Exec(ctx, `
		DELETE FROM obs_alert_events
		WHERE id NOT IN (
			SELECT id FROM obs_alert_events ORDER BY id DESC LIMIT ?
		)
	`, maxRetainedAlertEvents)
	return ev, nil
}

func (r *AlertRepository) ListEvents(ctx context.Context, ruleID string, limit int) ([]AlertEvent, error) {
	if limit <= 0 || limit > 200 {
		limit = 50
	}
	var rows *sql.Rows
	var err error
	if strings.TrimSpace(ruleID) != "" {
		rows, err = r.store.Query(ctx, `
			SELECT id, rule_id, rule_name, severity, event_type, value, summary, deliveries_json, created_at
			FROM obs_alert_events
			WHERE rule_id = ?
			ORDER BY id DESC
			LIMIT ?
		`, ruleID, limit)
	} else {
		rows, err = r.store.Query(ctx, `
			SELECT id, rule_id, rule_name, severity, event_type, value, summary, deliveries_json, created_at
			FROM obs_alert_events
			ORDER BY id DESC
			LIMIT ?
		`, limit)
	}
	if err != nil {
		return nil, errx.Internal("list obs_alert_events", err)
	}
	defer func() { _ = rows.Close() }()

	out := []AlertEvent{}
	for rows.Next() {
		var ev AlertEvent
		var val sql.NullFloat64
		var delRaw json.RawMessage
		if err := rows.Scan(
			&ev.ID, &ev.RuleID, &ev.RuleName, &ev.Severity, &ev.EventType,
			&val, &ev.Summary, db.ScanJSON(&delRaw), db.ScanTime(&ev.CreatedAt),
		); err != nil {
			return nil, errx.Internal("scan obs_alert_event", err)
		}
		if val.Valid {
			v := val.Float64
			ev.Value = &v
		}
		_ = json.Unmarshal(delRaw, &ev.Deliveries)
		if ev.Deliveries == nil {
			ev.Deliveries = []DeliveryResult{}
		}
		out = append(out, ev)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate obs_alert_events", err)
	}
	return out, nil
}

func isNotFound(err error) bool {
	var appErr *errx.APIError
	return errors.As(err, &appErr) && appErr.Kind == errx.KindNotFound
}
