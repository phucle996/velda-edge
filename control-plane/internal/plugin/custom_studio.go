package plugin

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

type CustomStudioService struct {
	artifacts *ArtifactRepository
	simBin    string
}

func NewCustomStudioService(artifacts *ArtifactRepository) *CustomStudioService {
	return &CustomStudioService{
		artifacts: artifacts,
		simBin:    resolveSimBinary(),
	}
}

func resolveSimBinary() string {
	if env := strings.TrimSpace(os.Getenv("VELDA_PLUGIN_SIM_BIN")); env != "" {
		return env
	}
	candidates := []string{
		"./target/release/velda-plugin-sim",
		"../target/release/velda-plugin-sim",
		"./target/debug/velda-plugin-sim",
		"../target/debug/velda-plugin-sim",
		"/usr/local/bin/velda-plugin-sim",
	}
	for _, p := range candidates {
		if st, err := os.Stat(p); err == nil && !st.IsDir() {
			if abs, err := filepath.Abs(p); err == nil {
				return abs
			}
			return p
		}
	}
	if p, err := exec.LookPath("velda-plugin-sim"); err == nil {
		return p
	}
	return "velda-plugin-sim"
}

func (s *CustomStudioService) runSim(ctx context.Context, subcmd string, stdinPayload []byte) ([]byte, error) {
	cmd := exec.CommandContext(ctx, s.simBin, subcmd)
	if stdinPayload != nil {
		cmd.Stdin = bytes.NewReader(stdinPayload)
	}
	var stdout, stderr bytes.Buffer
	cmd.Stdout = &stdout
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		if ctx.Err() != nil {
			return nil, errx.Validation("sim_timeout", "custom plugin compile/simulate timed out")
		}
		detail := strings.TrimSpace(stderr.String())
		if detail == "" {
			detail = err.Error()
		}
		return nil, errx.Internal("velda-plugin-sim execution failed: "+detail, err)
	}
	return stdout.Bytes(), nil
}

func RegisterCustomRoutes(v1 *gin.RouterGroup, svc *CustomStudioService, mw middleware.Set) {
	g := v1.Group("/plugins/custom", mw.Admin)
	g.GET("/toolchains", middleware.WithTimeout(5*time.Second), mw.Perm("plugins:read"), svc.Toolchains)
	g.POST("/compile", middleware.WithTimeout(30*time.Second), mw.Perm("plugins:write"), svc.Compile)
	g.POST("/simulate", middleware.WithTimeout(30*time.Second), mw.Perm("plugins:read"), svc.Simulate)
	g.GET("/artifacts", middleware.WithTimeout(10*time.Second), mw.Perm("plugins:read"), svc.ListArtifacts)
	g.GET("/artifacts/:sha256", middleware.WithTimeout(10*time.Second), mw.Perm("plugins:read"), svc.GetArtifact)
}

func (s *CustomStudioService) Toolchains(c *gin.Context) {
	out, err := s.runSim(c.Request.Context(), "toolchains", nil)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Data(http.StatusOK, "application/json", out)
}

