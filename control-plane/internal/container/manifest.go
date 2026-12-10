package container

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"strconv"
	"strings"
)

const (
	veldaMetaSection    = "velda_meta"
	veldaABIVersion     = 1
	maxHeaderCloneBytes = 65536
	maxBodyCloneBytes   = 10485760
	maxWasmUploadBytes  = 16 * 1024 * 1024

	defaultRodataBytes = 256 * 1024
	defaultStackBytes  = 64 * 1024
	defaultHeapBytes   = 1024 * 1024
	defaultLogBytes    = 4 * 1024
	defaultCallDepth   = 64
	defaultFuelLimit   = 100000
	defaultCodeBytes   = 1024 * 1024
)

type ContainerLimits struct {
	MaxRodataBytes uint32 `json:"max_rodata_bytes"`
	MaxStackBytes  uint32 `json:"max_stack_bytes"`
	MaxHeapBytes   uint32 `json:"max_heap_bytes"`
	MaxLogBytes    uint32 `json:"max_log_bytes"`
	MaxCallDepth   uint16 `json:"max_call_depth"`
	MaxFuel        uint64 `json:"max_fuel"`
	MaxCodeBytes   uint32 `json:"max_code_bytes"`
}

func defaultContainerLimits() ContainerLimits {
	return ContainerLimits{
		MaxRodataBytes: defaultRodataBytes,
		MaxStackBytes:  defaultStackBytes,
		MaxHeapBytes:   defaultHeapBytes,
		MaxLogBytes:    defaultLogBytes,
		MaxCallDepth:   defaultCallDepth,
		MaxFuel:        defaultFuelLimit,
		MaxCodeBytes:   defaultCodeBytes,
	}
}

func normalizeContainerLimits(in *ContainerLimits) ContainerLimits {
	d := defaultContainerLimits()
	if in == nil {
		return d
	}
	if in.MaxRodataBytes != 0 {
		d.MaxRodataBytes = in.MaxRodataBytes
	}
	if in.MaxStackBytes != 0 {
		d.MaxStackBytes = in.MaxStackBytes
	}
	if in.MaxHeapBytes != 0 {
		d.MaxHeapBytes = in.MaxHeapBytes
	}
	d.MaxLogBytes = in.MaxLogBytes
	if in.MaxCallDepth != 0 {
		d.MaxCallDepth = in.MaxCallDepth
	}
	if in.MaxFuel != 0 {
		d.MaxFuel = in.MaxFuel
	}
	if in.MaxCodeBytes != 0 {
		d.MaxCodeBytes = in.MaxCodeBytes
	}
	return d
}

type ContractInput struct {
	Header string `json:"header"`
	Body   string `json:"body"`
}

type VeldaManifest struct {
	Language string
	Header   string
	Body     string
	Limits   *ContainerLimits
}

type parsedVeldaMeta struct {
	headerMode     uint8
	bodyMode       uint8
	headerMaxBytes uint32
	bodyMaxBytes   uint32
}

