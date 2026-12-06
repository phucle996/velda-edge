package configops

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) Export(c *gin.Context) {
	includeRels := strings.EqualFold(c.Query("include_releases"), "true") || c.Query("include_releases") == "1"
	bundle, err := h.svc.Export(c.Request.Context(), includeRels)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	if strings.EqualFold(c.Query("download"), "true") || c.Query("download") == "1" {
		raw, _ := json.MarshalIndent(bundle, "", "  ")
		c.Header("Content-Disposition", fmt.Sprintf(`attachment; filename="velda-config-%s.json"`, time.Now().UTC().Format("20060102-150405")))
		c.Data(http.StatusOK, "application/json", raw)
		return
	}
	c.JSON(http.StatusOK, bundle)
}

func (h *Handler) Import(c *gin.Context) {
	var req ImportRequest
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	res, err := h.svc.ApplyToDraft(c.Request.Context(), req)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}
