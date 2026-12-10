package container

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

type BuildRecord struct {
	ID             string     `json:"id"`
	SourceType     string     `json:"source_type"`
	Language       string     `json:"language"`
	GitRepo        string     `json:"git_repo,omitempty"`
	GitRef         string     `json:"git_ref,omitempty"`
	GitCommitSHA   string     `json:"git_commit_sha,omitempty"`
	RootDir        string     `json:"root_dir,omitempty"`
	BuildCmd       string     `json:"build_cmd,omitempty"`
	Status         string     `json:"status"`
	ArtifactSHA256 string     `json:"artifact_sha256,omitempty"`
	BuildLog       string     `json:"build_log,omitempty"`
	Error          string     `json:"error,omitempty"`
	CreatedBy      string     `json:"created_by"`
	CreatedAt      time.Time  `json:"created_at"`
	FinishedAt     *time.Time `json:"finished_at,omitempty"`
}

type BuildRepository struct {
	store *db.Store
}

func NewBuildRepository(store *db.Store) *BuildRepository {
	return &BuildRepository{store: store}
}

func (r *BuildRepository) Create(ctx context.Context, rec BuildRecord) error {
	_, err := r.store.Exec(ctx, `
		INSERT INTO container_builds (
			id, source_type, language, git_repo, git_ref, git_commit_sha,
			root_dir, build_cmd, status, artifact_sha256, build_log, error, created_by
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
	`, rec.ID, rec.SourceType, rec.Language, rec.GitRepo, rec.GitRef, rec.GitCommitSHA,
		rec.RootDir, rec.BuildCmd, rec.Status, rec.ArtifactSHA256, rec.BuildLog, rec.Error, rec.CreatedBy)
	if err != nil {
		return errx.Internal("create container build", err)
	}
	return nil
}

func (r *BuildRepository) UpdateStatus(ctx context.Context, id, status, commitSHA, artifactSHA, buildLog, errMsg string, finished bool) error {
	if finished {
		now := time.Now().UTC()
		_, err := r.store.Exec(ctx, `
			UPDATE container_builds
			SET status = ?, git_commit_sha = COALESCE(NULLIF(?, ''), git_commit_sha),
			    artifact_sha256 = ?, build_log = ?, error = ?, finished_at = ?
			WHERE id = ?
		`, status, commitSHA, artifactSHA, buildLog, errMsg, now, id)
		return err
	}
	_, err := r.store.Exec(ctx, `
		UPDATE container_builds
		SET status = ?, git_commit_sha = COALESCE(NULLIF(?, ''), git_commit_sha),
		    build_log = ?, error = ?
		WHERE id = ?
	`, status, commitSHA, buildLog, errMsg, id)
	return err
}

func (r *BuildRepository) Get(ctx context.Context, id string) (BuildRecord, error) {
	var rec BuildRecord
	var finished sql.NullTime
	err := r.store.QueryRow(ctx, `
		SELECT id, source_type, language, git_repo, git_ref, git_commit_sha,
		       root_dir, build_cmd, status, artifact_sha256, build_log, error,
		       created_by, created_at, finished_at
		FROM container_builds
		WHERE id = ?
	`, id).Scan(
		&rec.ID, &rec.SourceType, &rec.Language, &rec.GitRepo, &rec.GitRef, &rec.GitCommitSHA,
		&rec.RootDir, &rec.BuildCmd, &rec.Status, &rec.ArtifactSHA256, &rec.BuildLog, &rec.Error,
		&rec.CreatedBy, db.ScanTime(&rec.CreatedAt), &finished,
	)
	if errors.Is(err, sql.ErrNoRows) {
		return BuildRecord{}, errx.NotFound("container_build", id)
	}
	if err != nil {
		return BuildRecord{}, errx.Internal("get container build", err)
	}
	if finished.Valid {
		t := finished.Time.UTC()
		rec.FinishedAt = &t
	}
	return rec, nil
}

