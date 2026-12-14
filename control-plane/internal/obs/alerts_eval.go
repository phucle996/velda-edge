package obs

import (
	"context"
	"crypto/x509"
	"encoding/json"
	"encoding/pem"
	"fmt"
	"log"
	"math"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

const (
	alertTickInterval   = 30 * time.Second
	alertPGAdvisoryLock = int64(87420911)
)

func (s *Service) StartAlertEvaluator(ctx context.Context) {
	if err := s.alerts.SeedBuiltinRules(ctx); err != nil {
		log.Printf("[ObsAlerts] seed built-in rules failed: %v", err)
	}

	go func() {
		ticker := time.NewTicker(alertTickInterval)
		defer ticker.Stop()

		// Initial pass shortly after boot so TLS expiry rules populate immediately.
		select {
		case <-ctx.Done():
			return
		case <-time.After(5 * time.Second):
			s.evaluateDueRules(ctx)
		}

		for {
			select {
			case <-ctx.Done():
				return
			case <-ticker.C:
				s.evaluateDueRules(ctx)
			}
		}
	}()
}

func (s *Service) evaluateDueRules(ctx context.Context) {
	if s.alerts.store.IsPostgres() {
		var acquired bool
		if err := s.alerts.store.QueryRow(ctx, `SELECT pg_try_advisory_lock(?)`, alertPGAdvisoryLock).Scan(&acquired); err != nil || !acquired {
			return
		}
		defer func() {
			_, _ = s.alerts.store.Exec(context.Background(), `SELECT pg_advisory_unlock(?)`, alertPGAdvisoryLock)
		}()
	}

	rules, err := s.alerts.ListRules(ctx)
	if err != nil {
		return
	}
	now := time.Now().UTC()
	for _, rule := range rules {
		if !rule.Enabled {
			continue
		}
		if rule.LastEvalAt != nil && now.Sub(*rule.LastEvalAt) < time.Duration(rule.EvalIntervalSec)*time.Second {
			continue
		}
		evalCtx, cancel := context.WithTimeout(ctx, 25*time.Second)
		_, _ = s.evaluateSingleRule(evalCtx, rule, now)
		cancel()
	}
}

func (s *Service) EvaluateRuleNow(ctx context.Context, ruleID string) (*AlertRule, error) {
	rule, err := s.alerts.GetRule(ctx, ruleID)
	if err != nil {
		return nil, err
	}
	return s.evaluateSingleRule(ctx, *rule, time.Now().UTC())
}

func (s *Service) evaluateSingleRule(ctx context.Context, rule AlertRule, now time.Time) (*AlertRule, error) {
	val, detail, skipped, evalErr := s.sampleRuleValue(ctx, rule, now)
	if skipped {
		_ = s.alerts.UpdateRuleEvalState(ctx, rule.ID, AlertStateOK, nil, &now, rule.LastFiredAt, nil, detail, "")
		return s.alerts.GetRule(ctx, rule.ID)
	}
	if evalErr != nil {
		_ = s.alerts.UpdateRuleEvalState(ctx, rule.ID, rule.State, rule.PendingSince, &now, rule.LastFiredAt, rule.LastValue, rule.LastDetail, evalErr.Error())
		return s.alerts.GetRule(ctx, rule.ID)
	}

	breached := compareThreshold(val, rule.Operator, rule.Threshold)
	silenced := rule.SilencedUntil != nil && rule.SilencedUntil.After(now)

	nextState := AlertStateOK
	var nextPending *time.Time
	nextFiredAt := rule.LastFiredAt
	var emitEvent string

	if breached {
		if rule.ForDurationSec <= 0 {
			nextState = AlertStateFiring
		} else {
			since := now
			if rule.PendingSince != nil {
				since = *rule.PendingSince
			} else if rule.State == AlertStateFiring {
				since = now.Add(-time.Duration(rule.ForDurationSec) * time.Second)
			}
			nextPending = &since
			if now.Sub(since) >= time.Duration(rule.ForDurationSec)*time.Second {
				nextState = AlertStateFiring
			} else {
				nextState = AlertStatePending
			}
		}

		if nextState == AlertStateFiring && !silenced {
			cooldownOK := rule.LastFiredAt == nil || now.Sub(*rule.LastFiredAt) >= time.Duration(rule.CooldownSec)*time.Second
			if rule.State != AlertStateFiring || cooldownOK {
				emitEvent = AlertEventFiring
				t := now
				nextFiredAt = &t
			}
		}
	} else {
		if rule.State == AlertStateFiring && !silenced {
			emitEvent = AlertEventResolved
		}
	}

	_ = s.alerts.UpdateRuleEvalState(ctx, rule.ID, nextState, nextPending, &now, nextFiredAt, &val, detail, "")

	if emitEvent != "" {
		summary := detail
		if summary == "" {
			summary = fmt.Sprintf("Value %.3f %s threshold %.3f", val, operatorSymbol(rule.Operator), rule.Threshold)
		}
		if emitEvent == AlertEventResolved {
			summary = fmt.Sprintf("Recovered: %s", summary)
		}
		deliveries := s.deliverToChannels(ctx, rule.ChannelIDs, alertNotification{
			RuleID:    rule.ID,
			RuleName:  rule.Name,
			Severity:  rule.Severity,
			EventType: emitEvent,
			Value:     &val,
			Threshold: rule.Threshold,
			Summary:   summary,
			Timestamp: now,
		})
		_, _ = s.alerts.RecordEvent(ctx, AlertEvent{
			RuleID:     rule.ID,
			RuleName:   rule.Name,
			Severity:   rule.Severity,
			EventType:  emitEvent,
			Value:      &val,
			Summary:    summary,
			Deliveries: deliveries,
		})
	}

	return s.alerts.GetRule(ctx, rule.ID)
}

func (s *Service) sampleRuleValue(ctx context.Context, rule AlertRule, now time.Time) (float64, string, bool, error) {
	switch rule.Source {
	case AlertSourceTLSCert:
		return s.sampleTLSCertExpiry(ctx, now)
	case AlertSourceMetrics:
		conn, err := s.resolveAlertConnection(ctx, "metrics", rule.ConnectionID)
		if err != nil {
			return 0, "No enabled Metrics connection configured", true, nil
		}
		val, err := s.queryInstantMetric(ctx, conn, rule.Query)
		if err != nil {
			return 0, "", false, err
		}
		return val, fmt.Sprintf("PromQL value = %.3f (threshold %s %.3f)", val, operatorSymbol(rule.Operator), rule.Threshold), false, nil
	case AlertSourceLogs:
		conn, err := s.resolveAlertConnection(ctx, "logs", rule.ConnectionID)
		if err != nil {
			return 0, "No enabled Logs connection configured", true, nil
		}
		count, err := s.queryLogMatchCount(ctx, conn, rule.Query, now)
		if err != nil {
			return 0, "", false, err
		}
		return float64(count), fmt.Sprintf("Matched %d log entries in last 5m (threshold %s %.0f)", count, operatorSymbol(rule.Operator), rule.Threshold), false, nil
	default:
		return 0, "", false, fmt.Errorf("unsupported alert source %q", rule.Source)
	}
}

func (s *Service) sampleTLSCertExpiry(ctx context.Context, now time.Time) (float64, string, bool, error) {
	rows, err := s.alerts.store.Query(ctx, `SELECT id, cert_pem FROM tls_profiles WHERE enabled = ? ORDER BY id ASC`, true)
	if err != nil {
		return 0, "", false, err
	}
	defer func() { _ = rows.Close() }()

	found := false
	minDays := math.Inf(1)
	minID := ""
	for rows.Next() {
		var id, certPEM string
		if err := rows.Scan(&id, &certPEM); err != nil {
			return 0, "", false, err
		}
		block, _ := pem.Decode([]byte(certPEM))
		if block == nil {
			continue
		}
		cert, err := x509.ParseCertificate(block.Bytes)
		if err != nil {
			continue
		}
		days := cert.NotAfter.Sub(now).Hours() / 24.0
		if !found || days < minDays {
			found = true
			minDays = days
			minID = id
		}
	}
	if err := rows.Err(); err != nil {
		return 0, "", false, err
	}
	if !found {
		return 0, "No published enabled TLS profiles configured", true, nil
	}
	rounded := math.Round(minDays*10) / 10
	return rounded, fmt.Sprintf("TLS profile %q expires in %.1f days", minID, rounded), false, nil
}

func (s *Service) resolveAlertConnection(ctx context.Context, signal, connID string) (*Connection, error) {
	if strings.TrimSpace(connID) != "" {
		conn, err := s.repo.Get(ctx, connID)
		if err != nil {
			return nil, err
		}
		if !conn.Enabled {
			return nil, errx.NotFound("connection_disabled", "observability connection is disabled")
		}
		return conn, nil
	}
	list, err := s.repo.List(ctx, signal)
	if err != nil {
		return nil, err
	}
	for i := range list {
		if list[i].Enabled && list[i].IsDefault {
			return s.repo.Get(ctx, list[i].ID)
		}
	}
	for i := range list {
		if list[i].Enabled {
			return s.repo.Get(ctx, list[i].ID)
		}
	}
	return nil, errx.NotFound("no_connection", "no enabled observability connection")
}

func (s *Service) queryInstantMetric(ctx context.Context, conn *Connection, promql string) (float64, error) {
	cfg := parseSettings(conn.Settings)
	params := url.Values{"query": {promql}}
	endpoint := conn.Endpoint + "/api/v1/query"
	var raw json.RawMessage
	var err error
	if strings.EqualFold(strings.TrimSpace(cfg.HTTPMethod), http.MethodPost) {
		raw, err = proxyRequest(ctx, conn, http.MethodPost, endpoint, "application/x-www-form-urlencoded", []byte(params.Encode()))
	} else {
		raw, err = proxyGET(ctx, conn, endpoint+"?"+params.Encode())
	}
	if err != nil {
		return 0, err
	}

	var parsed struct {
		Status string `json:"status"`
		Data   struct {
			ResultType string          `json:"resultType"`
			Result     json.RawMessage `json:"result"`
		} `json:"data"`
	}
	if err := json.Unmarshal(raw, &parsed); err != nil {
		return 0, fmt.Errorf("invalid PromQL response")
	}
	if parsed.Status != "success" {
		return 0, fmt.Errorf("PromQL query returned status %q", parsed.Status)
	}

	switch parsed.Data.ResultType {
	case "scalar":
		var pair []any
		if err := json.Unmarshal(parsed.Data.Result, &pair); err == nil && len(pair) == 2 {
			if v, ok := parsePromFloat(pair[1]); ok {
				return v, nil
			}
		}
		return 0, nil
	case "vector":
		var vec []struct {
			Value []any `json:"value"`
		}
		if err := json.Unmarshal(parsed.Data.Result, &vec); err != nil {
			return 0, fmt.Errorf("invalid PromQL vector result")
		}
		if len(vec) == 0 {
			return 0, nil
		}
		maxVal := math.Inf(-1)
		valid := false
		for _, item := range vec {
			if len(item.Value) == 2 {
				if v, ok := parsePromFloat(item.Value[1]); ok {
					if !valid || v > maxVal {
						maxVal = v
						valid = true
					}
				}
			}
		}
		if !valid {
			return 0, nil
		}
		return maxVal, nil
	default:
		return 0, fmt.Errorf("unsupported PromQL resultType %q", parsed.Data.ResultType)
	}
}

func parsePromFloat(v any) (float64, bool) {
	switch x := v.(type) {
	case string:
		f, err := strconv.ParseFloat(x, 64)
		if err != nil || math.IsNaN(f) || math.IsInf(f, 0) {
			return 0, false
		}
		return f, true
	case float64:
		if math.IsNaN(x) || math.IsInf(x, 0) {
			return 0, false
		}
		return x, true
	default:
		return 0, false
	}
}

func (s *Service) queryLogMatchCount(ctx context.Context, conn *Connection, query string, now time.Time) (int, error) {
	start := strconv.FormatInt(now.Add(-5*time.Minute).UnixNano(), 10)
	end := strconv.FormatInt(now.UnixNano(), 10)
	raw, err := s.QueryLogs(ctx, conn, query, start, end, 200)
	if err != nil {
		return 0, err
	}
	var parsed struct {
		Data struct {
			Result []struct {
				Values [][]any `json:"values"`
			} `json:"result"`
		} `json:"data"`
		Hits struct {
			Hits []any `json:"hits"`
		} `json:"hits"`
		Rows []any `json:"rows"`
	}
	if err := json.Unmarshal(raw, &parsed); err != nil {
		return 0, fmt.Errorf("invalid logs query response")
	}
	if len(parsed.Data.Result) > 0 {
		total := 0
		for _, stream := range parsed.Data.Result {
			total += len(stream.Values)
		}
		return total, nil
	}
	if len(parsed.Hits.Hits) > 0 {
		return len(parsed.Hits.Hits), nil
	}
	return len(parsed.Rows), nil
}

func (s *Service) deliverToChannels(ctx context.Context, channelIDs []string, note alertNotification) []DeliveryResult {
	results := make([]DeliveryResult, 0, len(channelIDs))
	for _, cid := range channelIDs {
		rec, err := s.alerts.getChannelRecord(ctx, cid)
		if err != nil || !rec.Enabled {
			continue
		}
		sec, err := s.alerts.decodeSecrets(rec.SecretsEnc)
		if err != nil {
			results = append(results, DeliveryResult{
				ChannelID:   rec.ID,
				ChannelName: rec.Name,
				Kind:        rec.Kind,
				OK:          false,
				Error:       "failed to decrypt channel credentials",
			})
			continue
		}
		results = append(results, dispatchNotification(ctx, *rec, sec, note))
	}
	return results
}

func (s *Service) TestAlertChannel(ctx context.Context, channelID string) (DeliveryResult, error) {
	rec, err := s.alerts.getChannelRecord(ctx, channelID)
	if err != nil {
		return DeliveryResult{}, err
	}
	sec, err := s.alerts.decodeSecrets(rec.SecretsEnc)
	if err != nil {
		return DeliveryResult{}, err
	}
	now := time.Now().UTC()
	res := dispatchNotification(ctx, *rec, sec, alertNotification{
		RuleID:    "test-notification",
		RuleName:  "Velda Edge Test Alert",
		Severity:  "info",
		EventType: AlertEventTest,
		Summary:   fmt.Sprintf("Test notification delivered to channel %q (%s).", rec.Name, rec.Kind),
		Timestamp: now,
	})
	_, _ = s.alerts.RecordEvent(ctx, AlertEvent{
		RuleID:     "test-notification",
		RuleName:   "Test: " + rec.Name,
		Severity:   "info",
		EventType:  AlertEventTest,
		Summary:    fmt.Sprintf("Manual test delivery to channel %q", rec.Name),
		Deliveries: []DeliveryResult{res},
	})
	return res, nil
}

func compareThreshold(val float64, op string, threshold float64) bool {
	switch op {
	case "gt":
		return val > threshold
	case "gte":
		return val >= threshold
	case "lt":
		return val < threshold
	case "lte":
		return val <= threshold
	case "eq":
		return val == threshold
	default:
		return false
	}
}

func operatorSymbol(op string) string {
	switch op {
	case "gt":
		return ">"
	case "gte":
		return ">="
	case "lt":
		return "<"
	case "lte":
		return "<="
	case "eq":
		return "=="
	default:
		return op
	}
}
