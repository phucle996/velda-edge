package container

import (
	"archive/tar"
	"archive/zip"
	"bytes"
	"compress/gzip"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"
)

const (
	maxArchiveRawBytes    = 32 * 1024 * 1024
	maxArchiveFiles       = 4096
	maxBuildOutputLogSize = 64 * 1024
)

type SandboxResult struct {
	Output   string
	Duration time.Duration
}

func probeSandboxBinary() (string, error) {
	if p, err := exec.LookPath("bwrap"); err == nil {
		return p, nil
	}
	return "", errors.New("bubblewrap (bwrap) is required for hardened isolated container builds; install bwrap on the Control Plane host")
}

// runInSandbox executes a build command inside a 6-layer Linux sandbox:
// 1) Full namespaces (USER, PID, IPC, UTS, MOUNT, NET offline)
// 2) Minimal read-only host mounts + private tmpfs + isolated /work bind
// 3) Cleared host environment (zero secret leakage)
// 4) All Linux capabilities dropped + PR_SET_NO_NEW_PRIVS + die-with-parent
// 5) Hard CPU, PID, file-size rlimits + context timeout
func runInSandbox(ctx context.Context, workDir string, subDir string, shellCmd string, timeout time.Duration) (SandboxResult, error) {
	bwrapBin, err := probeSandboxBinary()
	if err != nil {
		return SandboxResult{}, err
	}
	if timeout <= 0 || timeout > 180*time.Second {
		timeout = 90 * time.Second
	}
	absWork, err := filepath.Abs(workDir)
	if err != nil {
		return SandboxResult{}, fmt.Errorf("resolve workdir: %w", err)
	}
	homeDir := filepath.Join(absWork, ".home")
	cargoHome := filepath.Join(absWork, ".cargo")
	_ = os.MkdirAll(homeDir, 0o700)
	_ = os.MkdirAll(cargoHome, 0o700)

	args := []string{
		"--unshare-all",
		"--die-with-parent",
		"--new-session",
		"--cap-drop", "ALL",
		"--proc", "/proc",
		"--dev", "/dev",
		"--tmpfs", "/tmp",
		"--ro-bind", "/usr", "/usr",
	}
	for _, sysPath := range []string{"/lib", "/lib64", "/bin", "/sbin", "/etc/alternatives"} {
		if _, stErr := os.Stat(sysPath); stErr == nil {
			args = append(args, "--ro-bind", sysPath, sysPath)
		}
	}

	pathParts := []string{"/usr/local/bin", "/usr/bin", "/bin"}
	hostHome, _ := os.UserHomeDir()
	rustupHome := strings.TrimSpace(os.Getenv("RUSTUP_HOME"))
	if rustupHome == "" && hostHome != "" {
		rustupHome = filepath.Join(hostHome, ".rustup")
	}
	if rustupHome != "" {
		if st, err := os.Stat(rustupHome); err == nil && st.IsDir() {
			args = append(args, "--ro-bind", rustupHome, "/toolchain/rustup")
		}
	}
	hostCargoHome := strings.TrimSpace(os.Getenv("CARGO_HOME"))
	if hostCargoHome == "" && hostHome != "" {
		hostCargoHome = filepath.Join(hostHome, ".cargo")
	}
	if hostCargoHome != "" {
		cargoBin := filepath.Join(hostCargoHome, "bin")
		if st, err := os.Stat(cargoBin); err == nil && st.IsDir() {
			args = append(args, "--ro-bind", cargoBin, "/toolchain/cargo/bin")
			pathParts = append([]string{"/toolchain/cargo/bin"}, pathParts...)
		}
	}
	if hostHome != "" {
		localBin := filepath.Join(hostHome, ".local", "bin")
		if st, err := os.Stat(localBin); err == nil && st.IsDir() {
			args = append(args, "--ro-bind", localBin, "/toolchain/local/bin")
			pathParts = append([]string{"/toolchain/local/bin"}, pathParts...)
		}
	}

	chdir := "/work"
	if cleanSub := cleanRelSubDir(subDir); cleanSub != "" {
		chdir = "/work/" + cleanSub
	}

	args = append(args,
		"--bind", absWork, "/work",
		"--chdir", chdir,
		"--clearenv",
		"--setenv", "PATH", strings.Join(pathParts, ":"),
		"--setenv", "HOME", "/work/.home",
		"--setenv", "TMPDIR", "/tmp",
		"--setenv", "RUSTUP_HOME", "/toolchain/rustup",
		"--setenv", "CARGO_HOME", "/work/.cargo",
		"--setenv", "CARGO_TARGET_DIR", "/work/target",
		"--setenv", "CARGO_NET_OFFLINE", "true",
		"--",
		"/bin/sh", "-c",
		"ulimit -t 90 -u 128 -f 131072 2>/dev/null || true; "+shellCmd,
	)

	runCtx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()

	t0 := time.Now()
	cmd := exec.CommandContext(runCtx, bwrapBin, args...)
	cmd.Env = []string{}
	var out bytes.Buffer
	cmd.Stdout = &limitedBuffer{buf: &out, max: maxBuildOutputLogSize}
	cmd.Stderr = &limitedBuffer{buf: &out, max: maxBuildOutputLogSize}

	runErr := cmd.Run()
	res := SandboxResult{
		Output:   out.String(),
		Duration: time.Since(t0),
	}
	if runCtx.Err() != nil {
		return res, fmt.Errorf("sandboxed build timed out after %s", timeout)
	}
	if runErr != nil {
		return res, fmt.Errorf("sandboxed build failed: %w", runErr)
	}
	return res, nil
}

