package plugin

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

const maxBodyBytes = 4 << 20

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func decodeJSON(c *gin.Context, dst any) error {
	raw, err := io.ReadAll(io.LimitReader(c.Request.Body, maxBodyBytes+1))
	if err != nil {
		return errx.Validation("invalid_body", "failed to read request body")
	}
	if len(raw) > maxBodyBytes {
		return errx.Validation("body_too_large", "request body exceeds 4 MiB limit")
	}
	dec := json.NewDecoder(strings.NewReader(string(raw)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		return errx.Validation("invalid_json", fmt.Sprintf("invalid JSON payload: %v", err))
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		return errx.Validation("invalid_json", "unexpected trailing tokens in JSON payload")
	}
	return nil
}

func (h *Handler) Catalog(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"items": Catalog, "total": len(Catalog)})
}

func (h *Handler) List(c *gin.Context) {
	limit, offset := 100, 0
	var enabled *bool
	if raw := strings.TrimSpace(c.Query("limit")); raw != "" {
		n, err := strconv.Atoi(raw)
		if err != nil || n < 1 || n > 500 {
			errx.Write(c, errx.Validation("invalid_limit", "limit must be an integer between 1 and 500"))
			return
		}
		limit = n
	}
	if raw := strings.TrimSpace(c.Query("offset")); raw != "" {
		n, err := strconv.Atoi(raw)
		if err != nil || n < 0 {
			errx.Write(c, errx.Validation("invalid_offset", "offset must be a non-negative integer"))
			return
		}
		offset = n
	}
	if raw := strings.TrimSpace(c.Query("enabled")); raw != "" {
		switch strings.ToLower(raw) {
		case "true", "1":
			t := true
			enabled = &t
		case "false", "0":
			f := false
			enabled = &f
		default:
			errx.Write(c, errx.Validation("invalid_enabled_filter", "enabled filter must be true or false"))
			return
		}
	}
	items, total, err := h.svc.List(c.Request.Context(), limit, offset, enabled)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": total})
}

func (h *Handler) Get(c *gin.Context) {
	item, err := h.svc.Get(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("ETag", `"`+strconv.FormatInt(item.Version, 10)+`"`)
	c.JSON(http.StatusOK, item)
}

func (h *Handler) Create(c *gin.Context) {
	var req UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	item, created, err := h.svc.Create(c.Request.Context(), req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("ETag", `"`+strconv.FormatInt(item.Version, 10)+`"`)
	code := http.StatusOK
	if created {
		code = http.StatusCreated
	}
	c.JSON(code, item)
}

func (h *Handler) Upsert(c *gin.Context) {
	var req UpsertRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	var ifMatch *int64
	if raw := strings.TrimSpace(c.GetHeader("If-Match")); raw != "" {
		raw = strings.TrimPrefix(strings.TrimPrefix(raw, "W/"), "w/")
		raw = strings.Trim(strings.TrimSpace(raw), `"`)
		raw = strings.TrimPrefix(strings.TrimPrefix(raw, "v"), "V")
		v, err := strconv.ParseInt(raw, 10, 64)
		if err != nil || v < 1 {
			errx.Write(c, errx.Validation("invalid_if_match", "If-Match header must be a positive integer version"))
			return
		}
		ifMatch = &v
	}
	item, created, err := h.svc.Upsert(c.Request.Context(), c.Param("id"), req, ifMatch)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("ETag", `"`+strconv.FormatInt(item.Version, 10)+`"`)
	code := http.StatusOK
	if created {
		code = http.StatusCreated
	}
	c.JSON(code, item)
}

func (h *Handler) Delete(c *gin.Context) {
	if err := h.svc.Delete(c.Request.Context(), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}
