package obs

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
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

func (h *Handler) ListConnections(c *gin.Context) {
	items, err := h.svc.ListConnections(c.Request.Context(), c.Query("signal"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateConnection(c *gin.Context) {
	var req UpsertConnectionRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if id == "" {
		id = errx.NewID("obs")
	}
	item, err := h.svc.UpsertConnection(c.Request.Context(), id, req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, item)
}

func (h *Handler) UpdateConnection(c *gin.Context) {
	var req UpsertConnectionRequest
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	item, err := h.svc.UpsertConnection(c.Request.Context(), c.Param("id"), req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *Handler) DeleteConnection(c *gin.Context) {
	if err := h.svc.DeleteConnection(c.Request.Context(), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) TestConnection(c *gin.Context) {
	conn, err := h.svc.GetConnection(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	res, err := h.svc.TestConnection(c.Request.Context(), conn)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}

func (h *Handler) QueryMetrics(c *gin.Context) {
	var req struct {
		ConnectionID string `json:"connection_id"`
		Query        string `json:"query"`
		Start        string `json:"start"`
		End          string `json:"end"`
		Step         string `json:"step"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), req.ConnectionID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	raw, err := h.svc.QueryMetrics(c.Request.Context(), conn, MetricsQueryInput{
		Query: req.Query,
		Start: req.Start,
		End:   req.End,
		Step:  req.Step,
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Data(http.StatusOK, "application/json", raw)
}

func (h *Handler) QueryLogs(c *gin.Context) {
	var req struct {
		ConnectionID string `json:"connection_id"`
		Query        string `json:"query"`
		Start        string `json:"start"`
		End          string `json:"end"`
		Limit        int    `json:"limit"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), req.ConnectionID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	raw, err := h.svc.QueryLogs(c.Request.Context(), conn, LogsQueryInput{
		Query: req.Query,
		Start: req.Start,
		End:   req.End,
		Limit: req.Limit,
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Data(http.StatusOK, "application/json", raw)
}

func (h *Handler) SearchTraces(c *gin.Context) {
	var req struct {
		ConnectionID string `json:"connection_id"`
		Query        string `json:"q"`
		Limit        int    `json:"limit"`
		Start        string `json:"start"`
		End          string `json:"end"`
		MinDuration  string `json:"min_duration"`
		MaxDuration  string `json:"max_duration"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), req.ConnectionID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	raw, err := h.svc.SearchTraces(c.Request.Context(), conn, TracesSearchInput{
		Query:       req.Query,
		Limit:       req.Limit,
		Start:       req.Start,
		End:         req.End,
		MinDuration: req.MinDuration,
		MaxDuration: req.MaxDuration,
	})
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Data(http.StatusOK, "application/json", raw)
}

func (h *Handler) GetTrace(c *gin.Context) {
	connID := strings.TrimSpace(c.Query("connection_id"))
	traceID := strings.TrimSpace(c.Param("traceID"))
	if connID == "" || traceID == "" {
		errx.Write(c, errx.Validation("missing_params", "connection_id and traceID are required"))
		return
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), connID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	raw, err := h.svc.GetTrace(c.Request.Context(), conn, traceID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Data(http.StatusOK, "application/json", raw)
}

func (h *Handler) ListMetricNames(c *gin.Context) {
	connID := strings.TrimSpace(c.Query("connection_id"))
	if connID == "" {
		errx.Write(c, errx.Validation("missing_connection", "connection_id is required"))
		return
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), connID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	raw, err := h.svc.ListMetricNames(c.Request.Context(), conn)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Data(http.StatusOK, "application/json", raw)
}

func (h *Handler) ListLogLabels(c *gin.Context) {
	connID := strings.TrimSpace(c.Query("connection_id"))
	if connID == "" {
		errx.Write(c, errx.Validation("missing_connection", "connection_id is required"))
		return
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), connID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	raw, err := h.svc.ListLogLabels(c.Request.Context(), conn)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Data(http.StatusOK, "application/json", raw)
}
