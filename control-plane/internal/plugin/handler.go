package plugin

import (
	"net/http"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) Catalog(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"items": Catalog, "total": len(Catalog)})
}

func (h *Handler) List(c *gin.Context) {
	q, err := httpx.ParsePageQuery(c)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	items, total, err := h.svc.List(c.Request.Context(), q)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": total})
}

func (h *Handler) Get(c *gin.Context) {
	item, err := h.svc.Get(c.Request.Context(), c.Param("id"))
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	httpx.SetVersionETag(c, item.Version)
	c.JSON(http.StatusOK, item)
}

func (h *Handler) Create(c *gin.Context) {
	var req UpsertRequest
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	item, created, err := h.svc.Create(c.Request.Context(), req)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	httpx.SetVersionETag(c, item.Version)
	code := http.StatusOK
	if created {
		code = http.StatusCreated
	}
	c.JSON(code, item)
}

func (h *Handler) Upsert(c *gin.Context) {
	var req UpsertRequest
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	ifMatch, err := httpx.ParseIfMatchVersion(c)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	item, created, err := h.svc.Upsert(c.Request.Context(), c.Param("id"), req, ifMatch)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	httpx.SetVersionETag(c, item.Version)
	code := http.StatusOK
	if created {
		code = http.StatusCreated
	}
	c.JSON(code, item)
}

func (h *Handler) Delete(c *gin.Context) {
	if err := h.svc.Delete(c.Request.Context(), c.Param("id")); err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}
