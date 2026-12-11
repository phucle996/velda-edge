package container

import (
	"encoding/json"
	"time"
)

type Container struct {
	ID             string          `json:"id"`
	ArtifactSHA256 string          `json:"artifact_sha256"`
	Config         json.RawMessage `json:"config"`
	Enabled        bool            `json:"enabled"`
	Version        int64           `json:"version"`
	CreatedAt      time.Time       `json:"created_at"`
	UpdatedAt      time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID             string          `json:"id,omitempty"`
	ArtifactSHA256 string          `json:"artifact_sha256"`
	Config         json.RawMessage `json:"config"`
	Enabled        *bool           `json:"enabled,omitempty"`
}

type ContainerLimits struct {
	MaxRodataBytes uint32 `json:"max_rodata_bytes"`
	MaxStackBytes  uint32 `json:"max_stack_bytes"`
	MaxHeapBytes   uint32 `json:"max_heap_bytes"`
	MaxLogBytes    uint32 `json:"max_log_bytes"`
	MaxCallDepth   uint16 `json:"max_call_depth"`
	MaxFuel        uint64 `json:"max_fuel"`
	MaxCodeBytes   uint32 `json:"max_code_bytes"`
	MaxETPCalls    uint32 `json:"max_etp_calls"`
}

type ArtifactProvenance struct {
	Source    string `json:"source,omitempty"`
	Filename  string `json:"filename,omitempty"`
	GitRepo   string `json:"git_repo,omitempty"`
	GitRef    string `json:"git_ref,omitempty"`
	GitCommit string `json:"git_commit,omitempty"`
	CIRunURL  string `json:"ci_run_url,omitempty"`
}

type ArtifactMeta struct {
	SHA256              string          `json:"sha256"`
	Language            string          `json:"language"`
	Meta                json.RawMessage `json:"meta"`
	RawSizeBytes        int64           `json:"raw_size_bytes"`
	CompressedSizeBytes int64           `json:"compressed_size_bytes"`
	CreatedBy           string          `json:"created_by"`
	CreatedAt           time.Time       `json:"created_at"`
}

type ArtifactRecord struct {
	ArtifactMeta
	WasmZstd []byte
}

type UploadRequest struct {
	RawWasm    []byte
	Limits     *ContainerLimits
	Language   string
	Serverless bool
	Provenance ArtifactProvenance
}

type UploadResult struct {
	OK                  bool            `json:"ok"`
	Error               string          `json:"error,omitempty"`
	SHA256              string          `json:"sha256,omitempty"`
	Meta                json.RawMessage `json:"meta,omitempty"`
	Backend             string          `json:"backend,omitempty"`
	RawSizeBytes        int64           `json:"raw_size_bytes,omitempty"`
	CompressedSizeBytes int64           `json:"compressed_size_bytes,omitempty"`
	NativeCodeBytes     int64           `json:"native_code_bytes,omitempty"`
	RodataBytes         int64           `json:"rodata_bytes,omitempty"`
	LinearMemoryBytes   int64           `json:"linear_memory_bytes,omitempty"`
	AotCompileMs        int64           `json:"aot_compile_ms,omitempty"`
	Stored              bool            `json:"stored,omitempty"`
}

type ImportReleaseRequest struct {
	Repo           string           `json:"repo"`
	Tag            string           `json:"tag"`
	AssetName      string           `json:"asset_name"`
	ExpectedSHA256 string           `json:"expected_sha256"`
	GitHubToken    string           `json:"github_token"`
	Limits         *ContainerLimits `json:"limits"`
	Language       string           `json:"language"`
}

type SimulateRequest struct {
	ArtifactSHA256      string            `json:"artifact_sha256"`
	WasmBase64          string            `json:"wasm_base64"`
	Limits              *ContainerLimits  `json:"limits"`
	MaxFuel             uint64            `json:"max_fuel"`
	MaxRequestBodyBytes uint32            `json:"max_request_body_bytes"`
	FailMode            string            `json:"fail_mode"`
	Env                 map[string]string `json:"env"`
	Phase               string            `json:"phase"`
	BenchIterations     int               `json:"bench_iterations"`
	Request             json.RawMessage   `json:"request"`
	Response            json.RawMessage   `json:"response"`
}
