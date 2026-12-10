package configops

import (
	"encoding/json"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/container"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

type ExportCommit struct {
	ID           string          `json:"id"`
	AuthorID     string          `json:"author_id"`
	AuthorName   string          `json:"author_name"`
	BaseRevision uint64          `json:"base_revision"`
	Mode         string          `json:"mode"`
	Message      string          `json:"message"`
	Payload      json.RawMessage `json:"payload"`
	PayloadHash  string          `json:"payload_hash"`
	Summary      string          `json:"summary"`
	CreatedAt    time.Time       `json:"created_at"`
}

type ExportPR struct {
	ID              string          `json:"id"`
	Kind            string          `json:"kind"`
	Title           string          `json:"title"`
	Description     string          `json:"description"`
	Status          string          `json:"status"`
	Mode            string          `json:"mode"`
	BaseRevision    uint64          `json:"base_revision"`
	CommitIDs       []string        `json:"commit_ids"`
	Payload         json.RawMessage `json:"payload"`
	PayloadHash     string          `json:"payload_hash"`
	Diff            json.RawMessage `json:"diff"`
	Summary         string          `json:"summary"`
	AuthorID        string          `json:"author_id"`
	AuthorName      string          `json:"author_name"`
	ReviewerID      *string         `json:"reviewer_id,omitempty"`
	ReviewerName    *string         `json:"reviewer_name,omitempty"`
	ReviewComment   string          `json:"review_comment"`
	AppliedRevision *uint64         `json:"applied_revision,omitempty"`
	CreatedAt       time.Time       `json:"created_at"`
	UpdatedAt       time.Time       `json:"updated_at"`
	ReviewedAt      *time.Time      `json:"reviewed_at,omitempty"`
	MergedAt        *time.Time      `json:"merged_at,omitempty"`
}

type ExportDiscussionComment struct {
	ID         int64     `json:"id"`
	AuthorID   string    `json:"author_id"`
	AuthorName string    `json:"author_name"`
	Body       string    `json:"body"`
	CreatedAt  time.Time `json:"created_at"`
}

type ExportDiscussion struct {
	ID         string                    `json:"id"`
	Title      string                    `json:"title"`
	Body       string                    `json:"body"`
	Status     string                    `json:"status"`
	Labels     []string                  `json:"labels"`
	LinkedPRID *string                   `json:"linked_pr_id,omitempty"`
	AuthorID   string                    `json:"author_id"`
	AuthorName string                    `json:"author_name"`
	Comments   []ExportDiscussionComment `json:"comments"`
	CreatedAt  time.Time                 `json:"created_at"`
	UpdatedAt  time.Time                 `json:"updated_at"`
	ClosedAt   *time.Time                `json:"closed_at,omitempty"`
}

type ExportRole struct {
	ID          string    `json:"id"`
	Name        string    `json:"name"`
	Description string    `json:"description"`
	IsSystem    bool      `json:"is_system"`
	Permissions []string  `json:"permissions"`
	CreatedAt   time.Time `json:"created_at"`
	UpdatedAt   time.Time `json:"updated_at"`
}

type ExportObsConnection struct {
	ID        string          `json:"id"`
	Name      string          `json:"name"`
	Signal    string          `json:"signal"`
	Provider  string          `json:"provider"`
	Endpoint  string          `json:"endpoint"`
	Auth      json.RawMessage `json:"auth"`
	TLS       json.RawMessage `json:"tls"`
	IsDefault bool            `json:"is_default"`
	Enabled   bool            `json:"enabled"`
	CreatedAt time.Time       `json:"created_at"`
	UpdatedAt time.Time       `json:"updated_at"`
}

type ExportBundle struct {
	SchemaVersion  int                    `json:"schema_version"`
	ExportedAt     time.Time              `json:"exported_at"`
	ActiveRelease  *syncbranch.Release    `json:"active_release,omitempty"`
	Listeners      *[]listener.Listener   `json:"listeners,omitempty"`
	Upstreams      *[]upstream.Upstream   `json:"upstreams,omitempty"`
	Containers     *[]container.Container `json:"containers,omitempty"`
	TLS            *[]tlspkg.Profile      `json:"tls,omitempty"`
	ETPs           *[]etp.ETP             `json:"etp,omitempty"`
	Plugins        *[]plugin.Plugin       `json:"plugins,omitempty"`
	Routes         *[]route.Route         `json:"routes,omitempty"`
	Releases       *[]syncbranch.Release  `json:"releases,omitempty"`
	Commits        *[]ExportCommit        `json:"commits,omitempty"`
	PRs            *[]ExportPR            `json:"prs,omitempty"`
	Discussions    *[]ExportDiscussion    `json:"discussions,omitempty"`
	Roles          *[]ExportRole          `json:"roles,omitempty"`
	ObsConnections *[]ExportObsConnection `json:"obs_connections,omitempty"`
}

type ResourceDeletes struct {
	Listeners  []string `json:"listeners,omitempty"`
	Upstreams  []string `json:"upstreams,omitempty"`
	Containers []string `json:"containers,omitempty"`
	TLS        []string `json:"tls,omitempty"`
	ETPs       []string `json:"etp,omitempty"`
	Plugins    []string `json:"plugins,omitempty"`
	Routes     []string `json:"routes,omitempty"`
}

type ImportRequest struct {
	Mode       string                    `json:"mode"`
	Listeners  []listener.UpsertRequest  `json:"listeners,omitempty"`
	Upstreams  []upstream.UpsertRequest  `json:"upstreams,omitempty"`
	Containers []container.UpsertRequest `json:"containers,omitempty"`
	TLS        []tlspkg.UpsertRequest    `json:"tls,omitempty"`
	ETPs       []etp.UpsertRequest       `json:"etp,omitempty"`
	Plugins    []plugin.UpsertRequest    `json:"plugins,omitempty"`
	Routes     []route.UpsertRequest     `json:"routes,omitempty"`
	Deletes    *ResourceDeletes          `json:"deletes,omitempty"`
}

type ImportResult struct {
	Mode       string `json:"mode"`
	DryRun     bool   `json:"dry_run,omitempty"`
	CommitID   string `json:"commit_id,omitempty"`
	Listeners  int    `json:"listeners"`
	Upstreams  int    `json:"upstreams"`
	Containers int    `json:"containers"`
	TLS        int    `json:"tls"`
	ETPs       int    `json:"etp"`
	Plugins    int    `json:"plugins"`
	Routes     int    `json:"routes"`
	Note       string `json:"note"`
}

type RekeyResult struct {
	TLS            int    `json:"tls"`
	ETPs           int    `json:"etp"`
	Plugins        int    `json:"plugins"`
	Containers     int    `json:"containers"`
	Upstreams      int    `json:"upstreams"`
	ObsConnections int    `json:"obs_connections"`
	IAMRoles       int    `json:"iam_roles"`
	IAMUsers       int    `json:"iam_users"`
	IAMAPITokens   int    `json:"iam_api_tokens"`
	OIDCProviders  int    `json:"oidc_providers"`
	UsersTOTP      int    `json:"users_totp"`
	Copilot        int    `json:"copilot"`
	Note           string `json:"note"`
}
