package middleware

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"log"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
)

const (
	RequestIDContextKey = "request_id"
	ActorIDContextKey   = "velda_actor_id"
	ActorNameContextKey = "velda_actor_name"
)

type Set struct {
	Admin gin.HandlerFunc
	Sync  gin.HandlerFunc
	Perm  func(permissions ...string) gin.HandlerFunc
}

type AuditEvent struct {
	RequestID  string
	ActorID    string
	ActorName  string
	Method     string
	Path       string
	StatusCode int
	RemoteIP   string
	DurationMs int64
}

func AccessLog(label string, recordAudit func(ctx context.Context, e AuditEvent)) gin.HandlerFunc {
	return func(c *gin.Context) {
		rid := strings.TrimSpace(c.GetHeader("X-Request-ID"))
		if rid == "" || len(rid) > 128 {
			var buf [8]byte
			_, _ = rand.Read(buf[:])
			rid = hex.EncodeToString(buf[:])
		}
		c.Header("X-Request-ID", rid)
		c.Set(RequestIDContextKey, rid)

		start := time.Now()
		c.Next()
		dur := time.Since(start)

		method := c.Request.Method
		path := c.Request.URL.Path
		status := c.Writer.Status()
		if !(label == "sync" && status == http.StatusNotModified) {
			log.Printf("[%s] %s %s -> %d (%s)", label, method, path, status, dur.Round(time.Microsecond))
		}

		if recordAudit != nil && isAuditableRequest(method, path) {
			recordAudit(context.Background(), AuditEvent{
				RequestID:  rid,
				ActorID:    c.GetString(ActorIDContextKey),
				ActorName:  c.GetString(ActorNameContextKey),
				Method:     method,
				Path:       path,
				StatusCode: status,
				RemoteIP:   c.ClientIP(),
				DurationMs: dur.Milliseconds(),
			})
		}
	}
}

type RouteTimeout struct {
	Prefix  string
	Timeout time.Duration
}

// RequestTimeout attaches a per-request deadline onto c.Request.Context().
// Matching overrides are evaluated up-front so longer routes (e.g. LLM/obs) are not clamped by a shorter default.
func RequestTimeout(defaultTimeout time.Duration, overrides ...RouteTimeout) gin.HandlerFunc {
	return func(c *gin.Context) {
		timeout := defaultTimeout
		path := c.Request.URL.Path
		for _, ov := range overrides {
			if strings.HasPrefix(path, ov.Prefix) && ov.Timeout > 0 {
				timeout = ov.Timeout
				break
			}
		}
		if timeout <= 0 {
			c.Next()
			return
		}
		ctx, cancel := context.WithTimeout(c.Request.Context(), timeout)
		defer cancel()
		c.Request = c.Request.WithContext(ctx)
		c.Next()
	}
}

func isAuditableRequest(method, path string) bool {
	if method != http.MethodPost && method != http.MethodPut && method != http.MethodPatch && method != http.MethodDelete {
		return false
	}
	if method == http.MethodPost {
		switch path {
		case "/api/v1/obs/metrics/query",
			"/api/v1/obs/logs/query",
			"/api/v1/obs/traces/search":
			return false
		}
		if strings.HasPrefix(path, "/api/v1/obs/connections/") && strings.HasSuffix(path, "/test") {
			return false
		}
	}
	return true
}
