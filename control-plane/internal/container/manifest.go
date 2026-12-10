package container

import (
	"bytes"
	"fmt"
	"strconv"
	"strings"
)

type ContractInput struct {
	Header string `json:"header"`
	Body   string `json:"body"`
}

type VeldaManifest struct {
	Language     string
	Entry        string
	BuildCmd     string
	ArtifactPath string
	Header       string
	Body         string
	Limits       *ContainerLimits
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
			// Strip trailing comment only when outside double quotes.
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
			switch key {
			case "language":
				m.Language = strings.ToLower(strings.TrimSpace(val))
			case "entry":
				m.Entry = strings.TrimSpace(val)
			case "build_cmd", "build":
				m.BuildCmd = strings.TrimSpace(val)
			case "artifact_path", "output":
				m.ArtifactPath = strings.TrimSpace(val)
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
	synthetic := fmt.Sprintf("// #velda.header.%s\n// #velda.body.%s\n", hdrSpec, bodySpec)
	return parseMandatoryDirectives(synthetic)
}

func hasVeldaMetaSection(wasm []byte) bool {
	if len(wasm) < 8 || !bytes.Equal(wasm[:4], []byte{0x00, 0x61, 0x73, 0x6d}) {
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
			if nn > 0 && nn+nameLen <= len(secBody) && string(secBody[nn:nn+nameLen]) == "velda_meta" {
				return true
			}
		}
	}
	return false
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

func ensureVeldaMeta(wasm []byte, contract *ContractInput) ([]byte, error) {
	if hasVeldaMetaSection(wasm) {
		return wasm, nil
	}
	if contract == nil || (strings.TrimSpace(contract.Header) == "" && strings.TrimSpace(contract.Body) == "") {
		return nil, fmt.Errorf("compiled artifact lacks velda_meta contract section; declare [contract] in velda.toml or provide header/body contract")
	}
	meta, err := parseContractMeta(*contract)
	if err != nil {
		return nil, err
	}
	return embedVeldaMetaSection(wasm, meta), nil
}
