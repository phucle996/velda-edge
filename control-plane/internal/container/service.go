package container

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

var validGitHubRepoRe = regexp.MustCompile(`^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$`)

type Service struct {
	artifacts     *ArtifactRepository
	containerBin  string
	githubAPIBase string
	httpClient    *http.Client
}

func NewService(artifacts *ArtifactRepository) *Service {
	return &Service{
		artifacts:     artifacts,
		containerBin:  resolveContainerBinary(),
		githubAPIBase: "https://api.github.com",
		httpClient:    &http.Client{Timeout: 30 * time.Second},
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
	g.GET("/artifacts", middleware.WithTimeout(10*time.Second), mw.Perm("containers:read"), svc.ListArtifacts)
	g.POST("/artifacts", middleware.WithTimeout(30*time.Second), mw.Perm("containers:write"), svc.UploadArtifact)
	g.GET("/artifacts/:sha256", middleware.WithTimeout(10*time.Second), mw.Perm("containers:read"), svc.GetArtifact)
	g.DELETE("/artifacts/:sha256", middleware.WithTimeout(10*time.Second), mw.Perm("containers:write"), svc.DeleteArtifact)
	g.POST("/import-release", middleware.WithTimeout(45*time.Second), mw.Perm("containers:write"), svc.ImportGitHubRelease)
	g.POST("/simulate", middleware.WithTimeout(30*time.Second), mw.Perm("containers:read"), svc.Simulate)
}

type validateResult struct {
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

func mergeProvenanceMeta(metaRaw json.RawMessage, prov ArtifactProvenance) json.RawMessage {
	if prov == (ArtifactProvenance{}) {
		return metaRaw
	}
	var m map[string]any
	if err := json.Unmarshal(metaRaw, &m); err != nil || m == nil {
		m = map[string]any{}
	}
	m["provenance"] = prov
	out, err := json.Marshal(m)
	if err != nil {
		return metaRaw
	}
	return json.RawMessage(out)
}

func (s *Service) validateAndStoreWasm(
	ctx context.Context,
	rawWasm []byte,
	veldaToml string,
	contract *ContractInput,
	limitsIn *ContainerLimits,
	lang string,
	prov ArtifactProvenance,
	actor string,
) (validateResult, json.RawMessage, error) {
	if len(rawWasm) == 0 {
		return validateResult{}, nil, errx.Validation("empty_wasm", "WebAssembly binary is required")
	}
	if len(rawWasm) > maxWasmUploadBytes {
		return validateResult{}, nil, errx.Validation("wasm_too_large", "WebAssembly binary exceeds 16 MiB limit")
	}

	limits := normalizeContainerLimits(limitsIn)
	if strings.TrimSpace(veldaToml) != "" {
		manifest, err := parseVeldaToml(veldaToml)
		if err != nil {
			return validateResult{}, nil, errx.Validation("invalid_velda_toml", err.Error())
		}
		if manifest.Limits != nil && limitsIn == nil {
			limits = normalizeContainerLimits(manifest.Limits)
		}
		if manifest.Language != "" && strings.TrimSpace(lang) == "" {
			lang = manifest.Language
		}
		if (contract == nil || (contract.Header == "" && contract.Body == "")) && (manifest.Header != "" || manifest.Body != "") {
			contract = &ContractInput{Header: manifest.Header, Body: manifest.Body}
		}
	}

	patched, err := ensureVeldaMeta(rawWasm, contract)
	if err != nil {
		return validateResult{}, nil, errx.Validation("invalid_contract", err.Error())
	}

	valPayload, _ := json.Marshal(map[string]any{
		"wasm_base64": base64.StdEncoding.EncodeToString(patched),
		"limits":      limits,
	})
	out, err := s.runContainer(ctx, "validate", valPayload)
	if err != nil {
		return validateResult{}, nil, err
	}

	var parsed validateResult
	if err := json.Unmarshal(out, &parsed); err != nil {
		return validateResult{}, nil, errx.Internal("parse velda-container validate output", err)
	}
	if !parsed.OK {
		return parsed, parsed.Meta, nil
	}
	if parsed.SHA256 == "" || parsed.WasmZstdBase64 == "" {
		return parsed, parsed.Meta, errx.Internal("velda-container returned empty artifact", nil)
	}

	wasmZstd, err := base64.StdEncoding.DecodeString(parsed.WasmZstdBase64)
	if err != nil {
		return parsed, parsed.Meta, errx.Internal("decode zstd artifact", err)
	}

	lang = strings.ToLower(strings.TrimSpace(lang))
	if lang == "" {
		lang = "wasm"
	}
	mergedMeta := mergeProvenanceMeta(parsed.Meta, prov)
	if err := s.artifacts.Put(ctx, ArtifactRecord{
		ArtifactMeta: ArtifactMeta{
			SHA256:              parsed.SHA256,
			Language:            lang,
			Meta:                mergedMeta,
			RawSizeBytes:        parsed.RawSizeBytes,
			CompressedSizeBytes: parsed.CompressedSizeBytes,
			CreatedBy:           actor,
		},
		WasmZstd: wasmZstd,
	}); err != nil {
		return parsed, mergedMeta, err
	}
	return parsed, mergedMeta, nil
}

// UploadArtifact accepts a pre-built .wasm binary from UI upload or CI push
// (supports both application/json and multipart/form-data for curl -F CI steps).
func (s *Service) UploadArtifact(c *gin.Context) {
	var (
		rawWasm   []byte
		veldaToml string
		contract  *ContractInput
		limits    *ContainerLimits
		lang      string
		prov      ArtifactProvenance
	)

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
		rawWasm, err = io.ReadAll(io.LimitReader(f, maxWasmUploadBytes+1))
		_ = f.Close()
		if err != nil {
			errx.Write(c, errx.Validation("read_file", err.Error()))
			return
		}
		veldaToml = c.PostForm("velda_toml")
		if hdr, body := strings.TrimSpace(c.PostForm("header")), strings.TrimSpace(c.PostForm("body")); hdr != "" || body != "" {
			contract = &ContractInput{Header: hdr, Body: body}
		}
		lang = c.PostForm("language")
		src := strings.TrimSpace(c.PostForm("source"))
		if src == "" {
			if strings.TrimSpace(c.PostForm("git_repo")) != "" || strings.TrimSpace(c.PostForm("ci_run_url")) != "" {
				src = "ci_push"
			} else {
				src = "upload"
			}
		}
		prov = ArtifactProvenance{
			Source:    src,
			Filename:  filepath.Base(fh.Filename),
			GitRepo:   strings.TrimSpace(c.PostForm("git_repo")),
			GitRef:    strings.TrimSpace(c.PostForm("git_ref")),
			GitCommit: strings.TrimSpace(c.PostForm("git_commit")),
			CIRunURL:  strings.TrimSpace(c.PostForm("ci_run_url")),
		}
	} else {
		var in struct {
			WasmBase64 string           `json:"wasm_base64"`
			Filename   string           `json:"filename"`
			VeldaToml  string           `json:"velda_toml"`
			Contract   *ContractInput   `json:"contract"`
			Limits     *ContainerLimits `json:"limits"`
			Language   string           `json:"language"`
			Source     string           `json:"source"`
			GitRepo    string           `json:"git_repo"`
			GitRef     string           `json:"git_ref"`
			GitCommit  string           `json:"git_commit"`
			CIRunURL   string           `json:"ci_run_url"`
		}
		if err := c.ShouldBindJSON(&in); err != nil {
			errx.Write(c, errx.Validation("invalid_json", err.Error()))
			return
		}
		dec, err := base64.StdEncoding.DecodeString(strings.TrimSpace(in.WasmBase64))
		if err != nil {
			errx.Write(c, errx.Validation("invalid_base64", "invalid base64 wasm_base64: "+err.Error()))
			return
		}
		rawWasm = dec
		veldaToml = in.VeldaToml
		contract = in.Contract
		limits = in.Limits
		lang = in.Language
		src := strings.TrimSpace(in.Source)
		if src == "" {
			if strings.TrimSpace(in.GitRepo) != "" || strings.TrimSpace(in.CIRunURL) != "" {
				src = "ci_push"
			} else {
				src = "upload"
			}
		}
		prov = ArtifactProvenance{
			Source:    src,
			Filename:  filepath.Base(strings.TrimSpace(in.Filename)),
			GitRepo:   strings.TrimSpace(in.GitRepo),
			GitRef:    strings.TrimSpace(in.GitRef),
			GitCommit: strings.TrimSpace(in.GitCommit),
			CIRunURL:  strings.TrimSpace(in.CIRunURL),
		}
		if prov.Filename == "." || prov.Filename == "/" {
			prov.Filename = ""
		}
	}

	actor := c.GetString(middleware.ActorNameContextKey)
	parsed, mergedMeta, err := s.validateAndStoreWasm(c.Request.Context(), rawWasm, veldaToml, contract, limits, lang, prov, actor)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !parsed.OK {
		c.JSON(http.StatusOK, gin.H{"ok": false, "error": parsed.Error})
		return
	}

	c.JSON(http.StatusCreated, gin.H{
		"ok":                    true,
		"sha256":                parsed.SHA256,
		"meta":                  mergedMeta,
		"backend":               parsed.Backend,
		"raw_size_bytes":        parsed.RawSizeBytes,
		"compressed_size_bytes": parsed.CompressedSizeBytes,
		"native_code_bytes":     parsed.NativeCodeBytes,
		"rodata_bytes":          parsed.RodataBytes,
		"linear_memory_bytes":   parsed.LinearMemoryBytes,
		"aot_compile_ms":        parsed.AotCompileMs,
		"stored":                true,
	})
}

func normalizeGitHubRepo(raw string) (string, error) {
	r := strings.TrimSpace(raw)
	r = strings.TrimPrefix(r, "https://github.com/")
	r = strings.TrimPrefix(r, "http://github.com/")
	r = strings.TrimPrefix(r, "github.com/")
	r = strings.TrimSuffix(r, ".git")
	r = strings.Trim(r, "/")
	if !validGitHubRepoRe.MatchString(r) {
		return "", fmt.Errorf("repo must be in 'owner/repo' format, got %q", raw)
	}
	return r, nil
}

// ImportGitHubRelease downloads a pre-built .wasm asset directly from a GitHub Release
// over HTTPS (zero git clone, zero build toolchain, zero sandbox on Control Plane).
func (s *Service) ImportGitHubRelease(c *gin.Context) {
	var in struct {
		Repo           string           `json:"repo"`
		Tag            string           `json:"tag"`
		AssetName      string           `json:"asset_name"`
		ExpectedSHA256 string           `json:"expected_sha256"`
		GitHubToken    string           `json:"github_token"`
		VeldaToml      string           `json:"velda_toml"`
		Contract       *ContractInput   `json:"contract"`
		Limits         *ContainerLimits `json:"limits"`
		Language       string           `json:"language"`
	}
	if err := c.ShouldBindJSON(&in); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	repo, err := normalizeGitHubRepo(in.Repo)
	if err != nil {
		errx.Write(c, errx.Validation("invalid_repo", err.Error()))
		return
	}
	tag := strings.TrimSpace(in.Tag)
	apiBase := strings.TrimRight(s.githubAPIBase, "/")
	var releaseURL string
	if tag == "" || strings.EqualFold(tag, "latest") {
		releaseURL = fmt.Sprintf("%s/repos/%s/releases/latest", apiBase, repo)
	} else {
		releaseURL = fmt.Sprintf("%s/repos/%s/releases/tags/%s", apiBase, repo, url.PathEscape(tag))
	}

	req, err := http.NewRequestWithContext(c.Request.Context(), http.MethodGet, releaseURL, nil)
	if err != nil {
		errx.Write(c, errx.Validation("invalid_request", err.Error()))
		return
	}
	req.Header.Set("Accept", "application/vnd.github+json")
	req.Header.Set("User-Agent", "velda-control-plane")
	if tok := strings.TrimSpace(in.GitHubToken); tok != "" {
		req.Header.Set("Authorization", "Bearer "+tok)
	}
	resp, err := s.httpClient.Do(req)
	if err != nil {
		errx.Write(c, errx.Validation("github_fetch_failed", "failed to query GitHub Release API: "+err.Error()))
		return
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		body, _ := io.ReadAll(io.LimitReader(resp.Body, 512))
		errx.Write(c, errx.Validation("github_release_error", fmt.Sprintf("GitHub API returned HTTP %d: %s", resp.StatusCode, strings.TrimSpace(string(body)))))
		return
	}

	var rel struct {
		TagName string `json:"tag_name"`
		HTMLURL string `json:"html_url"`
		Target  string `json:"target_commitish"`
		Assets  []struct {
			Name               string `json:"name"`
			Size               int64  `json:"size"`
			URL                string `json:"url"`
			BrowserDownloadURL string `json:"browser_download_url"`
		} `json:"assets"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 2*1024*1024)).Decode(&rel); err != nil {
		errx.Write(c, errx.Validation("github_parse_error", err.Error()))
		return
	}

	wantName := strings.TrimSpace(in.AssetName)
	var chosenName, downloadURL string
	var chosenSize int64
	for _, a := range rel.Assets {
		if wantName != "" {
			if a.Name == wantName {
				chosenName, chosenSize = a.Name, a.Size
				if strings.TrimSpace(in.GitHubToken) != "" && a.URL != "" {
					downloadURL = a.URL
				} else {
					downloadURL = a.BrowserDownloadURL
				}
				break
			}
		} else if strings.HasSuffix(strings.ToLower(a.Name), ".wasm") {
			chosenName, chosenSize = a.Name, a.Size
			if strings.TrimSpace(in.GitHubToken) != "" && a.URL != "" {
				downloadURL = a.URL
			} else {
				downloadURL = a.BrowserDownloadURL
			}
			break
		}
	}
	if downloadURL == "" {
		errx.Write(c, errx.Validation("asset_not_found", fmt.Sprintf("no matching .wasm asset found in release %s@%s", repo, rel.TagName)))
		return
	}
	if chosenSize > maxWasmUploadBytes {
		errx.Write(c, errx.Validation("wasm_too_large", fmt.Sprintf("asset %q exceeds 16 MiB limit", chosenName)))
		return
	}

	dlReq, err := http.NewRequestWithContext(c.Request.Context(), http.MethodGet, downloadURL, nil)
	if err != nil {
		errx.Write(c, errx.Validation("invalid_download_url", err.Error()))
		return
	}
	dlReq.Header.Set("User-Agent", "velda-control-plane")
	if tok := strings.TrimSpace(in.GitHubToken); tok != "" {
		dlReq.Header.Set("Authorization", "Bearer "+tok)
		dlReq.Header.Set("Accept", "application/octet-stream")
	}
	dlResp, err := s.httpClient.Do(dlReq)
	if err != nil {
		errx.Write(c, errx.Validation("asset_download_failed", "failed to download release asset: "+err.Error()))
		return
	}
	defer func() { _ = dlResp.Body.Close() }()
	if dlResp.StatusCode != http.StatusOK {
		errx.Write(c, errx.Validation("asset_download_failed", fmt.Sprintf("release asset download returned HTTP %d", dlResp.StatusCode)))
		return
	}
	rawWasm, err := io.ReadAll(io.LimitReader(dlResp.Body, maxWasmUploadBytes+1))
	if err != nil {
		errx.Write(c, errx.Validation("asset_download_failed", err.Error()))
		return
	}
	if len(rawWasm) > maxWasmUploadBytes {
		errx.Write(c, errx.Validation("wasm_too_large", "downloaded .wasm exceeds 16 MiB limit"))
		return
	}

	if wantSHA := strings.ToLower(strings.TrimSpace(in.ExpectedSHA256)); wantSHA != "" {
		sum := sha256.Sum256(rawWasm)
		gotSHA := hex.EncodeToString(sum[:])
		if gotSHA != wantSHA {
			errx.Write(c, errx.Validation("sha256_mismatch", fmt.Sprintf("downloaded asset sha256 %s does not match expected %s", gotSHA, wantSHA)))
			return
		}
	}

	prov := ArtifactProvenance{
		Source:    "github_release",
		Filename:  chosenName,
		GitRepo:   repo,
		GitRef:    rel.TagName,
		GitCommit: rel.Target,
		CIRunURL:  rel.HTMLURL,
	}
	actor := c.GetString(middleware.ActorNameContextKey)
	parsed, mergedMeta, err := s.validateAndStoreWasm(c.Request.Context(), rawWasm, in.VeldaToml, in.Contract, in.Limits, in.Language, prov, actor)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !parsed.OK {
		c.JSON(http.StatusOK, gin.H{"ok": false, "error": parsed.Error})
		return
	}

	c.JSON(http.StatusCreated, gin.H{
		"ok":                    true,
		"sha256":                parsed.SHA256,
		"meta":                  mergedMeta,
		"backend":               parsed.Backend,
		"raw_size_bytes":        parsed.RawSizeBytes,
		"compressed_size_bytes": parsed.CompressedSizeBytes,
		"native_code_bytes":     parsed.NativeCodeBytes,
		"rodata_bytes":          parsed.RodataBytes,
		"linear_memory_bytes":   parsed.LinearMemoryBytes,
		"aot_compile_ms":        parsed.AotCompileMs,
		"stored":                true,
	})
}

func (s *Service) Simulate(c *gin.Context) {
	var in struct {
		ArtifactSHA256  string            `json:"artifact_sha256"`
		WasmBase64      string            `json:"wasm_base64"`
		Contract        *ContractInput    `json:"contract"`
		Limits          *ContainerLimits  `json:"limits"`
		MaxFuel         uint64            `json:"max_fuel"`
		FailMode        string            `json:"fail_mode"`
		Env             map[string]string `json:"env"`
		Phase           string            `json:"phase"`
		BenchIterations int               `json:"bench_iterations"`
		Request         json.RawMessage   `json:"request"`
		Response        json.RawMessage   `json:"response"`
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
	if in.Env == nil {
		in.Env = map[string]string{}
	}

	simIn := map[string]any{
		"limits":           limits,
		"fail_mode":        in.FailMode,
		"env":              in.Env,
		"phase":            in.Phase,
		"bench_iterations": in.BenchIterations,
		"request":          in.Request,
	}
	if len(in.Response) > 0 && string(in.Response) != "null" {
		simIn["response"] = in.Response
	}

	if sha := strings.ToLower(strings.TrimSpace(in.ArtifactSHA256)); sha != "" && strings.TrimSpace(in.WasmBase64) == "" {
		rec, err := s.artifacts.GetBlob(c.Request.Context(), sha)
		if err != nil {
			errx.Write(c, err)
			return
		}
		simIn["wasm_zstd_base64"] = base64.StdEncoding.EncodeToString(rec.WasmZstd)
	} else if b64 := strings.TrimSpace(in.WasmBase64); b64 != "" {
		raw, err := base64.StdEncoding.DecodeString(b64)
		if err != nil {
			errx.Write(c, errx.Validation("invalid_base64", err.Error()))
			return
		}
		patched, err := ensureVeldaMeta(raw, in.Contract)
		if err != nil {
			errx.Write(c, errx.Validation("invalid_contract", err.Error()))
			return
		}
		simIn["wasm_base64"] = base64.StdEncoding.EncodeToString(patched)
	} else {
		errx.Write(c, errx.Validation("missing_input", "provide artifact_sha256 or wasm_base64"))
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
	c.JSON(http.StatusOK, gin.H{
		"sha256":                rec.SHA256,
		"language":              rec.Language,
		"meta":                  rec.Meta,
		"raw_size_bytes":        rec.RawSizeBytes,
		"compressed_size_bytes": rec.CompressedSizeBytes,
		"created_by":            rec.CreatedBy,
		"created_at":            rec.CreatedAt,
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
