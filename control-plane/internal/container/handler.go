package container

import (
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"path/filepath"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

const maxWasmJSONBodyBytes = 24 * 1024 * 1024

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) UploadArtifact(c *gin.Context) {
	h.uploadArtifact(c, true)
}

func (h *Handler) UploadScriptArtifact(c *gin.Context) {
	h.uploadArtifact(c, false)
}

func (h *Handler) uploadArtifact(c *gin.Context, serverless bool) {
	var req UploadRequest

	ct := strings.ToLower(c.ContentType())
	if strings.HasPrefix(ct, "multipart/form-data") {
		if err := c.Request.ParseMultipartForm(maxWasmUploadBytes + 1024*1024); err != nil {
			errx.Write(c, errx.Validation("invalid_multipart", err.Error()))
			return
		}
		fh, err := c.FormFile("file")
		if err != nil {
			errx.Write(c, errx.Validation("missing_file", "multipart field 'file' (.wasm binary) is required"))
			return
		}
		if fh.Size > maxWasmUploadBytes {
			errx.Write(c, errx.Validation("wasm_too_large", "WebAssembly binary exceeds 16 MiB limit"))
			return
		}
		f, err := fh.Open()
		if err != nil {
			errx.Write(c, errx.Validation("read_file", err.Error()))
			return
		}
		rawWasm, err := io.ReadAll(io.LimitReader(f, maxWasmUploadBytes+1))
		_ = f.Close()
		if err != nil {
			errx.Write(c, errx.Validation("read_file", err.Error()))
			return
		}
		src := strings.TrimSpace(c.PostForm("source"))
		if src == "" {
			if strings.TrimSpace(c.PostForm("git_repo")) != "" || strings.TrimSpace(c.PostForm("ci_run_url")) != "" {
				src = "ci_push"
			} else {
				src = "upload"
			}
		}
		req = UploadRequest{
			RawWasm:    rawWasm,
			Language:   c.PostForm("language"),
			Serverless: serverless,
			Provenance: ArtifactProvenance{
				Source:    src,
				Filename:  filepath.Base(fh.Filename),
				GitRepo:   strings.TrimSpace(c.PostForm("git_repo")),
				GitRef:    strings.TrimSpace(c.PostForm("git_ref")),
				GitCommit: strings.TrimSpace(c.PostForm("git_commit")),
				CIRunURL:  strings.TrimSpace(c.PostForm("ci_run_url")),
			},
		}
	} else {
		var in struct {
			WasmBase64 string           `json:"wasm_base64"`
			Filename   string           `json:"filename"`
			Limits     *ContainerLimits `json:"limits"`
			Language   string           `json:"language"`
			Source     string           `json:"source"`
			GitRepo    string           `json:"git_repo"`
			GitRef     string           `json:"git_ref"`
			GitCommit  string           `json:"git_commit"`
			CIRunURL   string           `json:"ci_run_url"`
		}
		rawBody, err := io.ReadAll(io.LimitReader(c.Request.Body, maxWasmJSONBodyBytes+1))
		if err != nil {
			errx.Write(c, errx.Validation("invalid_body", "failed to read request body"))
			return
		}
		if len(rawBody) > maxWasmJSONBodyBytes {
			errx.Write(c, errx.Validation("body_too_large", "request body exceeds 24 MiB limit"))
			return
		}
		if err := json.Unmarshal(rawBody, &in); err != nil {
			errx.Write(c, errx.Validation("invalid_json", err.Error()))
			return
		}
		rawWasm, err := base64.StdEncoding.DecodeString(strings.TrimSpace(in.WasmBase64))
		if err != nil {
			errx.Write(c, errx.Validation("invalid_base64", "invalid base64 wasm_base64: "+err.Error()))
			return
		}
		src := strings.TrimSpace(in.Source)
		if src == "" {
			if strings.TrimSpace(in.GitRepo) != "" || strings.TrimSpace(in.CIRunURL) != "" {
				src = "ci_push"
			} else {
				src = "upload"
			}
		}
		fname := filepath.Base(strings.TrimSpace(in.Filename))
		if fname == "." || fname == "/" {
			fname = ""
		}
		req = UploadRequest{
			RawWasm:    rawWasm,
			Limits:     in.Limits,
			Language:   in.Language,
			Serverless: serverless,
			Provenance: ArtifactProvenance{
				Source:    src,
				Filename:  fname,
				GitRepo:   strings.TrimSpace(in.GitRepo),
				GitRef:    strings.TrimSpace(in.GitRef),
				GitCommit: strings.TrimSpace(in.GitCommit),
				CIRunURL:  strings.TrimSpace(in.CIRunURL),
			},
		}
	}

	res, err := h.svc.Upload(c.Request.Context(), c.GetString(middleware.ActorNameContextKey), req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !res.OK {
		c.JSON(http.StatusOK, res)
		return
	}
	c.JSON(http.StatusCreated, res)
}

func (h *Handler) Simulate(c *gin.Context) {
	rawBody, err := io.ReadAll(io.LimitReader(c.Request.Body, maxWasmJSONBodyBytes+1))
	if err != nil {
		errx.Write(c, errx.Validation("invalid_body", "failed to read request body"))
		return
	}
	if len(rawBody) > maxWasmJSONBodyBytes {
		errx.Write(c, errx.Validation("body_too_large", "request body exceeds 24 MiB limit"))
		return
	}
	var in SimulateRequest
	if err := json.Unmarshal(rawBody, &in); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	out, err := h.svc.Simulate(c.Request.Context(), in)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, out)
}

func (h *Handler) ListArtifacts(c *gin.Context) {
	items, err := h.svc.List(c.Request.Context(), 100)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) GetArtifact(c *gin.Context) {
	rec, err := h.svc.Get(c.Request.Context(), c.Param("sha256"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, rec.ArtifactMeta)
}

func (h *Handler) DeleteArtifact(c *gin.Context) {
	sha, err := h.svc.Delete(c.Request.Context(), c.Param("sha256"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"deleted": true, "sha256": sha})
}

func (h *Handler) ServeSyncArtifact(c *gin.Context) {
	rec, err := h.svc.Get(c.Request.Context(), c.Param("sha256"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Header("X-Velda-Artifact-Sha256", rec.SHA256)
	c.Header("X-Velda-Raw-Size", fmt.Sprintf("%d", rec.RawSizeBytes))
	c.Header("Cache-Control", "public, max-age=31536000, immutable")
	c.Data(http.StatusOK, "application/zstd", rec.WasmZstd)
}
