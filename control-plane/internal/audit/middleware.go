package audit

import (
	"context"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/auth"
)

func Middleware(repo *Repository) gin.HandlerFunc {
	return func(c *gin.Context) {
		start := time.Now()
		c.Next()
		actor := auth.ActorFromContext(c)
		rid, _ := c.Get("request_id")
		ridStr, _ := rid.(string)
		repo.Insert(context.Background(), Entry{
			RequestID:  ridStr,
			ActorID:    actor.ID,
			ActorName:  actor.Username,
			Method:     c.Request.Method,
			Path:       c.Request.URL.Path,
			StatusCode: c.Writer.Status(),
			RemoteIP:   c.ClientIP(),
			DurationMs: time.Since(start).Milliseconds(),
		})
	}
}
