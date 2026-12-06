package obs

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func TestQueryMetricsPostAndSettings(t *testing.T) {
	var gotMethod, gotBody string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotMethod = r.Method
		b, _ := io.ReadAll(r.Body)
		gotBody = string(b)
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"status":"success","data":{"result":[]}}`))
	}))
	defer srv.Close()

	svc := &Service{}
	conn := &Connection{
		Provider: "prometheus",
		Endpoint: srv.URL,
		Settings: json.RawMessage(`{"http_method":"POST","default_step":"30s","custom_query_params":"timeout=5s"}`),
	}
	_, err := svc.QueryMetrics(context.Background(), conn, MetricsQueryInput{
		Query: "rate(velda_requests_total[5m])",
		Start: "100",
		End:   "200",
	})
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if gotMethod != http.MethodPost {
		t.Fatalf("expected POST, got %s", gotMethod)
	}
	if !strings.Contains(gotBody, "step=30s") || !strings.Contains(gotBody, "timeout=5s") {
		t.Fatalf("expected step and custom params in body, got %s", gotBody)
	}
}

func TestQueryClickHouseUserSQL(t *testing.T) {
	var gotSQL, gotDB, gotReadonly string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotDB = r.URL.Query().Get("database")
		gotReadonly = r.URL.Query().Get("readonly")
		b, _ := io.ReadAll(r.Body)
		gotSQL = string(b)
		_, _ = w.Write([]byte(`{"data":[{"timestamp":"2026-12-06T16:00:00Z","method":"GET","url":"/v1/ping","user_agent":"curl/8"}]}`))
	}))
	defer srv.Close()

	svc := &Service{}
	conn := &Connection{
		Provider: "clickhouse",
		Endpoint: srv.URL,
		Settings: json.RawMessage(`{"database":"velda_analytics","table":"velda_access_logs","time_column":"timestamp"}`),
	}
	userSQL := "SELECT * FROM velda_access_logs WHERE method = 'GET' LIMIT 10"
	raw, err := svc.QueryLogs(context.Background(), conn, LogsQueryInput{Query: userSQL})
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if gotSQL != userSQL || gotDB != "velda_analytics" || gotReadonly != "1" {
		t.Fatalf("unexpected ClickHouse request: sql=%q db=%q readonly=%q", gotSQL, gotDB, gotReadonly)
	}
	if !strings.Contains(string(raw), "user_agent=curl/8") {
		t.Fatalf("expected normalized logfmt row, got %s", string(raw))
	}
}

func TestQueryElasticsearchStringAndDSL(t *testing.T) {
	var lastPath, lastBody string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		lastPath = r.URL.Path
		b, _ := io.ReadAll(r.Body)
		lastBody = string(b)
		_, _ = w.Write([]byte(`{"hits":{"hits":[{"_index":"velda-logs-2026","_source":{"@timestamp":"2026-12-06T16:00:00Z","method":"POST","internal_status":"rate_limited"}}]}}`))
	}))
	defer srv.Close()

	svc := &Service{}
	conn := &Connection{
		Provider: "elasticsearch",
		Endpoint: srv.URL,
		Settings: json.RawMessage(`{"index_pattern":"velda-logs-*","time_field":"@timestamp"}`),
	}
	raw, err := svc.QueryLogs(context.Background(), conn, LogsQueryInput{
		Query: "internal_status:rate_limited",
		Limit: 25,
	})
	if err != nil {
		t.Fatalf("query_string failed: %v", err)
	}
	if lastPath != "/velda-logs-*/_search" || !strings.Contains(lastBody, `"query_string"`) {
		t.Fatalf("unexpected ES query_string request: path=%s body=%s", lastPath, lastBody)
	}
	if !strings.Contains(string(raw), "internal_status=rate_limited") {
		t.Fatalf("unexpected ES normalized output: %s", string(raw))
	}

	rawDSL := `{"size":5,"query":{"match_all":{}}}`
	if _, err := svc.QueryLogs(context.Background(), conn, LogsQueryInput{Query: rawDSL}); err != nil {
		t.Fatalf("raw DSL failed: %v", err)
	}
	if lastBody != rawDSL {
		t.Fatalf("expected raw DSL passthrough, got %s", lastBody)
	}
}

func TestJaegerSearchAndWaterfall(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte(`{
			"data":[{
				"traceID":"abc123",
				"processes":{"p1":{"serviceName":"velda-edge","tags":[]}},
				"spans":[
					{"traceID":"abc123","spanID":"s1","operationName":"GET /v1/routes","startTime":1700000000000000,"duration":5000,"processID":"p1","tags":[{"key":"span.kind","value":"server"}]},
					{"traceID":"abc123","spanID":"s2","operationName":"upstream.proxy","startTime":1700000000001000,"duration":3000,"processID":"p1","references":[{"refType":"CHILD_OF","spanID":"s1"}],"tags":[{"key":"span.kind","value":"client"}]}
				]
			}]
		}`))
	}))
	defer srv.Close()

	svc := &Service{}
	conn := &Connection{Provider: "jaeger", Endpoint: srv.URL}

	searchRaw, err := svc.SearchTraces(context.Background(), conn, TracesSearchInput{Query: "service=velda-edge"})
	if err != nil {
		t.Fatalf("jaeger search failed: %v", err)
	}
	if !strings.Contains(string(searchRaw), `"traceID":"abc123"`) || !strings.Contains(string(searchRaw), `"rootServiceName":"velda-edge"`) {
		t.Fatalf("unexpected jaeger search response: %s", string(searchRaw))
	}

	detailRaw, err := svc.GetTrace(context.Background(), conn, "abc123")
	if err != nil {
		t.Fatalf("jaeger detail failed: %v", err)
	}
	if !strings.Contains(string(detailRaw), `"batches"`) || !strings.Contains(string(detailRaw), `"parentSpanId":"s1"`) {
		t.Fatalf("unexpected jaeger OTLP waterfall response: %s", string(detailRaw))
	}
}

func TestSecretSealOpenAndMask(t *testing.T) {
	svc := &Service{secrets: secretbox.New("velda-obs-test-secret-key")}
	sealed, err := svc.sealJSONFields(json.RawMessage(`{"type":"bearer","token":"super-secret-tok"}`), nil, "token")
	if err != nil {
		t.Fatalf("seal failed: %v", err)
	}
	if strings.Contains(string(sealed), "super-secret-tok") || !strings.Contains(string(sealed), "enc:v1:") {
		t.Fatalf("expected encrypted token, got %s", string(sealed))
	}
	preserved, err := svc.sealJSONFields(json.RawMessage(`{"type":"bearer","token":"••••••••"}`), sealed, "token")
	if err != nil {
		t.Fatalf("preserve failed: %v", err)
	}
	opened, err := svc.openJSONFields(preserved, "token")
	if err != nil || !strings.Contains(string(opened), "super-secret-tok") {
		t.Fatalf("expected decrypted token, got %s err=%v", string(opened), err)
	}
	masked := redactConnection(Connection{Auth: sealed})
	if !strings.Contains(string(masked.Auth), secretMask) || strings.Contains(string(masked.Auth), "enc:v1:") {
		t.Fatalf("expected masked token, got %s", string(masked.Auth))
	}
}
