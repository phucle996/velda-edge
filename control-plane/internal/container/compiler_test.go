package container

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"os"
	"os/exec"
	"testing"

	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func TestDirectivesAndSourceGuard(t *testing.T) {
	meta, err := parseMandatoryDirectives("// #velda.header.clone_mut(16384)\n// #velda.body.clone(65536)\nfn handle() {}")
	if err != nil {
		t.Fatalf("unexpected directive error: %v", err)
	}
	if meta.headerMode != 4 || meta.headerMaxBytes != 16384 || meta.bodyMode != 1 || meta.bodyMaxBytes != 65536 {
		t.Fatalf("unexpected meta: %+v", meta)
	}
	if _, err := parseMandatoryDirectives("// #velda.header.ref()\nfn handle() {}"); err == nil {
		t.Fatal("expected error for missing body directive")
	}
	if err := checkStaticSourceGuard("rust", `let x = include_str!("/etc/passwd");`); err == nil {
		t.Fatal("expected source guard to reject include_str!")
	}
}

func TestRustCompileAndVeldaContainerSimulate(t *testing.T) {
	if ready, _ := probeRustWasm32(); !ready {
		t.Skip("rustc wasm32-unknown-unknown not installed")
	}
	bin := resolveContainerBinary()
	if _, err := exec.LookPath(bin); err != nil {
		t.Skipf("velda-container binary not built at %s", bin)
	}

	src := `// #velda.header.ref_mut()
// #velda.body.none()

fn handle(ctx: &mut Context) -> Action<'static> {
    println!("propfind path={}", ctx.path);
    ctx.headers.set("x-velda-container", "native-ok");
    if ctx.method == Method::PROPFIND {
        return Action::Respond { status: 207, body: b"<multistatus/>" };
    }
    Action::Continue
}
`
	limits := defaultContainerLimits()
	wasmBytes, err := compileSourceToWasm("rust", src, limits)
	if err != nil {
		t.Fatalf("compileSourceToWasm failed: %v", err)
	}

	payload, _ := json.Marshal(map[string]any{
		"wasm_base64":      base64.StdEncoding.EncodeToString(wasmBytes),
		"limits":           limits,
		"fail_mode":        "fail_closed",
		"phase":            "pre_upstream",
		"bench_iterations": 20,
		"request": map[string]any{
			"method":    "PROPFIND",
			"path":      "/dav/docs",
			"client_ip": "10.0.0.1",
			"headers":   map[string]string{"depth": "1"},
		},
	})
	cmd := exec.Command(bin, "simulate")
	cmd.Stdin = bytes.NewReader(payload)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("velda-container simulate failed: %v\n%s", err, string(out))
	}

	var res struct {
		OK             bool              `json:"ok"`
		Error          string            `json:"error"`
		Backend        string            `json:"backend"`
		Action         string            `json:"action"`
		ResponseStatus int               `json:"response_status"`
		ResponseBody   string            `json:"response_body"`
		FinalHeaders   map[string]string `json:"final_headers"`
		FuelUsed       uint64            `json:"fuel_used"`
		HostCalls      uint32            `json:"host_calls"`
		LogBytes       uint32            `json:"log_bytes"`
		Logs           []string          `json:"logs"`
	}
	if err := json.Unmarshal(out, &res); err != nil {
		t.Fatalf("unmarshal simulate output: %v\nraw: %s", err, string(out))
	}
	if !res.OK {
		t.Fatalf("expected ok=true, got error=%q (raw: %s)", res.Error, string(out))
	}
	if res.Backend != "native_x86_64" {
		t.Fatalf("expected native_x86_64 backend, got %q", res.Backend)
	}
	if res.Action != "respond" || res.ResponseStatus != 207 || res.ResponseBody != "<multistatus/>" {
		t.Fatalf("unexpected response: %+v", res)
	}
	if res.FinalHeaders["x-velda-container"] != "native-ok" {
		t.Fatalf("missing mutated header: %+v", res.FinalHeaders)
	}
	if res.FuelUsed == 0 {
		t.Fatal("expected non-zero fuel_used")
	}
	if res.HostCalls != 1 {
		t.Fatalf("expected exactly 1 host_call (header_set only, 0 for println!), got %d", res.HostCalls)
	}
	if res.LogBytes == 0 || len(res.Logs) != 1 || !bytes.HasSuffix([]byte(res.Logs[0]), []byte(" propfind path=/dav/docs")) {
		t.Fatalf("unexpected container logs: bytes=%d logs=%v", res.LogBytes, res.Logs)
	}
}

func TestEdgeSealedSecretCrossLangBake(t *testing.T) {
	if ready, _ := probeRustWasm32(); !ready {
		t.Skip("rustc wasm32-unknown-unknown not installed")
	}
	bin := resolveContainerBinary()
	if _, err := exec.LookPath(bin); err != nil {
		t.Skipf("velda-container binary not built at %s", bin)
	}

	src := `// #velda.header.ref_mut()
// #velda.body.none()

fn handle(ctx: &mut Context) -> Action<'static> {
    if let Some(env) = ctx.env("APP_ENV") {
        ctx.headers.set("x-env", env);
    }
    if let Some(sec) = ctx.env("STRIPE_KEY") {
        ctx.headers.set("x-sec-ok", if sec == "sk_live_cross_lang" { "yes" } else { "no" });
    }
    Action::Continue
}
`
	limits := defaultContainerLimits()
	wasmBytes, err := compileSourceToWasm("rust", src, limits)
	if err != nil {
		t.Fatalf("compileSourceToWasm: %v", err)
	}
	const sealKey = "cross-lang-test-seal-key"
	sealer := secretbox.NewEdgeSealer(sealKey)
	sealedEnv, err := sealer.SealSecret("APP_ENV", "production")
	if err != nil {
		t.Fatalf("SealSecret APP_ENV: %v", err)
	}
	sealedKey, err := sealer.SealSecret("STRIPE_KEY", "sk_live_cross_lang")
	if err != nil {
		t.Fatalf("SealSecret STRIPE_KEY: %v", err)
	}

	payload, _ := json.Marshal(map[string]any{
		"wasm_base64":      base64.StdEncoding.EncodeToString(wasmBytes),
		"limits":           limits,
		"fail_mode":        "fail_closed",
		"env":              map[string]string{"APP_ENV": sealedEnv, "STRIPE_KEY": sealedKey},
		"phase":            "pre_upstream",
		"bench_iterations": 10,
		"request": map[string]any{
			"method":    "GET",
			"path":      "/checkout",
			"client_ip": "10.0.0.1",
			"headers":   map[string]string{},
		},
	})
	cmd := exec.Command(bin, "simulate")
	cmd.Env = append(os.Environ(), "VELDA_EDGE_SEAL_KEY="+sealKey)
	cmd.Stdin = bytes.NewReader(payload)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("simulate failed: %v\n%s", err, string(out))
	}
	var res struct {
		OK           bool              `json:"ok"`
		Error        string            `json:"error"`
		FinalHeaders map[string]string `json:"final_headers"`
		HostCalls    uint32            `json:"host_calls"`
	}
	if err := json.Unmarshal(out, &res); err != nil || !res.OK {
		t.Fatalf("expected ok=true, got err=%q raw=%s", res.Error, string(out))
	}
	if res.FinalHeaders["x-env"] != "production" || res.FinalHeaders["x-sec-ok"] != "yes" {
		t.Fatalf("unexpected baked env/secret headers: %+v", res.FinalHeaders)
	}
	if res.HostCalls != 2 {
		t.Fatalf("expected 2 hostcalls (2x header_set, 0 for env/secret), got %d", res.HostCalls)
	}
}
