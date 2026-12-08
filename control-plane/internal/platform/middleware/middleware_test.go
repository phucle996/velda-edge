package middleware

import (
	"context"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

func TestWithTimeoutPropagatesContextDeadline(t *testing.T) {
	gin.SetMode(gin.TestMode)
	r := gin.New()
	r.GET("/api/v1/fast", WithTimeout(30*time.Millisecond), func(c *gin.Context) {
		dl, ok := c.Request.Context().Deadline()
		if !ok || time.Until(dl) > 35*time.Millisecond {
			t.Fatalf("expected ~30ms deadline, got ok=%v remaining=%v", ok, time.Until(dl))
		}
		c.JSON(http.StatusOK, gin.H{"ok": true})
	})
	r.GET("/api/v1/slow-db", WithTimeout(25*time.Millisecond), func(c *gin.Context) {
		<-c.Request.Context().Done()
		errx.Write(c, errx.Internal("db query", c.Request.Context().Err()))
	})
	r.GET("/api/v1/copilot/chat", WithTimeout(150*time.Millisecond), func(c *gin.Context) {
		time.Sleep(60 * time.Millisecond)
		if c.Request.Context().Err() != nil {
			t.Fatalf("unexpected context cancellation: %v", c.Request.Context().Err())
		}
		c.JSON(http.StatusOK, gin.H{"reply": "ok"})
	})

	w := httptest.NewRecorder()
	r.ServeHTTP(w, httptest.NewRequest(http.MethodGet, "/api/v1/fast", nil))
	if w.Code != http.StatusOK {
		t.Fatalf("fast route: got %d, want 200", w.Code)
	}

	w = httptest.NewRecorder()
	r.ServeHTTP(w, httptest.NewRequest(http.MethodGet, "/api/v1/slow-db", nil))
	if w.Code != http.StatusGatewayTimeout {
		t.Fatalf("slow-db route: got %d, want 504 (%s)", w.Code, w.Body.String())
	}

	w = httptest.NewRecorder()
	r.ServeHTTP(w, httptest.NewRequest(http.MethodGet, "/api/v1/copilot/chat", nil))
	if w.Code != http.StatusOK {
		t.Fatalf("copilot route: got %d, want 200 (%s)", w.Code, w.Body.String())
	}

	wDirect := httptest.NewRecorder()
	gc, _ := gin.CreateTestContext(wDirect)
	errx.Write(gc, errx.Internal("op", context.DeadlineExceeded))
	if wDirect.Code != http.StatusGatewayTimeout {
		t.Fatalf("direct DeadlineExceeded: got %d, want 504", wDirect.Code)
	}

	var recorded []AuditEvent
	ar := gin.New()
	ar.Use(AccessLog(PlaneConsole, func(_ context.Context, e AuditEvent) {
		recorded = append(recorded, e)
	}))
	ar.POST("/api/v1/auth/refresh", func(c *gin.Context) {
		time.Sleep(150 * time.Microsecond)
		c.Status(http.StatusOK)
	})
	aw := httptest.NewRecorder()
	ar.ServeHTTP(aw, httptest.NewRequest(http.MethodPost, "/api/v1/auth/refresh", nil))
	if len(recorded) != 1 || recorded[0].DurationUs < 100 || recorded[0].DurationMs <= 0 {
		t.Fatalf("expected sub-ms duration recorded, got %+v", recorded)
	}
}
