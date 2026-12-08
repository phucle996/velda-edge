package configops

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

const maxBodyBytes = 4 << 20

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) Export(c *gin.Context) {
	include, err := ParseExportInclude(c.Query("include"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	bundle, err := h.svc.Export(c.Request.Context(), include)
	if err != nil {
		errx.Write(c, err)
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
	raw, err := io.ReadAll(io.LimitReader(c.Request.Body, maxBodyBytes+1))
	if err != nil {
		errx.Write(c, errx.Validation("invalid_body", "failed to read request body"))
		return
	}
	if len(raw) > maxBodyBytes {
		errx.Write(c, errx.Validation("body_too_large", "request body exceeds 4 MiB limit"))
		return
	}
	var req ImportRequest
	dec := json.NewDecoder(strings.NewReader(string(raw)))
	if err := dec.Decode(&req); err != nil {
		errx.Write(c, errx.Validation("invalid_json", fmt.Sprintf("invalid JSON payload: %v", err)))
		return
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		errx.Write(c, errx.Validation("invalid_json", "unexpected trailing tokens in JSON payload"))
		return
	}
	dryRun := strings.EqualFold(c.Query("dry_run"), "true") || c.Query("dry_run") == "1"
	var res *ImportResult
	if dryRun {
		res, err = h.svc.DryRunApply(c.Request.Context(), req)
	} else if h.svc.importStager != nil {
		if res, err = h.svc.DryRunApply(c.Request.Context(), req); err == nil {
			cid, stageErr := h.svc.importStager(c.Request.Context(), user.ActorFromContext(c), req)
			if stageErr != nil {
				err = stageErr
			} else {
				res.DryRun = false
				res.CommitID = cid
				res.Note = fmt.Sprintf("Staged as personal commit %s. Open a Pull Request to validate and publish.", cid)
			}
		}
	} else {
		res, err = h.svc.ApplyToDraft(c.Request.Context(), req)
	}
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}

func (h *Handler) Rekey(c *gin.Context) {
	res, err := h.svc.RekeySecrets(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}
