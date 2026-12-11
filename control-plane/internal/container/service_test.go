package container

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"mime/multipart"
	"net/http"
	"net/http/httptest"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func testAppendULEB128(buf *bytes.Buffer, val uint64) {
	for {
		b := byte(val & 0x7F)
		val >>= 7
		if val != 0 {
			b |= 0x80
		}
		buf.WriteByte(b)
		if val == 0 {
			return
		}
	}
}

func buildMinimalTestWasm() []byte {
	var w bytes.Buffer
	w.Write([]byte{0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00})
	writeSec := func(id byte, payload []byte) {
		w.WriteByte(id)
		testAppendULEB128(&w, uint64(len(payload)))
		w.Write(payload)
	}
	writeSec(1, []byte{2, 0x60, 0, 1, 0x7f, 0x60, 1, 0x7f, 1, 0x7f})
	writeSec(3, []byte{3, 0, 0, 1})
	writeSec(5, []byte{1, 1, 2, 2})
	var exp bytes.Buffer
	exp.WriteByte(4)
	addExp := func(name string, kind byte, idx byte) {
		testAppendULEB128(&exp, uint64(len(name)))
		exp.WriteString(name)
		exp.WriteByte(kind)
		exp.WriteByte(idx)
	}
	addExp("memory", 2, 0)
	addExp("velda_arena_ptr", 0, 0)
	addExp("velda_arena_len", 0, 1)
	addExp("velda_handle", 0, 2)
	writeSec(7, exp.Bytes())
	var code bytes.Buffer
	code.WriteByte(3)
	for _, body := range [][]byte{
		{0, 0x41, 0x80, 0x80, 0x04, 0x0b},
		{0, 0x41, 0x80, 0x80, 0x02, 0x0b},
		{0, 0x41, 0x00, 0x0b},
	} {
		testAppendULEB128(&code, uint64(len(body)))
		code.Write(body)
	}
	writeSec(10, code.Bytes())
	return w.Bytes()
}

func TestValidateContainerConfig(t *testing.T) {
	req := UpsertRequest{
		ArtifactSHA256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
		Config:         json.RawMessage(`{"env":{"API_MODE":"prod"},"max_request_body_bytes":16384}`),
	}
	if err := ValidateAndNormalize("hello-worker", &req); err != nil {
		t.Fatalf("ValidateAndNormalize: %v", err)
	}
}

