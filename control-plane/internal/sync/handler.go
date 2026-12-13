package sync

import (
	"net/http"
	"strconv"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) Snapshot(c *gin.Context) {
	reqHash := strings.TrimSpace(c.GetHeader(HeaderConfigHash))
	if reqHash == "" {
		raw := strings.TrimSpace(c.GetHeader("If-None-Match"))
		raw = strings.TrimPrefix(raw, "W/")
		raw = strings.TrimPrefix(raw, "w/")
		reqHash = strings.Trim(strings.TrimSpace(raw), `"`)
	}

	snap := h.svc.cached.Load()
	if snap == nil {
		if err := h.svc.LoadActiveCache(c.Request.Context()); err != nil {
			h.svc.syncPollsError.Add(1)
			errx.Write(c, err)
			return
		}
		snap = h.svc.cached.Load()
	}
	if snap == nil {
		h.svc.syncPollsNotModified.Add(1)
		c.Status(http.StatusNotModified)
		return
	}

	c.Header("ETag", `"`+snap.ConfigHash+`"`)
	c.Header(HeaderConfigHash, snap.ConfigHash)
	c.Header(HeaderRevision, strconv.FormatUint(snap.Revision, 10))
	c.Header("Vary", "Accept-Encoding")
	c.Header("Cache-Control", "no-store")

	if reqHash != "" && strings.EqualFold(reqHash, snap.ConfigHash) {
		h.svc.syncPollsNotModified.Add(1)
		c.Status(http.StatusNotModified)
		return
	}

	h.svc.syncPollsOK.Add(1)
	ae := strings.ToLower(c.GetHeader("Accept-Encoding"))
	if strings.Contains(ae, "zstd") && len(snap.ZstdPayload) > 0 {
		c.Header("Content-Encoding", "zstd")
		c.Data(http.StatusOK, "application/json", snap.ZstdPayload)
		return
	}
	if strings.Contains(ae, "gzip") && len(snap.GzipPayload) > 0 {
		c.Header("Content-Encoding", "gzip")
		c.Data(http.StatusOK, "application/json", snap.GzipPayload)
		return
	}
	c.Data(http.StatusOK, "application/json", snap.BundleJSON)
}

func (h *Handler) Status(c *gin.Context) {
	ctx := c.Request.Context()
	report, err := h.svc.GetStatus(ctx)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.FilterReleaseForActor(ctx, user.ActorFromContext(c), report.ActiveRelease)
	c.JSON(http.StatusOK, report)
}

func (h *Handler) Metrics(c *gin.Context) {
	c.Data(http.StatusOK, "text/plain; version=0.0.4; charset=utf-8", []byte(h.svc.RenderMetrics(c.Request.Context())))
}

func (h *Handler) Validate(c *gin.Context) {
	compiled, err := h.svc.ValidateDryRun(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{
		"valid":        true,
		"config_hash":  compiled.ConfigHash,
		"content_hash": compiled.ContentHash,
		"summary":      compiled.Summary,
	})
}

func (h *Handler) ListReleases(c *gin.Context) {
	limit := 50
	if raw := strings.TrimSpace(c.Query("limit")); raw != "" {
		if n, err := strconv.Atoi(raw); err == nil && n > 0 && n <= 200 {
			limit = n
		}
	}
	ctx := c.Request.Context()
	items, err := h.svc.ListReleases(ctx, limit)
	if err != nil {
		errx.Write(c, err)
		return
	}
	actor := user.ActorFromContext(c)
	for i := range items {
		h.svc.FilterReleaseForActor(ctx, actor, &items[i])
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) GetRelease(c *gin.Context) {
	rev, err := strconv.ParseUint(c.Param("revision"), 10, 64)
	if err != nil {
		errx.Write(c, errx.Validation("invalid_revision", "revision must be a positive integer"))
		return
	}
	ctx := c.Request.Context()
	rel, err := h.svc.GetRelease(ctx, rev)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.FilterReleaseForActor(ctx, user.ActorFromContext(c), rel)
	c.JSON(http.StatusOK, rel)
}

func (h *Handler) RollbackRelease(c *gin.Context) {
	rev, err := strconv.ParseUint(c.Param("revision"), 10, 64)
	if err != nil {
		errx.Write(c, errx.Validation("invalid_revision", "revision must be a positive integer"))
		return
	}
	ctx := c.Request.Context()
	actor := user.ActorFromContext(c)
	rel, err := h.svc.RollbackToRevision(ctx, rev, actor.Username)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.FilterReleaseForActor(ctx, actor, rel)
	c.JSON(http.StatusCreated, rel)
}
