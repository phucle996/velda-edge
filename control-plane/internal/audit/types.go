package audit

import (
	"strings"
	"time"
)

const (
	defaultRetentionDays = 30
	defaultBatchSize     = 256
	defaultFlushInterval = 5 * time.Second
	defaultQueueCapacity = 4096
	defaultPruneInterval = time.Hour

	codecZstdV1 int16 = 1

	methodMaskPOST   int16 = 1 << 0
	methodMaskPUT    int16 = 1 << 1
	methodMaskPATCH  int16 = 1 << 2
	methodMaskDELETE int16 = 1 << 3
	methodMaskOTHER  int16 = 1 << 4
)

type Entry struct {
	ID         int64     `json:"id"`
	RequestID  string    `json:"request_id"`
	ActorID    string    `json:"actor_id"`
	ActorName  string    `json:"actor_name"`
	Method     string    `json:"method"`
	Path       string    `json:"path"`
	StatusCode int       `json:"status_code"`
	RemoteIP   string    `json:"remote_ip"`
	DurationUs int64     `json:"duration_us"`
	DurationMs float64   `json:"duration_ms"`
	Detail     string    `json:"detail"`
	CreatedAt  time.Time `json:"created_at"`
}

type Options struct {
	RetentionDays int
	BatchSize     int
	FlushInterval time.Duration
	QueueCapacity int
	PruneInterval time.Duration
}

type ListQuery struct {
	Limit  int
	Offset int
	Actor  string
	Method string
	Since  time.Time
}

type wireEntry struct {
	T int64  `json:"t"`
	R string `json:"r,omitempty"`
	I string `json:"i,omitempty"`
	A string `json:"a,omitempty"`
	M string `json:"m"`
	P string `json:"p"`
	S int    `json:"s"`
	C string `json:"c,omitempty"`
	D int64  `json:"d,omitempty"`
	U int64  `json:"u,omitempty"`
	X string `json:"x,omitempty"`
}

func methodBit(method string) int16 {
	switch strings.ToUpper(strings.TrimSpace(method)) {
	case "POST":
		return methodMaskPOST
	case "PUT":
		return methodMaskPUT
	case "PATCH":
		return methodMaskPATCH
	case "DELETE":
		return methodMaskDELETE
	default:
		return methodMaskOTHER
	}
}

func normalizeOptions(opts Options) Options {
	if opts.RetentionDays < 1 || opts.RetentionDays > 365 {
		opts.RetentionDays = defaultRetentionDays
	}
	if opts.BatchSize < 1 || opts.BatchSize > 4096 {
		opts.BatchSize = defaultBatchSize
	}
	if opts.FlushInterval <= 0 {
		opts.FlushInterval = defaultFlushInterval
	}
	if opts.QueueCapacity < opts.BatchSize {
		opts.QueueCapacity = defaultQueueCapacity
	}
	if opts.PruneInterval <= 0 {
		opts.PruneInterval = defaultPruneInterval
	}
	return opts
}
