package obs

import (
	"fmt"
	"net/http"
	"net/url"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) ListConnections(c *gin.Context) {
	items, err := h.svc.ListConnections(c.Request.Context(), c.Query("signal"))
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateConnection(c *gin.Context) {
	var req UpsertConnectionRequest
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	id := strings.TrimSpace(req.ID)
	if id == "" {
		id = httpx.NewID("obs")
	}
	item, err := h.svc.UpsertConnection(c.Request.Context(), id, req)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusCreated, item)
}

func (h *Handler) UpdateConnection(c *gin.Context) {
	var req UpsertConnectionRequest
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	item, err := h.svc.UpsertConnection(c.Request.Context(), c.Param("id"), req)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (h *Handler) DeleteConnection(c *gin.Context) {
	if err := h.svc.DeleteConnection(c.Request.Context(), c.Param("id")); err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) TestConnection(c *gin.Context) {
	conn, err := h.svc.GetConnection(c.Request.Context(), c.Param("id"))
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	res, err := h.svc.TestConnection(c.Request.Context(), conn)
	if err != nil {
		httpx.WriteError(c, err)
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
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), req.ConnectionID)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	params := url.Values{"query": {req.Query}, "start": {req.Start}, "end": {req.End}, "step": {req.Step}}
	raw, err := h.svc.ProxyGET(c.Request.Context(), conn, conn.Endpoint+"/api/v1/query_range?"+params.Encode())
	if err != nil {
		httpx.WriteError(c, err)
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
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	if req.Limit <= 0 {
		req.Limit = 200
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), req.ConnectionID)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	params := url.Values{
		"query": {req.Query},
		"start": {req.Start},
		"end":   {req.End},
		"limit": {fmt.Sprintf("%d", req.Limit)},
	}
	raw, err := h.svc.ProxyGET(c.Request.Context(), conn, conn.Endpoint+"/loki/api/v1/query_range?"+params.Encode())
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.Data(http.StatusOK, "application/json", raw)
}

func (h *Handler) SearchTraces(c *gin.Context) {
	var req struct {
		ConnectionID string `json:"connection_id"`
		Query        string `json:"q"`
		Limit        int    `json:"limit"`
	}
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	if req.Limit <= 0 {
		req.Limit = 50
	}
	conn, err := h.svc.GetConnection(c.Request.Context(), req.ConnectionID)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	params := url.Values{"q": {req.Query}, "limit": {fmt.Sprintf("%d", req.Limit)}}
	raw, err := h.svc.ProxyGET(c.Request.Context(), conn, conn.Endpoint+"/api/search?"+params.Encode())
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.Data(http.StatusOK, "application/json", raw)
}
