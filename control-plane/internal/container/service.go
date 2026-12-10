package container

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

type Service struct {
	artifacts    *ArtifactRepository
	builds       *BuildRepository
	buildSem     chan struct{}
	containerBin string
}

func NewService(artifacts *ArtifactRepository, builds *BuildRepository) *Service {
	return &Service{
		artifacts:    artifacts,
		builds:       builds,
		buildSem:     make(chan struct{}, 2),
		containerBin: resolveContainerBinary(),
	}
}

func resolveContainerBinary() string {
	if env := strings.TrimSpace(os.Getenv("VELDA_CONTAINER_BIN")); env != "" {
		return env
	}
	candidates := []string{
		"./target/release/velda-container",
		"../target/release/velda-container",
		"../../../target/release/velda-container",
		"./target/debug/velda-container",
		"../target/debug/velda-container",
		"../../../target/debug/velda-container",
		"/usr/local/bin/velda-container",
	}
	for _, p := range candidates {
		if st, err := os.Stat(p); err == nil && !st.IsDir() {
			if abs, err := filepath.Abs(p); err == nil {
				return abs
			}
			return p
		}
	}
	if p, err := exec.LookPath("velda-container"); err == nil {
		return p
	}
	return "velda-container"
}

func (s *Service) runContainer(ctx context.Context, subcmd string, stdinPayload []byte) ([]byte, error) {
	cmd := exec.CommandContext(ctx, s.containerBin, subcmd)
	if stdinPayload != nil {
		cmd.Stdin = bytes.NewReader(stdinPayload)
	}
	var stdout, stderr bytes.Buffer
	cmd.Stdout = &stdout
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		if ctx.Err() != nil {
			return nil, errx.Validation("container_timeout", "velda-container validate/simulate timed out")
		}
		detail := strings.TrimSpace(stderr.String())
		if detail == "" {
			detail = err.Error()
		}
		return nil, errx.Internal("velda-container execution failed: "+detail, err)
	}
	return stdout.Bytes(), nil
}

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	g := v1.Group("/containers", mw.Admin)
	g.GET("/toolchains", middleware.WithTimeout(5*time.Second), mw.Perm("containers:read"), svc.Toolchains)
	g.POST("/compile", middleware.WithTimeout(30*time.Second), mw.Perm("containers:write"), svc.Compile)
	g.POST("/simulate", middleware.WithTimeout(30*time.Second), mw.Perm("containers:read"), svc.Simulate)
	g.GET("/artifacts", middleware.WithTimeout(10*time.Second), mw.Perm("containers:read"), svc.ListArtifacts)
	g.GET("/artifacts/:sha256", middleware.WithTimeout(10*time.Second), mw.Perm("containers:read"), svc.GetArtifact)
	g.DELETE("/artifacts/:sha256", middleware.WithTimeout(10*time.Second), mw.Perm("containers:write"), svc.DeleteArtifact)
	g.GET("/builds", middleware.WithTimeout(10*time.Second), mw.Perm("containers:read"), svc.ListBuilds)
	g.GET("/builds/:id", middleware.WithTimeout(10*time.Second), mw.Perm("containers:read"), svc.GetBuild)
	g.POST("/builds/upload", middleware.WithTimeout(30*time.Second), mw.Perm("containers:write"), svc.SubmitUploadBuild)
	g.POST("/builds/github", middleware.WithTimeout(30*time.Second), mw.Perm("containers:write"), svc.SubmitGitHubBuild)
}

func (s *Service) Toolchains(c *gin.Context) {
	c.JSON(http.StatusOK, probeToolchains())
}