func (r *BuildRepository) List(ctx context.Context, limit int) ([]BuildRecord, error) {
	if limit <= 0 || limit > 200 {
		limit = 50
	}
	rows, err := r.store.Query(ctx, `
		SELECT id, source_type, language, git_repo, git_ref, git_commit_sha,
		       root_dir, build_cmd, status, artifact_sha256, error,
		       created_by, created_at, finished_at
		FROM container_builds
		ORDER BY created_at DESC
		LIMIT ?
	`, limit)
	if err != nil {
		return nil, errx.Internal("list container builds", err)
	}
	defer func() { _ = rows.Close() }()

	out := []BuildRecord{}
	for rows.Next() {
		var rec BuildRecord
		var finished sql.NullTime
		if err := rows.Scan(
			&rec.ID, &rec.SourceType, &rec.Language, &rec.GitRepo, &rec.GitRef, &rec.GitCommitSHA,
			&rec.RootDir, &rec.BuildCmd, &rec.Status, &rec.ArtifactSHA256, &rec.Error,
			&rec.CreatedBy, db.ScanTime(&rec.CreatedAt), &finished,
		); err != nil {
			return nil, errx.Internal("scan container build", err)
		}
		if finished.Valid {
			t := finished.Time.UTC()
			rec.FinishedAt = &t
		}
		out = append(out, rec)
	}
	return out, nil
}

type UploadBuildRequest struct {
	Language     string           `json:"language"`
	Filename     string           `json:"filename"`
	FileBase64   string           `json:"file_base64"`
	RootDir      string           `json:"root_dir"`
	BuildCmd     string           `json:"build_cmd"`
	ArtifactPath string           `json:"artifact_path"`
	Contract     *ContractInput   `json:"contract"`
	Limits       *ContainerLimits `json:"limits"`
}

type GitHubBuildRequest struct {
	RepoURL      string           `json:"repo_url"`
	Ref          string           `json:"ref"`
	RootDir      string           `json:"root_dir"`
	Language     string           `json:"language"`
	GitHubToken  string           `json:"github_token"`
	BuildCmd     string           `json:"build_cmd"`
	ArtifactPath string           `json:"artifact_path"`
	Contract     *ContractInput   `json:"contract"`
	Limits       *ContainerLimits `json:"limits"`
}

func (s *Service) ListBuilds(c *gin.Context) {
	if s.builds == nil {
		c.JSON(http.StatusOK, gin.H{"items": []BuildRecord{}, "total": 0})
		return
	}
	items, err := s.builds.List(c.Request.Context(), 50)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (s *Service) GetBuild(c *gin.Context) {
	if s.builds == nil {
		errx.Write(c, errx.NotFound("container_build", c.Param("id")))
		return
	}
	rec, err := s.builds.Get(c.Request.Context(), strings.TrimSpace(c.Param("id")))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, rec)
}

func (s *Service) SubmitUploadBuild(c *gin.Context) {
	if s.builds == nil {
		errx.Write(c, errx.Internal("build repository not configured", nil))
		return
	}
	var req UploadBuildRequest
	if err := c.ShouldBindJSON(&req); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	if strings.TrimSpace(req.FileBase64) == "" {
		errx.Write(c, errx.Validation("missing_file", "file_base64 is required"))
		return
	}
	rawFile, err := base64.StdEncoding.DecodeString(strings.TrimSpace(req.FileBase64))
	if err != nil {
		errx.Write(c, errx.Validation("invalid_base64", "file_base64 is not valid base64: "+err.Error()))
		return
	}
	if len(rawFile) == 0 || len(rawFile) > maxArchiveRawBytes {
		errx.Write(c, errx.Validation("file_size", fmt.Sprintf("upload size must be between 1 and %d bytes", maxArchiveRawBytes)))
		return
	}
	lang := strings.ToLower(strings.TrimSpace(req.Language))
	if lang == "" {
		lang = inferLanguageFromFilename(req.Filename, rawFile)
	}
	actor := c.GetString(middleware.ActorNameContextKey)
	rec := BuildRecord{
		ID:         errx.NewUUIDv7(),
		SourceType: "upload",
		Language:   lang,
		RootDir:    cleanRelSubDir(req.RootDir),
		BuildCmd:   strings.TrimSpace(req.BuildCmd),
		Status:     "queued",
		CreatedBy:  actor,
		CreatedAt:  time.Now().UTC(),
	}
	if err := s.builds.Create(c.Request.Context(), rec); err != nil {
		errx.Write(c, err)
		return
	}
	go s.runUploadBuildJob(rec, req, rawFile)
	c.JSON(http.StatusAccepted, rec)
}

