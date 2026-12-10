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

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

var validGitHubRepoRe = regexp.MustCompile(`^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$`)

type Service struct {
	repo          *Repository
	containerBin  string
	githubAPIBase string
	httpClient    *http.Client
}

func NewService(repo *Repository) *Service {
	return &Service{
		repo:          repo,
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

type validateOutput struct {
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

func validateSHA256Hex(raw string) (string, error) {
	sha := strings.ToLower(strings.TrimSpace(raw))
	if len(sha) != 64 {
		return "", errx.Validation("invalid_sha256", "sha256 must be 64 lowercase hex characters")
	}
	for i := 0; i < len(sha); i++ {
		c := sha[i]
		if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')) {
			return "", errx.Validation("invalid_sha256", "sha256 must be 64 lowercase hex characters")
		}
	}
	return sha, nil
}

func (s *Service) Upload(ctx context.Context, actor string, req UploadRequest) (UploadResult, error) {
	if len(req.RawWasm) == 0 {
		return UploadResult{}, errx.Validation("empty_wasm", "WebAssembly binary is required")
	}
	if len(req.RawWasm) > maxWasmUploadBytes {
		return UploadResult{}, errx.Validation("wasm_too_large", "WebAssembly binary exceeds 16 MiB limit")
	}

	limits := normalizeContainerLimits(req.Limits)
	contract := req.Contract
	lang := strings.ToLower(strings.TrimSpace(req.Language))

	if strings.TrimSpace(req.VeldaToml) != "" {
		manifest, err := parseVeldaToml(req.VeldaToml)
		if err != nil {
			return UploadResult{}, errx.Validation("invalid_velda_toml", err.Error())
		}
		if manifest.Limits != nil && req.Limits == nil {
			limits = normalizeContainerLimits(manifest.Limits)
		}
		if manifest.Language != "" && lang == "" {
			lang = manifest.Language
		}
		if (contract == nil || (contract.Header == "" && contract.Body == "")) && (manifest.Header != "" || manifest.Body != "") {
			contract = &ContractInput{Header: manifest.Header, Body: manifest.Body}
		}
	}

	patched, err := ensureVeldaMeta(req.RawWasm, contract)
	if err != nil {
		return UploadResult{}, errx.Validation("invalid_contract", err.Error())
	}

	valPayload, _ := json.Marshal(map[string]any{
		"wasm_base64": base64.StdEncoding.EncodeToString(patched),
		"limits":      limits,
	})
	out, err := s.runContainer(ctx, "validate", valPayload)
	if err != nil {
		return UploadResult{}, err
	}

	var parsed validateOutput
	if err := json.Unmarshal(out, &parsed); err != nil {
		return UploadResult{}, errx.Internal("parse velda-container validate output", err)
	}
	if !parsed.OK {
		return UploadResult{OK: false, Error: parsed.Error}, nil
	}
	if parsed.SHA256 == "" || parsed.WasmZstdBase64 == "" {
		return UploadResult{}, errx.Internal("velda-container returned empty artifact", nil)
	}

	wasmZstd, err := base64.StdEncoding.DecodeString(parsed.WasmZstdBase64)
	if err != nil {
		return UploadResult{}, errx.Internal("decode zstd artifact", err)
	}
	if lang == "" {
		lang = "wasm"
	}
	mergedMeta := mergeProvenanceMeta(parsed.Meta, req.Provenance)
	if err := s.repo.Put(ctx, ArtifactRecord{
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
		return UploadResult{}, err
	}

	return UploadResult{
		OK:                  true,
		SHA256:              parsed.SHA256,
		Meta:                mergedMeta,
		Backend:             parsed.Backend,
		RawSizeBytes:        parsed.RawSizeBytes,
		CompressedSizeBytes: parsed.CompressedSizeBytes,
		NativeCodeBytes:     parsed.NativeCodeBytes,
		RodataBytes:         parsed.RodataBytes,
		LinearMemoryBytes:   parsed.LinearMemoryBytes,
		AotCompileMs:        parsed.AotCompileMs,
		Stored:              true,
	}, nil
}

func (s *Service) ImportGitHubRelease(ctx context.Context, actor string, in ImportReleaseRequest) (UploadResult, error) {
	repo, err := normalizeGitHubRepo(in.Repo)
	if err != nil {
		return UploadResult{}, errx.Validation("invalid_repo", err.Error())
	}
	tag := strings.TrimSpace(in.Tag)
	apiBase := strings.TrimRight(s.githubAPIBase, "/")
	var releaseURL string
	if tag == "" || strings.EqualFold(tag, "latest") {
		releaseURL = fmt.Sprintf("%s/repos/%s/releases/latest", apiBase, repo)
	} else {
		releaseURL = fmt.Sprintf("%s/repos/%s/releases/tags/%s", apiBase, repo, url.PathEscape(tag))
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodGet, releaseURL, nil)
	if err != nil {
		return UploadResult{}, errx.Validation("invalid_request", err.Error())
	}
	req.Header.Set("Accept", "application/vnd.github+json")
	req.Header.Set("User-Agent", "velda-control-plane")
	if tok := strings.TrimSpace(in.GitHubToken); tok != "" {
		req.Header.Set("Authorization", "Bearer "+tok)
	}
	resp, err := s.httpClient.Do(req)
	if err != nil {
		return UploadResult{}, errx.Validation("github_fetch_failed", "failed to query GitHub Release API: "+err.Error())
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		body, _ := io.ReadAll(io.LimitReader(resp.Body, 512))
		return UploadResult{}, errx.Validation("github_release_error", fmt.Sprintf("GitHub API returned HTTP %d: %s", resp.StatusCode, strings.TrimSpace(string(body))))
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
		return UploadResult{}, errx.Validation("github_parse_error", err.Error())
	}

	wantName := strings.TrimSpace(in.AssetName)
	var chosenName, downloadURL string
	var chosenSize int64
	for _, a := range rel.Assets {
		match := (wantName != "" && a.Name == wantName) || (wantName == "" && strings.HasSuffix(strings.ToLower(a.Name), ".wasm"))
		if !match {
			continue
		}
		chosenName, chosenSize = a.Name, a.Size
		if strings.TrimSpace(in.GitHubToken) != "" && a.URL != "" {
			downloadURL = a.URL
		} else {
			downloadURL = a.BrowserDownloadURL
		}
		break
	}
	if downloadURL == "" {
		return UploadResult{}, errx.Validation("asset_not_found", fmt.Sprintf("no matching .wasm asset found in release %s@%s", repo, rel.TagName))
	}
	if chosenSize > maxWasmUploadBytes {
		return UploadResult{}, errx.Validation("wasm_too_large", fmt.Sprintf("asset %q exceeds 16 MiB limit", chosenName))
	}

	dlReq, err := http.NewRequestWithContext(ctx, http.MethodGet, downloadURL, nil)
	if err != nil {
		return UploadResult{}, errx.Validation("invalid_download_url", err.Error())
	}
	dlReq.Header.Set("User-Agent", "velda-control-plane")
	if tok := strings.TrimSpace(in.GitHubToken); tok != "" {
		dlReq.Header.Set("Authorization", "Bearer "+tok)
		dlReq.Header.Set("Accept", "application/octet-stream")
	}
	dlResp, err := s.httpClient.Do(dlReq)
	if err != nil {
		return UploadResult{}, errx.Validation("asset_download_failed", "failed to download release asset: "+err.Error())
	}
	defer func() { _ = dlResp.Body.Close() }()
	if dlResp.StatusCode != http.StatusOK {
		return UploadResult{}, errx.Validation("asset_download_failed", fmt.Sprintf("release asset download returned HTTP %d", dlResp.StatusCode))
	}
	rawWasm, err := io.ReadAll(io.LimitReader(dlResp.Body, maxWasmUploadBytes+1))
	if err != nil {
		return UploadResult{}, errx.Validation("asset_download_failed", err.Error())
	}
	if len(rawWasm) > maxWasmUploadBytes {
		return UploadResult{}, errx.Validation("wasm_too_large", "downloaded .wasm exceeds 16 MiB limit")
	}

	if wantSHA := strings.ToLower(strings.TrimSpace(in.ExpectedSHA256)); wantSHA != "" {
		sum := sha256.Sum256(rawWasm)
		gotSHA := hex.EncodeToString(sum[:])
		if gotSHA != wantSHA {
			return UploadResult{}, errx.Validation("sha256_mismatch", fmt.Sprintf("downloaded asset sha256 %s does not match expected %s", gotSHA, wantSHA))
		}
	}

	return s.Upload(ctx, actor, UploadRequest{
		RawWasm:   rawWasm,
		VeldaToml: in.VeldaToml,
		Contract:  in.Contract,
		Limits:    in.Limits,
		Language:  in.Language,
		Provenance: ArtifactProvenance{
			Source:    "github_release",
			Filename:  chosenName,
			GitRepo:   repo,
			GitRef:    rel.TagName,
			GitCommit: rel.Target,
			CIRunURL:  rel.HTMLURL,
		},
	})
}

func (s *Service) Simulate(ctx context.Context, in SimulateRequest) (map[string]any, error) {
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
		rec, err := s.repo.GetBlob(ctx, sha)
		if err != nil {
			return nil, err
		}
		simIn["wasm_zstd_base64"] = base64.StdEncoding.EncodeToString(rec.WasmZstd)
	} else if b64 := strings.TrimSpace(in.WasmBase64); b64 != "" {
		raw, err := base64.StdEncoding.DecodeString(b64)
		if err != nil {
			return nil, errx.Validation("invalid_base64", err.Error())
		}
		patched, err := ensureVeldaMeta(raw, in.Contract)
		if err != nil {
			return nil, errx.Validation("invalid_contract", err.Error())
		}
		simIn["wasm_base64"] = base64.StdEncoding.EncodeToString(patched)
	} else {
		return nil, errx.Validation("missing_input", "provide artifact_sha256 or wasm_base64")
	}

	payload, _ := json.Marshal(simIn)
	out, err := s.runContainer(ctx, "simulate", payload)
	if err != nil {
		return nil, err
	}

	var parsed map[string]any
	if err := json.Unmarshal(out, &parsed); err != nil {
		return nil, errx.Internal("parse simulate output", err)
	}
	delete(parsed, "wasm_zstd_base64")
	return parsed, nil
}

func (s *Service) List(ctx context.Context, limit int) ([]ArtifactMeta, error) {
	return s.repo.List(ctx, limit)
}

func (s *Service) Get(ctx context.Context, rawSHA string) (ArtifactRecord, error) {
	sha, err := validateSHA256Hex(rawSHA)
	if err != nil {
		return ArtifactRecord{}, err
	}
	return s.repo.GetBlob(ctx, sha)
}

func (s *Service) Delete(ctx context.Context, rawSHA string) (string, error) {
	sha, err := validateSHA256Hex(rawSHA)
	if err != nil {
		return "", err
	}
	if err := s.repo.Delete(ctx, sha); err != nil {
		return "", err
	}
	return sha, nil
}