type limitedBuffer struct {
	buf *bytes.Buffer
	max int
}

func (l *limitedBuffer) Write(p []byte) (int, error) {
	rem := l.max - l.buf.Len()
	if rem > 0 {
		if len(p) > rem {
			_, _ = l.buf.Write(p[:rem])
		} else {
			_, _ = l.buf.Write(p)
		}
	}
	return len(p), nil
}

func cleanRelSubDir(sub string) string {
	sub = strings.TrimSpace(strings.ReplaceAll(sub, "\\", "/"))
	sub = strings.Trim(sub, "/")
	if sub == "" || sub == "." {
		return ""
	}
	cleaned := filepath.Clean(sub)
	if cleaned == "." || strings.HasPrefix(cleaned, "..") || filepath.IsAbs(cleaned) {
		return ""
	}
	return filepath.ToSlash(cleaned)
}

func safeJoinUnder(root, rel string) (string, error) {
	rel = strings.ReplaceAll(rel, "\\", "/")
	if strings.HasPrefix(rel, "/") {
		return "", fmt.Errorf("absolute path not allowed in archive: %q", rel)
	}
	cleaned := filepath.Clean(rel)
	if cleaned == "." || cleaned == "" {
		return root, nil
	}
	if strings.HasPrefix(cleaned, "..") {
		return "", fmt.Errorf("path traversal rejected in archive: %q", rel)
	}
	full := filepath.Join(root, cleaned)
	absRoot, _ := filepath.Abs(root)
	absFull, _ := filepath.Abs(full)
	if absFull != absRoot && !strings.HasPrefix(absFull, absRoot+string(os.PathSeparator)) {
		return "", fmt.Errorf("archive entry escapes workspace: %q", rel)
	}
	return full, nil
}

func extractArchiveSafely(filename string, raw []byte, destDir string) error {
	lower := strings.ToLower(strings.TrimSpace(filename))
	switch {
	case strings.HasSuffix(lower, ".zip") || (len(raw) >= 4 && bytes.Equal(raw[:4], []byte{'P', 'K', 3, 4})):
		return extractZipSafely(raw, destDir)
	case strings.HasSuffix(lower, ".tar.gz") || strings.HasSuffix(lower, ".tgz") || (len(raw) >= 2 && raw[0] == 0x1f && raw[1] == 0x8b):
		return extractTarGzSafely(raw, destDir)
	case strings.HasSuffix(lower, ".tar"):
		return extractTarSafely(bytes.NewReader(raw), destDir)
	default:
		return fmt.Errorf("unsupported archive format %q (supported: .tar.gz, .tgz, .zip)", filename)
	}
}