func parseVeldaToml(raw string) (VeldaManifest, error) {
	var m VeldaManifest
	section := ""
	for lineNo, rawLine := range strings.Split(raw, "\n") {
		line := strings.TrimSpace(rawLine)
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		if idx := strings.Index(line, "#"); idx >= 0 {
			inQuote := false
			for i := 0; i < len(line); i++ {
				if line[i] == '"' {
					inQuote = !inQuote
				} else if line[i] == '#' && !inQuote {
					line = strings.TrimSpace(line[:i])
					break
				}
			}
		}
		if strings.HasPrefix(line, "[") && strings.HasSuffix(line, "]") {
			section = strings.ToLower(strings.TrimSpace(line[1 : len(line)-1]))
			continue
		}
		eq := strings.IndexByte(line, '=')
		if eq <= 0 {
			return m, fmt.Errorf("velda.toml line %d: expected key = value", lineNo+1)
		}
		key := strings.ToLower(strings.TrimSpace(line[:eq]))
		val := strings.TrimSpace(line[eq+1:])
		if len(val) >= 2 && ((val[0] == '"' && val[len(val)-1] == '"') || (val[0] == '\'' && val[len(val)-1] == '\'')) {
			val = val[1 : len(val)-1]
		}
		switch section {
		case "container", "":
			if key == "language" {
				m.Language = strings.ToLower(strings.TrimSpace(val))
			}
		case "contract":
			switch key {
			case "header":
				m.Header = strings.TrimSpace(val)
			case "body":
				m.Body = strings.TrimSpace(val)
			}
		case "limits":
			if m.Limits == nil {
				d := defaultContainerLimits()
				m.Limits = &d
			}
			n, err := strconv.ParseUint(strings.ReplaceAll(val, "_", ""), 10, 64)
			if err != nil {
				return m, fmt.Errorf("velda.toml line %d: invalid integer for %s", lineNo+1, key)
			}
			switch key {
			case "max_rodata_bytes":
				m.Limits.MaxRodataBytes = uint32(n)
			case "max_stack_bytes":
				m.Limits.MaxStackBytes = uint32(n)
			case "max_heap_bytes":
				m.Limits.MaxHeapBytes = uint32(n)
			case "max_log_bytes":
				m.Limits.MaxLogBytes = uint32(n)
			case "max_call_depth":
				m.Limits.MaxCallDepth = uint16(n)
			case "max_fuel":
				m.Limits.MaxFuel = n
			case "max_code_bytes":
				m.Limits.MaxCodeBytes = uint32(n)
			}
		}
	}
	return m, nil
}

func parseStrictBytes(raw, label string, max uint32) (uint32, error) {
	clean := strings.ReplaceAll(strings.TrimSpace(raw), "_", "")
	if clean == "" {
		return 0, fmt.Errorf("%s(...) requires a positive integer in bytes, got %q", label, raw)
	}
	for i := 0; i < len(clean); i++ {
		if clean[i] < '0' || clean[i] > '9' {
			return 0, fmt.Errorf("%s(...) requires a positive integer in bytes, got %q", label, raw)
		}
	}
	v, err := strconv.ParseUint(clean, 10, 32)
	if err != nil || v == 0 || uint32(v) > max {
		return 0, fmt.Errorf("%s(%s) out of bounds (1..=%d bytes)", label, raw, max)
	}
	return uint32(v), nil
}

func parseContractMeta(c ContractInput) (parsedVeldaMeta, error) {
	hdrSpec := strings.TrimSpace(c.Header)
	bodySpec := strings.TrimSpace(c.Body)
	if hdrSpec == "" || bodySpec == "" {
		return parsedVeldaMeta{}, fmt.Errorf("both header and body contract specs are required (e.g. header='ref_mut', body='none')")
	}
	if !strings.Contains(hdrSpec, "(") {
		hdrSpec += "()"
	}
	if !strings.Contains(bodySpec, "(") {
		bodySpec += "()"
	}
	var out parsedVeldaMeta
	switch {
	case hdrSpec == "none()":
		out.headerMode = 0
	case hdrSpec == "ref()":
		out.headerMode = 1
	case hdrSpec == "ref_mut()":
		out.headerMode = 2
	case strings.HasPrefix(hdrSpec, "clone(") && strings.HasSuffix(hdrSpec, ")"):
		n, err := parseStrictBytes(hdrSpec[6:len(hdrSpec)-1], "header.clone", maxHeaderCloneBytes)
		if err != nil {
			return out, err
		}
		out.headerMode, out.headerMaxBytes = 3, n
	case strings.HasPrefix(hdrSpec, "clone_mut(") && strings.HasSuffix(hdrSpec, ")"):
		n, err := parseStrictBytes(hdrSpec[10:len(hdrSpec)-1], "header.clone_mut", maxHeaderCloneBytes)
		if err != nil {
			return out, err
		}
		out.headerMode, out.headerMaxBytes = 4, n
	default:
		return out, fmt.Errorf("invalid header contract %q", c.Header)
	}

	switch {
	case bodySpec == "none()":
		out.bodyMode = 0
	case strings.HasPrefix(bodySpec, "clone(") && strings.HasSuffix(bodySpec, ")"):
		n, err := parseStrictBytes(bodySpec[6:len(bodySpec)-1], "body.clone", maxBodyCloneBytes)
		if err != nil {
			return out, err
		}
		out.bodyMode, out.bodyMaxBytes = 1, n
	case strings.HasPrefix(bodySpec, "clone_mut(") && strings.HasSuffix(bodySpec, ")"):
		n, err := parseStrictBytes(bodySpec[10:len(bodySpec)-1], "body.clone_mut", maxBodyCloneBytes)
		if err != nil {
			return out, err
		}
		out.bodyMode, out.bodyMaxBytes = 2, n
	default:
		return out, fmt.Errorf("invalid body contract %q", c.Body)
	}
	return out, nil
}

