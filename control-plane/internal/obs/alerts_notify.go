package obs

import (
	"bytes"
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/netguard"
)

type alertNotification struct {
	RuleID    string    `json:"rule_id"`
	RuleName  string    `json:"rule_name"`
	Severity  string    `json:"severity"`
	EventType string    `json:"event_type"`
	Value     *float64  `json:"value,omitempty"`
	Threshold float64   `json:"threshold"`
	Summary   string    `json:"summary"`
	Timestamp time.Time `json:"timestamp"`
}

func validateChannelSecrets(kind string, secrets map[string]string) error {
	switch kind {
	case AlertChannelSlack, AlertChannelDiscord, AlertChannelWebhook:
		rawURL := strings.TrimSpace(secrets["webhook_url"])
		if rawURL == "" {
			return errx.Validation("missing_webhook_url", "webhook_url is required")
		}
		if err := netguard.ValidateOutboundURL(rawURL, false); err != nil {
			return errx.Validation("invalid_webhook_url", err.Error())
		}
	case AlertChannelTelegram:
		if strings.TrimSpace(secrets["bot_token"]) == "" {
			return errx.Validation("missing_bot_token", "bot_token is required for Telegram channels")
		}
	default:
		return errx.Validation("invalid_channel_kind", "kind must be slack, discord, telegram, or webhook")
	}
	return nil
}

func dispatchNotification(ctx context.Context, ch alertChannelRecord, secrets map[string]string, note alertNotification) DeliveryResult {
	res := DeliveryResult{
		ChannelID:   ch.ID,
		ChannelName: ch.Name,
		Kind:        ch.Kind,
	}

	timeoutSec := 10
	if raw, ok := ch.Config["timeout_sec"].(float64); ok && raw >= 2 && raw <= 30 {
		timeoutSec = int(raw)
	}
	client := netguard.SafeHTTPClient(time.Duration(timeoutSec)*time.Second, nil)

	var targetURL string
	var payload []byte
	var extraHeaders map[string]string

	badge := "FIRING"
	colorHex := "#F2495C"
	colorInt := 0xF2495C
	switch note.EventType {
	case AlertEventResolved:
		badge = "RESOLVED"
		colorHex = "#73BF69"
		colorInt = 0x73BF69
	case AlertEventTest:
		badge = "TEST"
		colorHex = "#3274D9"
		colorInt = 0x3274D9
	}

	title := fmt.Sprintf("[%s][%s] %s", badge, strings.ToUpper(note.Severity), note.RuleName)
	textBody := fmt.Sprintf("%s\n%s\nTime: %s", title, note.Summary, note.Timestamp.UTC().Format(time.RFC3339))

	switch ch.Kind {
	case AlertChannelSlack:
		targetURL = secrets["webhook_url"]
		payload, _ = json.Marshal(map[string]any{
			"text": title,
			"attachments": []map[string]any{{
				"color":  colorHex,
				"title":  title,
				"text":   note.Summary,
				"footer": "Velda Edge Control Plane",
				"ts":     note.Timestamp.Unix(),
			}},
		})
	case AlertChannelDiscord:
		targetURL = secrets["webhook_url"]
		payload, _ = json.Marshal(map[string]any{
			"embeds": []map[string]any{{
				"title":       title,
				"description": note.Summary,
				"color":       colorInt,
				"timestamp":   note.Timestamp.UTC().Format(time.RFC3339),
				"footer":      map[string]string{"text": "Velda Edge Control Plane"},
			}},
		})
	case AlertChannelTelegram:
		token := strings.TrimSpace(secrets["bot_token"])
		chatID, _ := ch.Config["chat_id"].(string)
		chatID = strings.TrimSpace(chatID)
		if token == "" || chatID == "" {
			res.Error = "channel missing bot_token or chat_id"
			return res
		}
		targetURL = fmt.Sprintf("https://api.telegram.org/bot%s/sendMessage", token)
		payload, _ = json.Marshal(map[string]any{
			"chat_id":                  chatID,
			"text":                     textBody,
			"disable_web_page_preview": true,
		})
	case AlertChannelWebhook:
		targetURL = secrets["webhook_url"]
		payload, _ = json.Marshal(note)
		extraHeaders = map[string]string{}
		if sig := strings.TrimSpace(secrets["signing_secret"]); sig != "" {
			mac := hmac.New(sha256.New, []byte(sig))
			_, _ = mac.Write(payload)
			extraHeaders["X-Velda-Signature"] = "sha256=" + hex.EncodeToString(mac.Sum(nil))
		}
		if auth := strings.TrimSpace(secrets["auth_header"]); auth != "" {
			extraHeaders["Authorization"] = auth
		}
	default:
		res.Error = "unsupported channel kind"
		return res
	}

	if err := netguard.ValidateOutboundURL(targetURL, false); err != nil {
		res.Error = "blocked target URL: " + err.Error()
		return res
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, targetURL, bytes.NewReader(payload))
	if err != nil {
		res.Error = "failed to build outbound request"
		return res
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("User-Agent", "Velda-Edge-Alerts/1.0")
	for k, v := range extraHeaders {
		req.Header.Set(k, v)
	}

	resp, err := client.Do(req)
	if err != nil {
		// Never expose raw URL/token from net/http *url.Error.
		res.Error = sanitizeTransportError(err)
		return res
	}
	defer func() {
		_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 4096))
		_ = resp.Body.Close()
	}()
	res.StatusCode = resp.StatusCode
	if resp.StatusCode >= 200 && resp.StatusCode < 300 {
		res.OK = true
	} else {
		res.Error = fmt.Sprintf("webhook returned HTTP %d", resp.StatusCode)
	}
	return res
}

func sanitizeTransportError(err error) string {
	var uErr *url.Error
	if ok := asURLError(err, &uErr); ok && uErr.Err != nil {
		return "delivery failed: " + uErr.Err.Error()
	}
	return "delivery failed"
}

func asURLError(err error, target **url.Error) bool {
	if u, ok := err.(*url.Error); ok {
		*target = u
		return true
	}
	return false
}
