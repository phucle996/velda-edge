package obs

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/url"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) ListConnections(c *gin.Context) {
	items, err := h.svc.ListConnections(c.Request.Context(), strings.ToLower(strings.TrimSpace(c.Query("signal"))))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateConnection(c *gin.Context) {
	var req struct {
		ID        string          `json:"id,omitempty"`
		Name      string          `json:"name"`
		Signal    string          `json:"signal"`
		Provider  string          `json:"provider"`
		Endpoint  string          `json:"endpoint"`
		Auth      json.RawMessage `json:"auth,omitempty"`
		TLS       json.RawMessage `json:"tls,omitempty"`
		Settings  json.RawMessage `json:"settings,omitempty"`
		IsDefault bool            `json:"is_default"`
		Enabled   *bool           `json:"enabled,omitempty"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	req.Signal = strings.ToLower(strings.TrimSpace(req.Signal))
	req.Provider = strings.ToLower(strings.TrimSpace(req.Provider))
	req.Endpoint = strings.TrimRight(strings.TrimSpace(req.Endpoint), "/")
	if req.Name == "" {
		errx.Write(c, errx.Validation("invalid_name", "connection name is required"))
		return
	}
	if req.Signal != "metrics" && req.Signal != "logs" && req.Signal != "traces" {
		errx.Write(c, errx.Validation("invalid_signal", "signal must be metrics, logs, or traces"))
		return
	}
	switch req.Provider {
	case "prometheus", "victoriametrics", "mimir", "loki", "tempo", "jaeger", "clickhouse", "elasticsearch":
	default:
		errx.Write(c, errx.Validation("invalid_provider", "unsupported provider: "+req.Provider))
		return
	}
	if _, err := url.ParseRequestURI(req.Endpoint); err != nil {
		errx.Write(c, errx.Validation("invalid_endpoint", fmt.Sprintf("invalid endpoint URL: %v", err)))
		return
	}
	if len(req.Auth) == 0 || string(req.Auth) == "null" {
		req.Auth = json.RawMessage(`{}`)
	}
	if len(req.TLS) == 0 || string(req.TLS) == "null" {
		req.TLS = json.RawMessage(`{}`)
	}
	if len(req.Settings) == 0 || string(req.Settings) == "null" {
		req.Settings = json.RawMessage(`{}`)
	}
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	id := strings.TrimSpace(req.ID)
	if id == "" {
		id = errx.NewUUIDv7()
	}
	item, err := h.svc.UpsertConnection(c.Request.Context(), id, req.Name, req.Signal, req.Provider, req.Endpoint, req.Auth, req.TLS, req.Settings, req.IsDefault, enabled)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, item)
}

func (h *Handler) UpdateConnection(c *gin.Context) {
	var req struct {
		ID        string          `json:"id,omitempty"`
		Name      string          `json:"name"`
		Signal    string          `json:"signal"`
		Provider  string          `json:"provider"`
		Endpoint  string          `json:"endpoint"`
		Auth      json.RawMessage `json:"auth,omitempty"`
		TLS       json.RawMessage `json:"tls,omitempty"`
		Settings  json.RawMessage `json:"settings,omitempty"`
		IsDefault bool            `json:"is_default"`
		Enabled   *bool           `json:"enabled,omitempty"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	req.Signal = strings.ToLower(strings.TrimSpace(req.Signal))
	req.Provider = strings.ToLower(strings.TrimSpace(req.Provider))
	req.Endpoint = strings.TrimRight(strings.TrimSpace(req.Endpoint), "/")
	if req.Name == "" {
		errx.Write(c, errx.Validation("invalid_name", "connection name is required"))
		return
	}
	if req.Signal != "metrics" && req.Signal != "logs" && req.Signal != "traces" {
		errx.Write(c, errx.Validation("invalid_signal", "signal must be metrics, logs, or traces"))
		return
	}
	switch req.Provider {
	case "prometheus", "victoriametrics", "mimir", "loki", "tempo", "jaeger", "clickhouse", "elasticsearch":
	default:
		errx.Write(c, errx.Validation("invalid_provider", "unsupported provider: "+req.Provider))
		return
	}
	if _, err := url.ParseRequestURI(req.Endpoint); err != nil {
		errx.Write(c, errx.Validation("invalid_endpoint", fmt.Sprintf("invalid endpoint URL: %v", err)))
		return
	}
	if len(req.Auth) == 0 || string(req.Auth) == "null" {
		req.Auth = json.RawMessage(`{}`)
	}
	if len(req.TLS) == 0 || string(req.TLS) == "null" {
		req.TLS = json.RawMessage(`{}`)
	}
	if len(req.Settings) == 0 || string(req.Settings) == "null" {
		req.Settings = json.RawMessage(`{}`)
	}
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	item, err := h.svc.UpsertConnection(c.Request.Context(), c.Param("id"), req.Name, req.Signal, req.Provider, req.Endpoint, req.Auth, req.TLS, req.Settings, req.IsDefault, enabled)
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
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Query = strings.TrimSpace(req.Query)
	if req.Query == "" {
		errx.Write(c, errx.Validation("empty_query", "metrics query is required"))
		return
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), req.ConnectionID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	raw, err := h.svc.QueryMetrics(c.Request.Context(), conn, req.Query, req.Start, req.End, strings.TrimSpace(req.Step))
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
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Query = strings.TrimSpace(req.Query)
	if req.Query == "" {
		errx.Write(c, errx.Validation("empty_query", "log query is required"))
		return
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), req.ConnectionID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	raw, err := h.svc.QueryLogs(c.Request.Context(), conn, req.Query, req.Start, req.End, req.Limit)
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
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), req.ConnectionID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	raw, err := h.svc.SearchTraces(c.Request.Context(), conn, req.Query, req.Limit, strings.TrimSpace(req.Start), strings.TrimSpace(req.End), strings.TrimSpace(req.MinDuration), strings.TrimSpace(req.MaxDuration))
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