func (s *Service) SubmitGitHubBuild(c *gin.Context) {
	if s.builds == nil {
		errx.Write(c, errx.Internal("build repository not configured", nil))
		return
	}
	var req GitHubBuildRequest
	if err := c.ShouldBindJSON(&req); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	repoURL := strings.TrimSpace(req.RepoURL)
	if err := validateGitRepoURL(repoURL); err != nil {
		errx.Write(c, errx.Validation("invalid_repo_url", err.Error()))
		return
	}
	lang := strings.ToLower(strings.TrimSpace(req.Language))
	if lang == "" {
		lang = "rust"
	}
	actor := c.GetString(middleware.ActorNameContextKey)
	rec := BuildRecord{
		ID:         errx.NewUUIDv7(),
		SourceType: "github",
		Language:   lang,
		GitRepo:    repoURL,
		GitRef:     strings.TrimSpace(req.Ref),
		RootDir:    cleanRelSubDir(req.RootDir),
		BuildCmd:   strings.TrimSpace(req.BuildCmd),
		Status:     "queued",
		CreatedBy:  actor,
		CreatedAt:  time.Now().UTC(),
	}
	if err := s.builds.Create(c.Request.Context(), rec); err != nil {
		errx.Write(c, err)
		return
	}
	go s.runGitHubBuildJob(rec, req)
	c.JSON(http.StatusAccepted, rec)
}

func validateGitRepoURL(raw string) error {
	if raw == "" || len(raw) > 512 {
		return errors.New("repo_url is required")
	}
	if strings.ContainsAny(raw, " \t\r\n") {
		return errors.New("repo_url must not contain whitespace")
	}
	if strings.HasPrefix(raw, "https://") {
		return nil
	}
	if os.Getenv("VELDA_ALLOW_LOCAL_GIT_CLONE") == "1" && (strings.HasPrefix(raw, "file://") || strings.HasPrefix(raw, "/")) {
		return nil
	}
	return errors.New("repo_url must use https:// (e.g. https://github.com/owner/repo)")
}

func inferLanguageFromFilename(filename string, raw []byte) string {
	if len(raw) >= 4 && bytes.Equal(raw[:4], []byte{0x00, 0x61, 0x73, 0x6d}) {
		return "wasm_binary"
	}
	lower := strings.ToLower(strings.TrimSpace(filename))
	switch {
	case strings.HasSuffix(lower, ".wasm"):
		return "wasm_binary"
	case strings.HasSuffix(lower, ".rs"):
		return "rust"
	case strings.HasSuffix(lower, ".wat"):
		return "wat"
	case strings.HasSuffix(lower, ".c"):
		return "c"
	case strings.HasSuffix(lower, ".zig"):
		return "zig"
	case strings.HasSuffix(lower, ".go"):
		return "tinygo"
	case strings.HasSuffix(lower, ".ts"):
		return "assemblyscript"
	default:
		return "rust"
	}
}