func TestUploadGitHubReleaseAndSimulate(t *testing.T) {
	bin := resolveContainerBinary()
	if _, err := exec.LookPath(bin); err != nil {
		t.Skipf("velda-container binary not built at %s", bin)
	}

	gin.SetMode(gin.TestMode)
	store, err := db.Open(context.Background(), "", filepath.Join(t.TempDir(), "test.db"))
	if err != nil {
		t.Fatalf("db.Open: %v", err)
	}
	defer store.Close()

	svc := NewService(NewRepository(store))
	rawWasm := buildMinimalTestWasm()
	rawSum := sha256.Sum256(rawWasm)
	rawHex := hex.EncodeToString(rawSum[:])

	var ghSrv *httptest.Server
	ghSrv = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/repos/acme/edge-fn/releases/tags/v1.0.0":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"tag_name":         "v1.0.0",
				"html_url":         "https://github.com/acme/edge-fn/releases/tag/v1.0.0",
				"target_commitish": "deadbeef1234",
				"assets": []map[string]any{{
					"name":                 "worker.wasm",
					"size":                 len(rawWasm),
					"browser_download_url": ghSrv.URL + "/download/worker.wasm",
				}},
			})
		case "/download/worker.wasm":
			_, _ = w.Write(rawWasm)
		default:
			http.NotFound(w, r)
		}
	}))
	defer ghSrv.Close()
	svc.githubAPIBase = ghSrv.URL

	router := gin.New()
	mw := middleware.Set{
		Admin: func(c *gin.Context) {
			c.Set(middleware.ActorNameContextKey, "ci-bot")
			c.Next()
		},
		Perm: func(_ ...string) gin.HandlerFunc { return func(c *gin.Context) { c.Next() } },
	}
	RegisterRoutes(router.Group("/api/v1"), svc, mw)

	// 1. Serverless container multipart push WITHOUT velda_meta or contract fields
	var mp bytes.Buffer
	mwForm := multipart.NewWriter(&mp)
	fw, _ := mwForm.CreateFormFile("file", "worker.wasm")
	_, _ = fw.Write(rawWasm)
	_ = mwForm.WriteField("git_repo", "acme/edge-fn")
	_ = mwForm.WriteField("git_ref", "refs/heads/main")
	_ = mwForm.WriteField("git_commit", "abcdef123456")
	_ = mwForm.Close()

	req := httptest.NewRequest(http.MethodPost, "/api/v1/containers/artifacts", &mp)
	req.Header.Set("Content-Type", mwForm.FormDataContentType())
	w := httptest.NewRecorder()
	router.ServeHTTP(w, req)
	if w.Code != http.StatusCreated {
		t.Fatalf("multipart upload failed: %d %s", w.Code, w.Body.String())
	}
	var upResp struct {
		OK     bool   `json:"ok"`
		SHA256 string `json:"sha256"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &upResp); err != nil || !upResp.OK || upResp.SHA256 != rawHex {
		t.Fatalf("unexpected upload response: %s", w.Body.String())
	}

	// 2. Strict custom_script upload MUST reject rawWasm lacking velda_meta directive
	var mpScript bytes.Buffer
	mwScript := multipart.NewWriter(&mpScript)
	fwS, _ := mwScript.CreateFormFile("file", "worker.wasm")
	_, _ = fwS.Write(rawWasm)
	_ = mwScript.Close()
	reqScript := httptest.NewRequest(http.MethodPost, "/api/v1/plugins/scripts/upload", &mpScript)
	reqScript.Header.Set("Content-Type", mwScript.FormDataContentType())
	wScript := httptest.NewRecorder()
	router.ServeHTTP(wScript, reqScript)
	var scriptResp struct {
		OK    bool   `json:"ok"`
		Error string `json:"error"`
	}
	if err := json.Unmarshal(wScript.Body.Bytes(), &scriptResp); err != nil || scriptResp.OK {
		t.Fatalf("expected custom_script upload without velda_meta to fail, got: %d %s", wScript.Code, wScript.Body.String())
	}

	// 3. GitHub Release import WITHOUT contract
	impBody, _ := json.Marshal(map[string]any{
		"repo":            "acme/edge-fn",
		"tag":             "v1.0.0",
		"expected_sha256": rawHex,
	})
	reqImp := httptest.NewRequest(http.MethodPost, "/api/v1/containers/import-release", bytes.NewReader(impBody))
	reqImp.Header.Set("Content-Type", "application/json")
	wImp := httptest.NewRecorder()
	router.ServeHTTP(wImp, reqImp)
	if wImp.Code != http.StatusCreated {
		t.Fatalf("import-release failed: %d %s", wImp.Code, wImp.Body.String())
	}

	// 4. Simulate stored serverless artifact with edge:v1 sealed env
	const sealKey = "test-ci-seal-key"
	t.Setenv("VELDA_EDGE_SEAL_KEY", sealKey)
	sealedVal, err := secretbox.NewEdgeSealer(sealKey).SealSecret("API_KEY", "s3cr3t")
	if err != nil {
		t.Fatalf("SealSecret: %v", err)
	}
	simBody, _ := json.Marshal(map[string]any{
		"artifact_sha256":  upResp.SHA256,
		"env":              map[string]string{"API_KEY": sealedVal},
		"phase":            "pre_upstream",
		"bench_iterations": 10,
		"request": map[string]any{
			"method":    "GET",
			"path":      "/ping",
			"client_ip": "10.0.0.1",
			"headers":   map[string]string{},
		},
	})
	reqSim := httptest.NewRequest(http.MethodPost, "/api/v1/containers/simulate", bytes.NewReader(simBody))
	reqSim.Header.Set("Content-Type", "application/json")
	wSim := httptest.NewRecorder()
	router.ServeHTTP(wSim, reqSim)
	if wSim.Code != http.StatusOK {
		t.Fatalf("simulate failed: %d %s", wSim.Code, wSim.Body.String())
	}
	var simResp struct {
		OK     bool   `json:"ok"`
		Action string `json:"action"`
	}
	if err := json.Unmarshal(wSim.Body.Bytes(), &simResp); err != nil || !simResp.OK || simResp.Action != "continue" {
		t.Fatalf("unexpected simulate response: %s", wSim.Body.String())
	}
}
