package audit

import "time"

type Entry struct {
	ID         int64     `json:"id"`
	RequestID  string    `json:"request_id"`
	ActorID    string    `json:"actor_id"`
	ActorName  string    `json:"actor_name"`
	Method     string    `json:"method"`
	Path       string    `json:"path"`
	StatusCode int       `json:"status_code"`
	RemoteIP   string    `json:"remote_ip"`
	DurationMs int64     `json:"duration_ms"`
	Detail     string    `json:"detail"`
	CreatedAt  time.Time `json:"created_at"`
}
