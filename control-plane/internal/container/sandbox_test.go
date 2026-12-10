package container

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestSandboxIsolationAndManifest(t *testing.T) {
	if _, err := probeSandboxBinary(); err != nil {
		t.Skip("bwrap not installed")
	}
	t.Setenv("VELDA_CP_SECRET_KEY", "must-never-leak-into-sandbox")

	workDir := t.TempDir()
	hostSecretFile := filepath.Join(t.TempDir(), "velda-cp.db")
	_ = os.WriteFile(hostSecretFile, []byte("secret-db"), 0o600)

	res, err := runInSandbox(
		context.Background(),
		workDir,
		"",
		`echo "SECRET=${VELDA_CP_SECRET_KEY:-EMPTY}"; test -f "`+hostSecretFile+`" && echo "LEAKED_DB" || echo "DB_HIDDEN"`,
		15*time.Second,
	)
	if err != nil {
		t.Fatalf("runInSandbox failed: %v\nout=%s", err, res.Output)
	}
	if !strings.Contains(res.Output, "SECRET=EMPTY") || strings.Contains(res.Output, "must-never-leak") {
		t.Fatalf("host secret leaked into sandbox: %s", res.Output)
	}
	if !strings.Contains(res.Output, "DB_HIDDEN") || strings.Contains(res.Output, "LEAKED_DB") {
		t.Fatalf("host file visible inside sandbox: %s", res.Output)
	}

	m, err := parseVeldaToml(`
[container]
language = "rust"
entry = "src/lib.rs"
build_cmd = "cargo build --target wasm32-unknown-unknown --release"

[contract]
header = "ref_mut"
body = "clone(65536)"

[limits]
max_fuel = 500000
`)
	if err != nil {
		t.Fatalf("parseVeldaToml: %v", err)
	}
	if m.Language != "rust" || m.Header != "ref_mut" || m.Body != "clone(65536)" || m.Limits.MaxFuel != 500000 {
		t.Fatalf("unexpected manifest: %+v", m)
	}

	// Verify archive traversal rejection
	var buf bytes.Buffer
	gz := gzip.NewWriter(&buf)
	tw := tar.NewWriter(gz)
	_ = tw.WriteHeader(&tar.Header{Name: "../escape.txt", Mode: 0o644, Size: 3, Typeflag: tar.TypeReg})
	_, _ = tw.Write([]byte("bad"))
	_ = tw.Close()
	_ = gz.Close()
	if err := extractTarGzSafely(buf.Bytes(), t.TempDir()); err == nil {
		t.Fatal("expected path traversal archive to be rejected")
	}
}