func (s *Service) runUploadBuildJob(rec BuildRecord, req UploadBuildRequest, rawFile []byte) {
	s.buildSem <- struct{}{}
	defer func() { <-s.buildSem }()

	ctx, cancel := context.WithTimeout(context.Background(), 150*time.Second)
	defer cancel()
	_ = s.builds.UpdateStatus(ctx, rec.ID, "building", "", "", "[velda-builder] starting upload build...\n", "", false)

	// Fast path 1: pre-compiled binary (.wasm magic)
	if len(rawFile) >= 4 && bytes.Equal(rawFile[:4], []byte{0x00, 0x61, 0x73, 0x6d}) {
		sha, logOut, err := s.finalizeAndStoreWasm(ctx, rawFile, req.Contract, req.Limits, "wasm_binary", "", rec.CreatedBy, "[velda-builder] detected pre-compiled binary artifact\n")
		if err != nil {
			_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", "", "", logOut, err.Error(), true)
			return
		}
		_ = s.builds.UpdateStatus(ctx, rec.ID, "succeeded", "", sha, logOut, "", true)
		return
	}

	// Fast path 2: single source file (not an archive)
	lower := strings.ToLower(strings.TrimSpace(req.Filename))
	isArchive := strings.HasSuffix(lower, ".tar.gz") ||
		strings.HasSuffix(lower, ".tgz") ||
		strings.HasSuffix(lower, ".tar") ||
		strings.HasSuffix(lower, ".zip") ||
		(len(rawFile) >= 4 && bytes.Equal(rawFile[:4], []byte{'P', 'K', 3, 4})) ||
		(len(rawFile) >= 2 && rawFile[0] == 0x1f && rawFile[1] == 0x8b)

	if !isArchive && strings.TrimSpace(req.BuildCmd) == "" {
		srcText := string(rawFile)
		if req.Contract != nil && !strings.Contains(srcText, "#velda.header.") {
			hdr := strings.TrimSpace(req.Contract.Header)
			body := strings.TrimSpace(req.Contract.Body)
			if hdr != "" && body != "" {
				if !strings.Contains(hdr, "(") {
					hdr += "()"
				}
				if !strings.Contains(body, "(") {
					body += "()"
				}
				prefix := "//"
				if rec.Language == "wat" {
					prefix = ";;"
				}
				srcText = fmt.Sprintf("%s #velda.header.%s\n%s #velda.body.%s\n%s", prefix, hdr, prefix, body, srcText)
			}
		}
		limits := normalizeContainerLimits(req.Limits)
		compiled, err := compileSourceToWasm(rec.Language, srcText, limits)
		if err != nil {
			_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", "", "", "[velda-builder] single-file compile failed\n", err.Error(), true)
			return
		}
		sha, logOut, err := s.finalizeAndStoreWasm(ctx, compiled, req.Contract, &limits, rec.Language, srcText, rec.CreatedBy, "[velda-builder] compiled single source file\n")
		if err != nil {
			_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", "", "", logOut, err.Error(), true)
			return
		}
		_ = s.builds.UpdateStatus(ctx, rec.ID, "succeeded", "", sha, logOut, "", true)
		return
	}

	tmpDir, err := os.MkdirTemp("", "velda-build-upload-*")
	if err != nil {
		_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", "", "", "", "create temp workspace: "+err.Error(), true)
		return
	}
	defer func() { _ = os.RemoveAll(tmpDir) }()

	if err := extractArchiveSafely(req.Filename, rawFile, tmpDir); err != nil {
		_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", "", "", "[velda-builder] archive extraction rejected\n", err.Error(), true)
		return
	}
	s.executeProjectBuild(ctx, rec, tmpDir, req.RootDir, req.BuildCmd, req.ArtifactPath, req.Contract, req.Limits, "")
}

func (s *Service) runGitHubBuildJob(rec BuildRecord, req GitHubBuildRequest) {
	s.buildSem <- struct{}{}
	defer func() { <-s.buildSem }()

	ctx, cancel := context.WithTimeout(context.Background(), 180*time.Second)
	defer cancel()
	_ = s.builds.UpdateStatus(ctx, rec.ID, "building", "", "", "[velda-builder] cloning repository...\n", "", false)

	tmpDir, err := os.MkdirTemp("", "velda-build-git-*")
	if err != nil {
		_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", "", "", "", "create temp workspace: "+err.Error(), true)
		return
	}
	defer func() { _ = os.RemoveAll(tmpDir) }()

	cloneDir := filepath.Join(tmpDir, "repo")
	cloneArgs := []string{"clone", "--depth", "1"}
	if ref := strings.TrimSpace(req.Ref); ref != "" {
		cloneArgs = append(cloneArgs, "--branch", ref, "--single-branch")
	}
	if tok := strings.TrimSpace(req.GitHubToken); tok != "" {
		basic := base64.StdEncoding.EncodeToString([]byte("x-access-token:" + tok))
		cloneArgs = append([]string{"-c", "http.extraHeader=Authorization: Basic " + basic}, cloneArgs...)
	}
	cloneArgs = append(cloneArgs, strings.TrimSpace(req.RepoURL), cloneDir)

	cloneCtx, cloneCancel := context.WithTimeout(ctx, 45*time.Second)
	cmd := exec.CommandContext(cloneCtx, "git", cloneArgs...)
	cmd.Env = []string{
		"PATH=/usr/local/bin:/usr/bin:/bin",
		"HOME=" + tmpDir,
		"GIT_TERMINAL_PROMPT=0",
	}
	var cloneOut bytes.Buffer
	cmd.Stdout = &limitedBuffer{buf: &cloneOut, max: 16 * 1024}
	cmd.Stderr = &limitedBuffer{buf: &cloneOut, max: 16 * 1024}
	cloneErr := cmd.Run()
	cloneCancel()

	sanitizedOut := cloneOut.String()
	if tok := strings.TrimSpace(req.GitHubToken); tok != "" {
		sanitizedOut = strings.ReplaceAll(sanitizedOut, tok, "***")
	}
	if cloneErr != nil {
		_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", "", "", "[velda-builder] git clone output:\n"+sanitizedOut, "git clone failed: "+cloneErr.Error(), true)
		return
	}

	commitSHA := ""
	if revOut, err := exec.CommandContext(ctx, "git", "-C", cloneDir, "rev-parse", "HEAD").Output(); err == nil {
		commitSHA = strings.TrimSpace(string(revOut))
	}
	_ = os.RemoveAll(filepath.Join(cloneDir, ".git"))
	_ = s.builds.UpdateStatus(ctx, rec.ID, "building", commitSHA, "", fmt.Sprintf("[velda-builder] cloned commit %s; entering 6-layer bwrap sandbox...\n", commitSHA), "", false)

	s.executeProjectBuild(ctx, rec, cloneDir, req.RootDir, req.BuildCmd, req.ArtifactPath, req.Contract, req.Limits, commitSHA)
}