func (s *Service) Compile(c *gin.Context) {
	var in struct {
		Language   string           `json:"language"`
		Source     string           `json:"source"`
		WasmBase64 string           `json:"wasm_base64"`
		Limits     *ContainerLimits `json:"limits"`
		Store      *bool            `json:"store"`
	}
	if err := c.ShouldBindJSON(&in); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	lang := strings.ToLower(strings.TrimSpace(in.Language))
	if lang == "" {
		errx.Write(c, errx.Validation("missing_language", "language is required"))
		return
	}
	limits := normalizeContainerLimits(in.Limits)

	compStart := time.Now()
	var rawWasm []byte
	if lang == "wasm_binary" {
		if strings.TrimSpace(in.WasmBase64) == "" {
			c.JSON(http.StatusOK, gin.H{"ok": false, "language": lang, "error": "missing wasm_base64 for wasm_binary mode"})
			return
		}
		dec, err := base64.StdEncoding.DecodeString(strings.TrimSpace(in.WasmBase64))
		if err != nil {
			c.JSON(http.StatusOK, gin.H{"ok": false, "language": lang, "error": "invalid base64 wasm_binary: " + err.Error()})
			return
		}
		rawWasm = dec
	} else {
		if strings.TrimSpace(in.Source) == "" {
			c.JSON(http.StatusOK, gin.H{"ok": false, "language": lang, "error": "missing source code"})
			return
		}
		compiled, err := compileSourceToWasm(lang, in.Source, limits)
		if err != nil {
			c.JSON(http.StatusOK, gin.H{
				"ok":         false,
				"language":   lang,
				"compile_ms": time.Since(compStart).Milliseconds(),
				"error":      err.Error(),
			})
			return
		}
		rawWasm = compiled
	}
	compileMs := time.Since(compStart).Milliseconds()

	valPayload, _ := json.Marshal(map[string]any{
		"wasm_base64": base64.StdEncoding.EncodeToString(rawWasm),
		"limits":      limits,
	})
	out, err := s.runContainer(c.Request.Context(), "validate", valPayload)
	if err != nil {
		errx.Write(c, err)
		return
	}

	var parsed struct {
		OK                  bool            `json:"ok"`
		Error               string          `json:"error"`
		SHA256              string          `json:"sha256"`
		Meta                json.RawMessage `json:"meta"`
		Backend             string          `json:"backend"`
		RawSizeBytes        int64           `json:"raw_size_bytes"`
		CompressedSizeBytes int64           `json:"compressed_size_bytes"`
		NativeCodeBytes     int64           `json:"native_code_bytes"`
		RodataBytes         int64           `json:"rodata_bytes"`
		LinearMemoryBytes   int64           `json:"linear_memory_bytes"`
		AotCompileMs        int64           `json:"aot_compile_ms"`
		WasmZstdBase64      string          `json:"wasm_zstd_base64"`
	}
	if err := json.Unmarshal(out, &parsed); err != nil {
		errx.Write(c, errx.Internal("parse velda-container validate output", err))
		return
	}

	shouldStore := in.Store == nil || *in.Store
	if parsed.OK && shouldStore && parsed.SHA256 != "" && parsed.WasmZstdBase64 != "" {
		wasmZstd, err := base64.StdEncoding.DecodeString(parsed.WasmZstdBase64)
		if err != nil {
			errx.Write(c, errx.Internal("decode compiled zstd artifact", err))
			return
		}
		var sourceZstd []byte
		if in.Source != "" {
			if enc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault)); err == nil {
				sourceZstd = enc.EncodeAll([]byte(in.Source), nil)
				_ = enc.Close()
			}
		}
		actor := c.GetString(middleware.ActorNameContextKey)
		if err := s.artifacts.Put(c.Request.Context(), ArtifactRecord{
			ArtifactMeta: ArtifactMeta{
				SHA256:              parsed.SHA256,
				Language:            lang,
				Meta:                parsed.Meta,
				RawSizeBytes:        parsed.RawSizeBytes,
				CompressedSizeBytes: parsed.CompressedSizeBytes,
				CreatedBy:           actor,
			},
			WasmZstd:   wasmZstd,
			SourceZstd: sourceZstd,
		}); err != nil {
			errx.Write(c, err)
			return
		}
	}

	c.JSON(http.StatusOK, gin.H{
		"ok":                    parsed.OK,
		"language":              lang,
		"sha256":                parsed.SHA256,
		"meta":                  parsed.Meta,
		"backend":               parsed.Backend,
		"raw_size_bytes":        parsed.RawSizeBytes,
		"compressed_size_bytes": parsed.CompressedSizeBytes,
		"native_code_bytes":     parsed.NativeCodeBytes,
		"rodata_bytes":          parsed.RodataBytes,
		"linear_memory_bytes":   parsed.LinearMemoryBytes,
		"compile_ms":            compileMs,
		"aot_compile_ms":        parsed.AotCompileMs,
		"stored":                parsed.OK && shouldStore,
		"error":                 parsed.Error,
	})
}

