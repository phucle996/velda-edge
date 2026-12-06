package configops

import (
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

type ExportBundle struct {
	SchemaVersion int                  `json:"schema_version"`
	ExportedAt    time.Time            `json:"exported_at"`
	ActiveRelease *syncbranch.Release  `json:"active_release,omitempty"`
	Listeners     []listener.Listener  `json:"listeners"`
	Upstreams     []upstream.Upstream  `json:"upstreams"`
	TLS           []tlspkg.Profile     `json:"tls"`
	ETPs          []etp.ETP            `json:"etp"`
	Plugins       []plugin.Plugin      `json:"plugins"`
	Routes        []route.Route        `json:"routes"`
	Releases      []syncbranch.Release `json:"releases,omitempty"`
}

type ImportRequest struct {
	Mode      string                   `json:"mode"`
	Listeners []listener.UpsertRequest `json:"listeners,omitempty"`
	Upstreams []upstream.UpsertRequest `json:"upstreams,omitempty"`
	TLS       []tlspkg.UpsertRequest   `json:"tls,omitempty"`
	ETPs      []etp.UpsertRequest      `json:"etp,omitempty"`
	Plugins   []plugin.UpsertRequest   `json:"plugins,omitempty"`
	Routes    []route.UpsertRequest    `json:"routes,omitempty"`
}

type ImportResult struct {
	Mode      string `json:"mode"`
	Listeners int    `json:"listeners"`
	Upstreams int    `json:"upstreams"`
	TLS       int    `json:"tls"`
	ETPs      int    `json:"etp"`
	Plugins   int    `json:"plugins"`
	Routes    int    `json:"routes"`
	Note      string `json:"note"`
}