func (s *Service) executeProjectBuild(
	ctx context.Context,
	rec BuildRecord,
	workDir string,
	rootDir string,
	reqBuildCmd string,
	reqArtifactPath string,
	reqContract *ContractInput,
	reqLimits *ContainerLimits,
	commitSHA string,
) {
	var logBuf strings.Builder
	if commitSHA != "" {
		fmt.Fprintf(&logBuf, "[velda-builder] commit=%s\n", commitSHA)
	}

	subDir := cleanRelSubDir(rootDir)
	if subDir == "" {
		// Auto-descend single top-level directory common in tarballs/zips.
		if entries, err := os.ReadDir(workDir); err == nil {
			var dirs []string
			for _, e := range entries {
				if e.IsDir() && !strings.HasPrefix(e.Name(), ".") {
					dirs = append(dirs, e.Name())
				}
			}
			if len(dirs) == 1 && len(entries) == 1 {
				subDir = dirs[0]
			}
		}
	}
	projectDir := workDir
	if subDir != "" {
		projectDir = filepath.Join(workDir, subDir)
	}

	var manifest VeldaManifest
	if rawToml, err := os.ReadFile(filepath.Join(projectDir, "velda.toml")); err == nil {
		parsed, err := parseVeldaToml(string(rawToml))
		if err != nil {
			_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", commitSHA, "", logBuf.String(), err.Error(), true)
			return
		}
		manifest = parsed
		logBuf.WriteString("[velda-builder] loaded velda.toml manifest\n")
	}

	lang := strings.ToLower(strings.TrimSpace(rec.Language))
	if manifest.Language != "" {
		lang = manifest.Language
	}
	contract := reqContract
	if contract == nil && (manifest.Header != "" || manifest.Body != "") {
		contract = &ContractInput{Header: manifest.Header, Body: manifest.Body}
	}
	limits := reqLimits
	if limits == nil && manifest.Limits != nil {
		limits = manifest.Limits
	}
	normLimits := normalizeContainerLimits(limits)

	buildCmd := strings.TrimSpace(reqBuildCmd)
	if buildCmd == "" {
		buildCmd = manifest.BuildCmd
	}
	artifactPath := strings.TrimSpace(reqArtifactPath)
	if artifactPath == "" {
		artifactPath = manifest.ArtifactPath
	}

	// Single-file project without Cargo.toml or custom build command: use direct Velda SDK compiler.
	if buildCmd == "" {
		if entrySrc, entryFile := findDirectEntrySource(projectDir, lang, manifest.Entry); entrySrc != "" {
			fmt.Fprintf(&logBuf, "[velda-builder] compiling entry %s (%s)\n", entryFile, lang)
			if contract != nil && !strings.Contains(entrySrc, "#velda.header.") {
				hdr := contract.Header
				body := contract.Body
				if !strings.Contains(hdr, "(") {
					hdr += "()"
				}
				if !strings.Contains(body, "(") {
					body += "()"
				}
				prefix := "//"
				if lang == "wat" {
					prefix = ";;"
				}
				entrySrc = fmt.Sprintf("%s #velda.header.%s\n%s #velda.body.%s\n%s", prefix, hdr, prefix, body, entrySrc)
			}
			compiled, err := compileSourceToWasm(lang, entrySrc, normLimits)
			if err != nil {
				_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", commitSHA, "", logBuf.String(), err.Error(), true)
				return
			}
			sha, finalLog, err := s.finalizeAndStoreWasm(ctx, compiled, contract, &normLimits, lang, entrySrc, rec.CreatedBy, logBuf.String())
			if err != nil {
				_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", commitSHA, "", finalLog, err.Error(), true)
				return
			}
			_ = s.builds.UpdateStatus(ctx, rec.ID, "succeeded", commitSHA, sha, finalLog, "", true)
			return
		}

		// Default sandboxed build commands for multi-file projects
		switch lang {
		case "rust":
			if _, err := os.Stat(filepath.Join(projectDir, "build.rs")); err == nil {
				_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", commitSHA, "", logBuf.String(), "strict build policy rejects build.rs unless explicitly overridden with build_cmd", true)
				return
			}
			buildCmd = "cargo build --target wasm32-unknown-unknown --release --offline"
		case "zig":
			entry := manifest.Entry
			if entry == "" {
				entry = "src/main.zig"
			}
			buildCmd = fmt.Sprintf("zig build-lib %s -target wasm32-freestanding -O ReleaseSmall -fno-entry -rdynamic -femit-bin=/work/out.wasm", entry)
		case "c":
			entry := manifest.Entry
			if entry == "" {
				entry = "main.c"
			}
			buildCmd = fmt.Sprintf("clang --target=wasm32 -O2 -nostdlib -Wl,--no-entry -Wl,--export-dynamic -Wl,--allow-undefined -o /work/out.wasm %s", entry)
		case "tinygo":
			buildCmd = "tinygo build -target=wasm-unknown -no-debug -o /work/out.wasm ."
		default:
			_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", commitSHA, "", logBuf.String(), fmt.Sprintf("provide build_cmd or velda.toml for language %q", lang), true)
			return
		}
	}

	fmt.Fprintf(&logBuf, "[velda-builder] running in 6-layer bwrap sandbox (offline, cap-drop ALL, clean env): %s\n", buildCmd)
	sbRes, err := runInSandbox(ctx, workDir, subDir, buildCmd, 90*time.Second)
	if sbRes.Output != "" {
		logBuf.WriteString(sbRes.Output)
		if !strings.HasSuffix(sbRes.Output, "\n") {
			logBuf.WriteByte('\n')
		}
	}
	if err != nil {
		_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", commitSHA, "", logBuf.String(), err.Error(), true)
		return
	}
	fmt.Fprintf(&logBuf, "[velda-builder] sandbox command exited 0 in %dms\n", sbRes.Duration.Milliseconds())

	wasmFile, err := locateBuiltWasm(workDir, projectDir, artifactPath)
	if err != nil {
		_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", commitSHA, "", logBuf.String(), err.Error(), true)
		return
	}
	wasmBytes, err := os.ReadFile(wasmFile)
	if err != nil {
		_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", commitSHA, "", logBuf.String(), "read built artifact: "+err.Error(), true)
		return
	}
	fmt.Fprintf(&logBuf, "[velda-builder] located compiled binary (%d bytes)\n", len(wasmBytes))

	sha, finalLog, err := s.finalizeAndStoreWasm(ctx, wasmBytes, contract, &normLimits, lang, "", rec.CreatedBy, logBuf.String())
	if err != nil {
		_ = s.builds.UpdateStatus(ctx, rec.ID, "failed", commitSHA, "", finalLog, err.Error(), true)
		return
	}
	_ = s.builds.UpdateStatus(ctx, rec.ID, "succeeded", commitSHA, sha, finalLog, "", true)
}