func (s *Service) Simulate(c *gin.Context) {
	var in struct {
		ArtifactSHA256  string            `json:"artifact_sha256"`
		Language        string            `json:"language"`
		Source          string            `json:"source"`
		WasmBase64      string            `json:"wasm_base64"`
		Limits          *ContainerLimits  `json:"limits"`
		MaxFuel         uint64            `json:"max_fuel"`
		FailMode        string            `json:"fail_mode"`
		Params          map[string]string `json:"params"`
		Env             map[string]string `json:"env"`
		Secrets         map[string]string `json:"secrets"`
		Phase           string            `json:"phase"`
		BenchIterations int               `json:"bench_iterations"`
		Request         json.RawMessage   `json:"request"`
		Response        json.RawMessage   `json:"response"`
		Store           bool              `json:"store"`
	}
	if err := c.ShouldBindJSON(&in); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	limits := normalizeContainerLimits(in.Limits)
	if in.MaxFuel > 0 {
		limits.MaxFuel = in.MaxFuel
	}
	if in.FailMode == "" {
		in.FailMode = "fail_closed"
	}
	if in.Phase == "" {
		in.Phase = "pre_upstream"
	}
	if in.BenchIterations <= 0 || in.BenchIterations > 500 {
		in.BenchIterations = 200
	}
	if in.Params == nil {
		in.Params = map[string]string{}
	}
	if in.Env == nil {
		in.Env = map[string]string{}
	}
	if in.Secrets == nil {
		in.Secrets = map[string]string{}
	}

	simIn := map[string]any{
		"limits":           limits,
		"fail_mode":        in.FailMode,
		"params":           in.Params,
		"env":              in.Env,
		"secrets":          in.Secrets,
		"phase":            in.Phase,
		"bench_iterations": in.BenchIterations,
		"request":          in.Request,
	}
	if len(in.Response) > 0 && string(in.Response) != "null" {
		simIn["response"] = in.Response
	}

	var compileMs int64
	lang := strings.ToLower(strings.TrimSpace(in.Language))
	if sha := strings.ToLower(strings.TrimSpace(in.ArtifactSHA256)); sha != "" && strings.TrimSpace(in.Source) == "" && strings.TrimSpace(in.WasmBase64) == "" {
		rec, err := s.artifacts.GetBlob(c.Request.Context(), sha)
		if err != nil {
			errx.Write(c, err)
			return
		}
		simIn["wasm_zstd_base64"] = base64.StdEncoding.EncodeToString(rec.WasmZstd)
	} else if lang == "wasm_binary" || (lang == "" && strings.TrimSpace(in.WasmBase64) != "") {
		simIn["wasm_base64"] = strings.TrimSpace(in.WasmBase64)
	} else if lang != "" {
		t0 := time.Now()
		rawWasm, err := compileSourceToWasm(lang, in.Source, limits)
		compileMs = time.Since(t0).Milliseconds()
		if err != nil {
			c.JSON(http.StatusOK, gin.H{
				"ok":         false,
				"action":     "compile_error",
				"compile_ms": compileMs,
				"error":      err.Error(),
				"fuel_limit": limits.MaxFuel,
			})
			return
		}
		simIn["wasm_base64"] = base64.StdEncoding.EncodeToString(rawWasm)
	} else {
		errx.Write(c, errx.Validation("missing_input", "provide language+source, wasm_base64, or artifact_sha256"))
		return
	}

	payload, _ := json.Marshal(simIn)
	out, err := s.runContainer(c.Request.Context(), "simulate", payload)
	if err != nil {
		errx.Write(c, err)
		return
	}

	var parsed map[string]any
	if err := json.Unmarshal(out, &parsed); err != nil {
		errx.Write(c, errx.Internal("parse simulate output", err))
		return
	}
	parsed["compile_ms"] = compileMs

	if in.Store && parsed["ok"] == true {
		if sha, _ := parsed["sha256"].(string); len(sha) == 64 {
			if zB64, _ := parsed["wasm_zstd_base64"].(string); zB64 != "" {
				if wasmZstd, err := base64.StdEncoding.DecodeString(zB64); err == nil {
					metaBytes, _ := json.Marshal(parsed["meta"])
					rawSize, _ := parsed["raw_size_bytes"].(float64)
					compSize, _ := parsed["compressed_size_bytes"].(float64)
					var sourceZstd []byte
					if in.Source != "" {
						if enc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault)); err == nil {
							sourceZstd = enc.EncodeAll([]byte(in.Source), nil)
							_ = enc.Close()
						}
					}
					actor := c.GetString(middleware.ActorNameContextKey)
					_ = s.artifacts.Put(c.Request.Context(), ArtifactRecord{
						ArtifactMeta: ArtifactMeta{
							SHA256:              sha,
							Language:            lang,
							Meta:                metaBytes,
							RawSizeBytes:        int64(rawSize),
							CompressedSizeBytes: int64(compSize),
							CreatedBy:           actor,
						},
						WasmZstd:   wasmZstd,
						SourceZstd: sourceZstd,
					})
					parsed["stored"] = true
				}
			}
		}
	}

	delete(parsed, "wasm_zstd_base64")
	c.JSON(http.StatusOK, parsed)
}