func (s *CustomStudioService) Compile(c *gin.Context) {
	var in struct {
		Language   string `json:"language"`
		Source     string `json:"source"`
		WasmBase64 string `json:"wasm_base64"`
		Store      *bool  `json:"store"`
	}
	if err := c.ShouldBindJSON(&in); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	in.Language = strings.ToLower(strings.TrimSpace(in.Language))
	if in.Language == "" {
		errx.Write(c, errx.Validation("missing_language", "language is required"))
		return
	}

	simIn := map[string]any{"language": in.Language}
	if in.Language == "wasm_binary" {
		simIn["wasm_base64"] = in.WasmBase64
	} else {
		simIn["source"] = in.Source
	}
	payload, _ := json.Marshal(simIn)
	out, err := s.runSim(c.Request.Context(), "compile", payload)
	if err != nil {
		errx.Write(c, err)
		return
	}

	var parsed struct {
		OK                  bool            `json:"ok"`
		Language            string          `json:"language"`
		SHA256              string          `json:"sha256"`
		Meta                json.RawMessage `json:"meta"`
		RawSizeBytes        int64           `json:"raw_size_bytes"`
		CompressedSizeBytes int64           `json:"compressed_size_bytes"`
		CWasmSizeBytes      int64           `json:"cwasm_size_bytes"`
		CompileMs           int64           `json:"compile_ms"`
		AotCompileMs        int64           `json:"aot_compile_ms"`
		WasmZstdBase64      string          `json:"wasm_zstd_base64"`
		Error               string          `json:"error"`
	}
	if err := json.Unmarshal(out, &parsed); err != nil {
		errx.Write(c, errx.Internal("parse simulator output", err))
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
			enc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault))
			if err == nil {
				sourceZstd = enc.EncodeAll([]byte(in.Source), nil)
				_ = enc.Close()
			}
		}
		actor := c.GetString(middleware.ActorNameContextKey)
		if err := s.artifacts.Put(c.Request.Context(), ArtifactRecord{
			ArtifactMeta: ArtifactMeta{
				SHA256:              parsed.SHA256,
				Language:            parsed.Language,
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
		"language":              parsed.Language,
		"sha256":                parsed.SHA256,
		"meta":                  parsed.Meta,
		"raw_size_bytes":        parsed.RawSizeBytes,
		"compressed_size_bytes": parsed.CompressedSizeBytes,
		"cwasm_size_bytes":      parsed.CWasmSizeBytes,
		"compile_ms":            parsed.CompileMs,
		"aot_compile_ms":        parsed.AotCompileMs,
		"stored":                parsed.OK && shouldStore,
		"error":                 parsed.Error,
	})
}

func (s *CustomStudioService) Simulate(c *gin.Context) {
	var in struct {
		ArtifactSHA256  string            `json:"artifact_sha256"`
		Language        string            `json:"language"`
		Source          string            `json:"source"`
		WasmBase64      string            `json:"wasm_base64"`
		FuelLimit       uint64            `json:"fuel_limit"`
		FailMode        string            `json:"fail_mode"`
		Params          map[string]string `json:"params"`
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
	if in.FuelLimit == 0 {
		in.FuelLimit = 100000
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

	simIn := map[string]any{
		"fuel_limit":       in.FuelLimit,
		"fail_mode":        in.FailMode,
		"params":           in.Params,
		"phase":            in.Phase,
		"bench_iterations": in.BenchIterations,
		"request":          in.Request,
	}
	if len(in.Response) > 0 && string(in.Response) != "null" {
		simIn["response"] = in.Response
	}

	if sha := strings.ToLower(strings.TrimSpace(in.ArtifactSHA256)); sha != "" && strings.TrimSpace(in.Source) == "" && strings.TrimSpace(in.WasmBase64) == "" {
		rec, err := s.artifacts.GetBlob(c.Request.Context(), sha)
		if err != nil {
			errx.Write(c, err)
			return
		}
		simIn["wasm_zstd_base64"] = base64.StdEncoding.EncodeToString(rec.WasmZstd)
	} else if in.Language != "" {
		simIn["language"] = strings.ToLower(strings.TrimSpace(in.Language))
		if in.Language == "wasm_binary" {
			simIn["wasm_base64"] = in.WasmBase64
		} else {
			simIn["source"] = in.Source
		}
	} else {
		errx.Write(c, errx.Validation("missing_input", "provide language+source, wasm_base64, or artifact_sha256"))
		return
	}

	payload, _ := json.Marshal(simIn)
	out, err := s.runSim(c.Request.Context(), "simulate", payload)
	if err != nil {
		errx.Write(c, err)
		return
	}

	var parsed map[string]any
	if err := json.Unmarshal(out, &parsed); err != nil {
		errx.Write(c, errx.Internal("parse simulate output", err))
		return
	}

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
							Language:            strings.ToLower(strings.TrimSpace(in.Language)),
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

func (s *CustomStudioService) ListArtifacts(c *gin.Context) {
	items, err := s.artifacts.List(c.Request.Context(), 100)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (s *CustomStudioService) GetArtifact(c *gin.Context) {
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