func findDirectEntrySource(projectDir, lang, explicitEntry string) (string, string) {
	if _, err := os.Stat(filepath.Join(projectDir, "Cargo.toml")); err == nil && lang == "rust" {
		return "", ""
	}
	candidates := []string{}
	if explicitEntry != "" {
		candidates = append(candidates, explicitEntry)
	}
	switch lang {
	case "rust":
		candidates = append(candidates, "plugin.rs", "main.rs", "lib.rs", "src/lib.rs", "src/main.rs")
	case "wat":
		candidates = append(candidates, "plugin.wat", "main.wat")
	case "c":
		candidates = append(candidates, "plugin.c", "main.c")
	case "zig":
		candidates = append(candidates, "plugin.zig", "main.zig", "src/main.zig")
	}
	for _, rel := range candidates {
		full, err := safeJoinUnder(projectDir, rel)
		if err != nil {
			continue
		}
		if b, err := os.ReadFile(full); err == nil && len(b) > 0 {
			return string(b), rel
		}
	}
	return "", ""
}

func locateBuiltWasm(workDir, projectDir, explicitPath string) (string, error) {
	if explicitPath != "" {
		for _, base := range []string{projectDir, workDir} {
			if p, err := safeJoinUnder(base, explicitPath); err == nil {
				if st, err := os.Stat(p); err == nil && !st.IsDir() {
					return p, nil
				}
			}
		}
		return "", fmt.Errorf("artifact_path %q not found after build", explicitPath)
	}
	for _, p := range []string{
		filepath.Join(workDir, "out.wasm"),
		filepath.Join(projectDir, "out.wasm"),
	} {
		if st, err := os.Stat(p); err == nil && !st.IsDir() {
			return p, nil
		}
	}
	var found string
	searchRoots := []string{
		filepath.Join(workDir, "target", "wasm32-unknown-unknown", "release"),
		projectDir,
		workDir,
	}
	for _, root := range searchRoots {
		_ = filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
			if err != nil || d.IsDir() || found != "" {
				return nil
			}
			if strings.HasSuffix(strings.ToLower(d.Name()), ".wasm") && !strings.Contains(p, "/deps/") {
				found = p
			}
			return nil
		})
		if found != "" {
			return found, nil
		}
	}
	return "", errors.New("no compiled binary artifact found after build; set artifact_path in velda.toml or build request")
}

