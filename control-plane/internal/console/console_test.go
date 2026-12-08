package console

import (
	"compress/gzip"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"testing/fstest"

	"github.com/gin-gonic/gin"
)

func TestGzipStaticAssets(t *testing.T) {
	gin.SetMode(gin.TestMode)
	bigJS := strings.Repeat("export const velda = 'edge';\n", 100)
	memFS := fstest.MapFS{
		"index.html":          &fstest.MapFile{Data: []byte("<!doctype html><html><body>ok</body></html>")},
		"assets/app-1234.js":  &fstest.MapFile{Data: []byte(bigJS)},
		"assets/font.woff2":   &fstest.MapFile{Data: []byte(strings.Repeat("x", 1024))},
	}

	r := gin.New()
	registerFS(r, memFS)

	req := httptest.NewRequest(http.MethodGet, "/assets/app-1234.js", nil)
	req.Header.Set("Accept-Encoding", "gzip, br")
	w := httptest.NewRecorder()
	r.ServeHTTP(w, req)

	if w.Code != http.StatusOK {
		t.Fatalf("status=%d", w.Code)
	}
	if w.Header().Get("Content-Encoding") != "gzip" {
		t.Fatalf("expected gzip Content-Encoding, got %q", w.Header().Get("Content-Encoding"))
	}
	if !strings.Contains(w.Header().Get("Cache-Control"), "immutable") {
		t.Fatalf("expected immutable cache control, got %q", w.Header().Get("Cache-Control"))
	}
	if w.Body.Len() >= len(bigJS) {
		t.Fatalf("expected compressed size < %d, got %d", len(bigJS), w.Body.Len())
	}
	zr, err := gzip.NewReader(w.Body)
	if err != nil {
		t.Fatalf("gzip reader: %v", err)
	}
	plain, err := io.ReadAll(zr)
	_ = zr.Close()
	if err != nil || string(plain) != bigJS {
		t.Fatalf("decompressed mismatch: err=%v len=%d", err, len(plain))
	}

	// Already-compressed woff2 must not be re-gzipped.
	req2 := httptest.NewRequest(http.MethodGet, "/assets/font.woff2", nil)
	req2.Header.Set("Accept-Encoding", "gzip")
	w2 := httptest.NewRecorder()
	r.ServeHTTP(w2, req2)
	if w2.Code != http.StatusOK || w2.Header().Get("Content-Encoding") != "" {
		t.Fatalf("woff2 should not be gzipped: code=%d enc=%q", w2.Code, w2.Header().Get("Content-Encoding"))
	}
}