func appendULEB128(buf *bytes.Buffer, val uint64) {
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

func readUleb128(b []byte) (int, int) {
	var val uint64
	var shift uint
	for i := 0; i < len(b) && i < 5; i++ {
		byteVal := b[i]
		val |= uint64(byteVal&0x7f) << shift
		if byteVal&0x80 == 0 {
			return int(val), i + 1
		}
		shift += 7
	}
	return 0, 0
}

func isWasmMagic(raw []byte) bool {
	return len(raw) >= 8 && bytes.Equal(raw[:4], []byte{0x00, 0x61, 0x73, 0x6d})
}

func hasVeldaMetaSection(wasm []byte) bool {
	if !isWasmMagic(wasm) {
		return false
	}
	i := 8
	for i < len(wasm) {
		secID := wasm[i]
		i++
		secLen, n := readUleb128(wasm[i:])
		if n == 0 || i+n+secLen > len(wasm) {
			return false
		}
		secBody := wasm[i+n : i+n+secLen]
		i += n + secLen
		if secID == 0 {
			nameLen, nn := readUleb128(secBody)
			if nn > 0 && nn+nameLen <= len(secBody) && string(secBody[nn:nn+nameLen]) == veldaMetaSection {
				return true
			}
		}
	}
	return false
}

func embedVeldaMetaSection(wasm []byte, meta parsedVeldaMeta) []byte {
	var encoded [16]byte
	copy(encoded[0:4], "VLDM")
	encoded[4] = veldaABIVersion
	encoded[5] = meta.headerMode
	encoded[6] = meta.bodyMode
	encoded[7] = 0
	binary.LittleEndian.PutUint32(encoded[8:12], meta.headerMaxBytes)
	binary.LittleEndian.PutUint32(encoded[12:16], meta.bodyMaxBytes)

	var body bytes.Buffer
	appendULEB128(&body, uint64(len(veldaMetaSection)))
	body.WriteString(veldaMetaSection)
	body.Write(encoded[:])

	var out bytes.Buffer
	out.Grow(len(wasm) + 6 + body.Len())
	out.Write(wasm)
	out.WriteByte(0x00)
	appendULEB128(&out, uint64(body.Len()))
	out.Write(body.Bytes())
	return out.Bytes()
}

func ensureVeldaMeta(wasm []byte, contract *ContractInput) ([]byte, error) {
	if !isWasmMagic(wasm) {
		return nil, fmt.Errorf("invalid WebAssembly binary: missing \\0asm header")
	}
	if hasVeldaMetaSection(wasm) {
		return wasm, nil
	}
	if contract == nil || (strings.TrimSpace(contract.Header) == "" && strings.TrimSpace(contract.Body) == "") {
		return nil, fmt.Errorf("artifact lacks velda_meta contract section; declare [contract] in velda.toml or select header/body contract")
	}
	meta, err := parseContractMeta(*contract)
	if err != nil {
		return nil, err
	}
	return embedVeldaMetaSection(wasm, meta), nil
}
