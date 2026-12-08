package sync

import (
	"bytes"
	"encoding/json"
	"net/http"
	"strconv"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/auth"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func canonicalJSON(raw []byte) []byte {
	var v any
	if json.Unmarshal(raw, &v) != nil {
		return raw
	}
	b, err := json.Marshal(v)
	if err != nil {
		return raw
	}
	return b
}

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) SyncHealth(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"status": "ok", "plane": "sync"})
}

func (h *Handler) Snapshot(c *gin.Context) {
	reqHash := strings.TrimSpace(c.GetHeader(HeaderConfigHash))
	if reqHash == "" {
		reqHash = parseIfNoneMatch(c.GetHeader("If-None-Match"))
	}
	var appliedRev uint64
	if rawRev := strings.TrimSpace(c.GetHeader(HeaderRevision)); rawRev != "" {
		if parsed, err := strconv.ParseUint(rawRev, 10, 64); err == nil {
			appliedRev = parsed
		}
	}
	h.svc.RecordNodePoll(c.Request.Context(), c.GetHeader(HeaderNodeID), c.ClientIP(), appliedRev, reqHash, c.GetHeader(HeaderSyncError))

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
	active, err := h.svc.GetActiveRelease(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	hasUnpublished := false
	var validationErr string
	draft, derr := h.svc.ReadWorkingDraft(c.Request.Context())
	if derr == nil {
		rev := uint64(1)
		if active != nil {
			rev = active.Revision
		}
		compiled, cerr := Compile(draft, rev)
		if cerr != nil {
			validationErr = cerr.Error()
			hasUnpublished = true
		} else if active == nil {
			hasUnpublished = len(draft.Listeners)+len(draft.Upstreams)+len(draft.Routes)+len(draft.Plugins)+len(draft.TLS)+len(draft.ETPs) > 0
		} else {
			compiledRedacted := secretbox.RedactJSON(compiled.DomainsJSON, secretbox.AllConfigSecretKeys())
			hasUnpublished = !bytes.Equal(canonicalJSON(compiledRedacted), canonicalJSON(active.DomainsJSON))
		}
	}
	_, fleet := h.svc.ListNodes(c.Request.Context())
	c.JSON(http.StatusOK, gin.H{
		"active_release":          active,
		"has_unpublished_changes": hasUnpublished,
		"draft_validation_error":  validationErr,
		"fleet":                   fleet,
	})
}

func (h *Handler) ListNodes(c *gin.Context) {
	nodes, summary := h.svc.ListNodes(c.Request.Context())
	c.JSON(http.StatusOK, gin.H{
		"items":   nodes,
		"summary": summary,
	})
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
		if n, err := strconv.Atoi(raw); err == nil {
			limit = n
		}
	}
	items, err := h.svc.ListReleases(c.Request.Context(), limit)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) GetRelease(c *gin.Context) {
	rev, err := strconv.ParseUint(c.Param("revision"), 10, 64)
	if err != nil {
		errx.Write(c, errx.Validation("invalid_revision", "revision must be a positive integer"))
		return
	}
	rel, err := h.svc.GetRelease(c.Request.Context(), rev)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, rel)
}

func (h *Handler) RollbackRelease(c *gin.Context) {
	rev, err := strconv.ParseUint(c.Param("revision"), 10, 64)
	if err != nil {
		errx.Write(c, errx.Validation("invalid_revision", "revision must be a positive integer"))
		return
	}
	actor := auth.ActorFromContext(c)
	rel, err := h.svc.RollbackToRevision(c.Request.Context(), rev, actor.Username)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, rel)
}

func parseIfNoneMatch(raw string) string {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return ""
	}
	raw = strings.TrimPrefix(raw, "W/")
	raw = strings.TrimPrefix(raw, "w/")
	return strings.Trim(strings.TrimSpace(raw), `"`)
}