func (s *Service) ListArtifacts(c *gin.Context) {
	items, err := s.artifacts.List(c.Request.Context(), 100)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (s *Service) GetArtifact(c *gin.Context) {
	sha := strings.ToLower(strings.TrimSpace(c.Param("sha256")))
	if len(sha) != 64 {
		errx.Write(c, errx.Validation("invalid_sha256", "sha256 must be 64 lowercase hex characters"))
		return
	}
	rec, err := s.artifacts.GetBlob(c.Request.Context(), sha)
	if err != nil {
		errx.Write(c, err)
		return
	}
	source := ""
	if len(rec.SourceZstd) > 0 {
		if dec, err := zstd.NewReader(nil); err == nil {
			if raw, err := dec.DecodeAll(rec.SourceZstd, nil); err == nil {
				source = string(raw)
			}
			dec.Close()
		}
	}
	c.JSON(http.StatusOK, gin.H{
		"sha256":                rec.SHA256,
		"language":              rec.Language,
		"meta":                  rec.Meta,
		"raw_size_bytes":        rec.RawSizeBytes,
		"compressed_size_bytes": rec.CompressedSizeBytes,
		"created_by":            rec.CreatedBy,
		"created_at":            rec.CreatedAt,
		"source":                source,
		"has_source":            rec.HasSource,
	})
}

func (s *Service) DeleteArtifact(c *gin.Context) {
	sha := strings.ToLower(strings.TrimSpace(c.Param("sha256")))
	if len(sha) != 64 {
		errx.Write(c, errx.Validation("invalid_sha256", "sha256 must be 64 lowercase hex characters"))
		return
	}
	if err := s.artifacts.Delete(c.Request.Context(), sha); err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"deleted": true, "sha256": sha})
}

func ServeSyncArtifact(repo *ArtifactRepository) gin.HandlerFunc {
	return func(c *gin.Context) {
		sha := strings.ToLower(strings.TrimSpace(c.Param("sha256")))
		if len(sha) != 64 {
			errx.Write(c, errx.Validation("invalid_sha256", "sha256 must be 64 hex chars"))
			return
		}
		rec, err := repo.GetBlob(c.Request.Context(), sha)
		if err != nil {
			errx.Write(c, err)
			return
		}
		c.Header("X-Velda-Artifact-Sha256", rec.SHA256)
		c.Header("X-Velda-Raw-Size", fmt.Sprintf("%d", rec.RawSizeBytes))
		c.Header("Cache-Control", "public, max-age=31536000, immutable")
		c.Data(http.StatusOK, "application/zstd", rec.WasmZstd)
	}
}