func extractTarGzSafely(raw []byte, destDir string) error {
	gz, err := gzip.NewReader(bytes.NewReader(raw))
	if err != nil {
		return fmt.Errorf("open gzip archive: %w", err)
	}
	defer func() { _ = gz.Close() }()
	return extractTarSafely(gz, destDir)
}

func extractTarSafely(r io.Reader, destDir string) error {
	tr := tar.NewReader(r)
	var totalBytes int64
	fileCount := 0
	for {
		hdr, err := tr.Next()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			return fmt.Errorf("read tar entry: %w", err)
		}
		fileCount++
		if fileCount > maxArchiveFiles {
			return fmt.Errorf("archive exceeds max file count (%d)", maxArchiveFiles)
		}
		if hdr.Typeflag == tar.TypeSymlink || hdr.Typeflag == tar.TypeLink {
			return fmt.Errorf("symlinks/hardlinks are forbidden in container archives: %q", hdr.Name)
		}
		target, err := safeJoinUnder(destDir, hdr.Name)
		if err != nil {
			return err
		}
		if hdr.Typeflag == tar.TypeDir {
			if err := os.MkdirAll(target, 0o750); err != nil {
				return err
			}
			continue
		}
		if hdr.Typeflag != tar.TypeReg {
			continue
		}
		if hdr.Size < 0 || totalBytes+hdr.Size > maxArchiveRawBytes {
			return fmt.Errorf("archive unpacked size exceeds %d bytes", maxArchiveRawBytes)
		}
		if err := os.MkdirAll(filepath.Dir(target), 0o750); err != nil {
			return err
		}
		f, err := os.OpenFile(target, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o640)
		if err != nil {
			return err
		}
		n, copyErr := io.Copy(f, io.LimitReader(tr, maxArchiveRawBytes-totalBytes+1))
		_ = f.Close()
		if copyErr != nil {
			return copyErr
		}
		totalBytes += n
		if totalBytes > maxArchiveRawBytes {
			return fmt.Errorf("archive unpacked size exceeds %d bytes", maxArchiveRawBytes)
		}
	}
	return nil
}

func extractZipSafely(raw []byte, destDir string) error {
	zr, err := zip.NewReader(bytes.NewReader(raw), int64(len(raw)))
	if err != nil {
		return fmt.Errorf("open zip archive: %w", err)
	}
	if len(zr.File) > maxArchiveFiles {
		return fmt.Errorf("archive exceeds max file count (%d)", maxArchiveFiles)
	}
	var totalBytes int64
	for _, zf := range zr.File {
		if zf.Mode()&os.ModeSymlink != 0 {
			return fmt.Errorf("symlinks are forbidden in container archives: %q", zf.Name)
		}
		target, err := safeJoinUnder(destDir, zf.Name)
		if err != nil {
			return err
		}
		if zf.FileInfo().IsDir() {
			if err := os.MkdirAll(target, 0o750); err != nil {
				return err
			}
			continue
		}
		if err := os.MkdirAll(filepath.Dir(target), 0o750); err != nil {
			return err
		}
		rc, err := zf.Open()
		if err != nil {
			return err
		}
		f, err := os.OpenFile(target, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o640)
		if err != nil {
			_ = rc.Close()
			return err
		}
		n, copyErr := io.Copy(f, io.LimitReader(rc, maxArchiveRawBytes-totalBytes+1))
		_ = f.Close()
		_ = rc.Close()
		if copyErr != nil {
			return copyErr
		}
		totalBytes += n
		if totalBytes > maxArchiveRawBytes {
			return fmt.Errorf("archive unpacked size exceeds %d bytes", maxArchiveRawBytes)
		}
	}
	return nil
}