func (s *Service) finalizeAndStoreWasm(
	ctx context.Context,
	rawWasm []byte,
	contract *ContractInput,
	limits *ContainerLimits,
	lang string,
	source string,
	actor string,
	priorLog string,
) (string, string, error) {
	var logBuf strings.Builder
	logBuf.WriteString(priorLog)

	finalWasm, err := ensureVeldaMeta(rawWasm, contract)
	if err != nil {
		return "", logBuf.String(), err
	}
	normLimits := normalizeContainerLimits(limits)
	valPayload, _ := json.Marshal(map[string]any{
		"wasm_base64": base64.StdEncoding.EncodeToString(finalWasm),
		"limits":      normLimits,
	})
	out, err := s.runContainer(ctx, "validate", valPayload)
	if err != nil {
		return "", logBuf.String(), err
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
		WasmZstdBase64      string          `json:"wasm_zstd_base64"`
	}
	if err := json.Unmarshal(out, &parsed); err != nil {
		return "", logBuf.String(), fmt.Errorf("parse velda-container validate output: %w", err)
	}
	if !parsed.OK {
		return "", logBuf.String(), fmt.Errorf("velda-container validation failed: %s", parsed.Error)
	}
	wasmZstd, err := base64.StdEncoding.DecodeString(parsed.WasmZstdBase64)
	if err != nil {
		return "", logBuf.String(), fmt.Errorf("decode zstd artifact: %w", err)
	}
	var sourceZstd []byte
	if source != "" {
		if enc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault)); err == nil {
			sourceZstd = enc.EncodeAll([]byte(source), nil)
			_ = enc.Close()
		}
	}
	if err := s.artifacts.Put(ctx, ArtifactRecord{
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
		return "", logBuf.String(), err
	}
	fmt.Fprintf(&logBuf, "[velda-builder] validated (%s, native=%dB, zstd=%dB) -> artifact %s\n",
		parsed.Backend, parsed.NativeCodeBytes, parsed.CompressedSizeBytes, parsed.SHA256)
	return parsed.SHA256, logBuf.String(), nil
}
