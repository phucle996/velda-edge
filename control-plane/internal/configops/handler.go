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

func canExportSection(actor user.Actor, section string) bool {
	if actor.IsAdmin() {
		return true
	}
	switch section {
	case "listeners":
		return actor.HasPermission("listeners:read")
	case "upstreams":
		return actor.HasPermission("upstreams:read")
	case "containers":
		return actor.HasPermission("containers:read")
	case "tls":
		return actor.HasPermission("tls:read")
	case "etp":
		return actor.HasPermission("etp:read")
	case "plugins":
		return actor.HasPermission("plugins:read")
	case "routes":
		return actor.HasPermission("routes:read")
	case "active_release", "releases":
		return actor.HasPermission("releases:read") || actor.HasPermission("releases:sync")
	case "commits", "prs", "discussions":
		return actor.HasPermission("changes:read")
	case "roles":
		return actor.HasPermission("roles:read")
	case "obs_connections":
		return actor.HasPermission("observability:connections:read")
	default:
		return false
	}
}

func (h *Handler) Export(c *gin.Context) {
	actor := user.ActorFromContext(c)
	raw := strings.TrimSpace(c.Query("include"))
	var include map[string]bool
	if raw == "" {
		defaults := []string{"active_release", "listeners", "upstreams", "containers", "tls", "etp", "plugins", "routes"}
		include = make(map[string]bool, len(defaults))
		for _, k := range defaults {
			if canExportSection(actor, k) {
				include[k] = true
			}
		}
	} else {
		include = map[string]bool{}
		for _, part := range strings.Split(raw, ",") {
			k := strings.ToLower(strings.TrimSpace(part))
			if k == "" {
				continue
			}
			switch k {
			case "listeners", "upstreams", "containers", "tls", "etp", "plugins", "routes",
				"active_release", "releases", "commits", "prs", "discussions", "roles", "obs_connections":
				if !canExportSection(actor, k) {
					errx.Write(c, errx.Forbidden("forbidden", fmt.Sprintf("missing read permission for export section %q", k)))
					return
				}
				include[k] = true
			default:
				errx.Write(c, errx.Validation("invalid_include", fmt.Sprintf("unknown export section %q", k)))
				return
			}
		}
		if len(include) == 0 {
			errx.Write(c, errx.Validation("invalid_include", "include must specify at least one valid section"))
			return
		}
	}
	bundle, err := h.svc.Export(c.Request.Context(), actor, include)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if strings.EqualFold(c.Query("download"), "true") || c.Query("download") == "1" {
		out, _ := json.MarshalIndent(bundle, "", "  ")
		c.Header("Content-Disposition", fmt.Sprintf(`attachment; filename="velda-config-%s.json"`, time.Now().UTC().Format("20060102-150405")))
		c.Data(http.StatusOK, "application/json", out)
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
	res, err := h.svc.Import(c.Request.Context(), user.ActorFromContext(c), req, dryRun)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}

func (h *Handler) Rekey(c *gin.Context) {
	if !user.ActorFromContext(c).IsAdmin() {
		errx.Write(c, errx.Forbidden("admin_required", "rekeying control plane secrets requires admin privileges"))
		return
	}
	res, err := h.svc.RekeySecrets(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}
