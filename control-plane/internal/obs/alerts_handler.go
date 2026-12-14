package obs

import (
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

func (h *Handler) GetAlertSummary(c *gin.Context) {
	rules, err := h.svc.alerts.ListRules(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	channels, err := h.svc.alerts.ListChannels(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	now := time.Now().UTC()
	sum := AlertSummary{
		TotalRules:   len(rules),
		ChannelCount: len(channels),
	}
	for _, r := range rules {
		if r.Enabled {
			sum.EnabledRules++
		}
		if r.SilencedUntil != nil && r.SilencedUntil.After(now) {
			sum.SilencedRules++
		}
		switch r.State {
		case AlertStateFiring:
			sum.FiringRules++
		case AlertStatePending:
			sum.PendingRules++
		}
	}
	c.JSON(http.StatusOK, sum)
}

func (h *Handler) ListAlertChannels(c *gin.Context) {
	items, err := h.svc.alerts.ListChannels(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateAlertChannel(c *gin.Context) {
	var req AlertChannelInput
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	if err := normalizeChannelInput(&req); err != nil {
		errx.Write(c, err)
		return
	}
	saved, err := h.svc.alerts.UpsertChannel(c.Request.Context(), req, false)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, saved)
}

func (h *Handler) UpdateAlertChannel(c *gin.Context) {
	var req AlertChannelInput
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = c.Param("id")
	if err := normalizeChannelInput(&req); err != nil {
		errx.Write(c, err)
		return
	}
	saved, err := h.svc.alerts.UpsertChannel(c.Request.Context(), req, true)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, saved)
}

func (h *Handler) DeleteAlertChannel(c *gin.Context) {
	if err := h.svc.alerts.DeleteChannel(c.Request.Context(), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) TestAlertChannel(c *gin.Context) {
	res, err := h.svc.TestAlertChannel(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}

func (h *Handler) ListAlertRules(c *gin.Context) {
	items, err := h.svc.alerts.ListRules(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateAlertRule(c *gin.Context) {
	var req AlertRuleInput
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	if err := normalizeRuleInput(&req); err != nil {
		errx.Write(c, err)
		return
	}
	saved, err := h.svc.alerts.UpsertRule(c.Request.Context(), req, false)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, saved)
}

func (h *Handler) UpdateAlertRule(c *gin.Context) {
	var req AlertRuleInput
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.ID = c.Param("id")
	if err := normalizeRuleInput(&req); err != nil {
		errx.Write(c, err)
		return
	}
	saved, err := h.svc.alerts.UpsertRule(c.Request.Context(), req, true)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, saved)
}

func (h *Handler) DeleteAlertRule(c *gin.Context) {
	if err := h.svc.alerts.DeleteRule(c.Request.Context(), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) EvaluateAlertRule(c *gin.Context) {
	updated, err := h.svc.EvaluateRuleNow(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, updated)
}

func (h *Handler) SilenceAlertRule(c *gin.Context) {
	var req struct {
		DurationMinutes int `json:"duration_minutes"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	var until *time.Time
	if req.DurationMinutes > 0 {
		if req.DurationMinutes > 10080 {
			errx.Write(c, errx.Validation("invalid_duration", "silence duration cannot exceed 7 days (10080 minutes)"))
			return
		}
		t := time.Now().UTC().Add(time.Duration(req.DurationMinutes) * time.Minute)
		until = &t
	}
	updated, err := h.svc.alerts.SetRuleSilence(c.Request.Context(), c.Param("id"), until)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, updated)
}

func (h *Handler) ListAlertEvents(c *gin.Context) {
	limit := 50
	if raw := strings.TrimSpace(c.Query("limit")); raw != "" {
		if n, err := strconv.Atoi(raw); err == nil && n > 0 && n <= 200 {
			limit = n
		}
	}
	items, err := h.svc.alerts.ListEvents(c.Request.Context(), c.Query("rule_id"), limit)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func normalizeChannelInput(req *AlertChannelInput) error {
	req.ID = strings.ToLower(strings.TrimSpace(req.ID))
	req.Name = strings.TrimSpace(req.Name)
	req.Kind = strings.ToLower(strings.TrimSpace(req.Kind))
	if err := errx.ValidateSlugID(req.ID); err != nil {
		return err
	}
	if req.Name == "" || len(req.Name) > 100 {
		return errx.Validation("invalid_name", "channel name must be 1..100 characters")
	}
	switch req.Kind {
	case AlertChannelSlack, AlertChannelDiscord, AlertChannelWebhook:
	case AlertChannelTelegram:
		chatID, _ := req.Config["chat_id"].(string)
		if strings.TrimSpace(chatID) == "" {
			return errx.Validation("missing_chat_id", "config.chat_id is required for Telegram channels")
		}
	default:
		return errx.Validation("invalid_kind", "channel kind must be slack, discord, telegram, or webhook")
	}
	return nil
}

func normalizeRuleInput(req *AlertRuleInput) error {
	req.ID = strings.ToLower(strings.TrimSpace(req.ID))
	req.Name = strings.TrimSpace(req.Name)
	req.Description = strings.TrimSpace(req.Description)
	req.Source = strings.ToLower(strings.TrimSpace(req.Source))
	req.ConnectionID = strings.TrimSpace(req.ConnectionID)
	req.Query = strings.TrimSpace(req.Query)
	req.Operator = strings.ToLower(strings.TrimSpace(req.Operator))
	req.Severity = strings.ToLower(strings.TrimSpace(req.Severity))

	if err := errx.ValidateSlugID(req.ID); err != nil {
		return err
	}
	if req.Name == "" || len(req.Name) > 120 {
		return errx.Validation("invalid_name", "rule name must be 1..120 characters")
	}
	switch req.Source {
	case AlertSourceMetrics, AlertSourceLogs:
		if req.Query == "" {
			return errx.Validation("missing_query", "query is required for metrics and logs alert rules")
		}
	case AlertSourceTLSCert:
		req.Query = ""
		req.ConnectionID = ""
	default:
		return errx.Validation("invalid_source", "source must be metrics, logs, or tls_cert")
	}
	switch req.Operator {
	case "gt", "gte", "lt", "lte", "eq":
	default:
		return errx.Validation("invalid_operator", "operator must be gt, gte, lt, lte, or eq")
	}
	switch req.Severity {
	case "critical", "warning", "info":
	default:
		return errx.Validation("invalid_severity", "severity must be critical, warning, or info")
	}
	if req.EvalIntervalSec <= 0 {
		req.EvalIntervalSec = 60
	}
	if req.EvalIntervalSec < 30 || req.EvalIntervalSec > 86400 {
		return errx.Validation("invalid_interval", "eval_interval_sec must be between 30 and 86400")
	}
	if req.ForDurationSec < 0 || req.ForDurationSec > 86400 {
		return errx.Validation("invalid_for_duration", "for_duration_sec must be between 0 and 86400")
	}
	if req.CooldownSec < 0 || req.CooldownSec > 604800 {
		return errx.Validation("invalid_cooldown", "cooldown_sec must be between 0 and 604800")
	}
	cleanCh := make([]string, 0, len(req.ChannelIDs))
	seen := map[string]struct{}{}
	for _, cid := range req.ChannelIDs {
		cid = strings.TrimSpace(cid)
		if cid == "" {
			continue
		}
		if _, dup := seen[cid]; dup {
			continue
		}
		seen[cid] = struct{}{}
		cleanCh = append(cleanCh, cid)
	}
	req.ChannelIDs = cleanCh
	return nil
}
