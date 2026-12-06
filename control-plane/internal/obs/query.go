package obs

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/url"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type MetricsQueryInput struct {
	Query string
	Start string
	End   string
	Step  string
}

type LogsQueryInput struct {
	Query string
	Start string
	End   string
	Limit int
}

type TracesSearchInput struct {
	Query       string
	Limit       int
	Start       string
	End         string
	MinDuration string
	MaxDuration string
}

func (s *Service) QueryMetrics(ctx context.Context, conn *Connection, in MetricsQueryInput) (json.RawMessage, error) {
	q := strings.TrimSpace(in.Query)
	if q == "" {
		return nil, errx.Validation("empty_query", "metrics query is required")
	}
	cfg := parseSettings(conn.Settings)
	step := strings.TrimSpace(in.Step)
	if step == "" {
		step = strings.TrimSpace(cfg.DefaultStep)
	}
	params := url.Values{"query": {q}, "start": {in.Start}, "end": {in.End}}
	if step != "" {
		params.Set("step", step)
	}
	if extra := strings.TrimSpace(cfg.CustomQueryParams); extra != "" {
		if parsed, err := url.ParseQuery(extra); err == nil {
			for k, vals := range parsed {
				for _, v := range vals {
					params.Add(k, v)
				}
			}
		}
	}

	endpoint := conn.Endpoint + "/api/v1/query_range"
	if strings.EqualFold(strings.TrimSpace(cfg.HTTPMethod), http.MethodPost) {
		return proxyRequest(ctx, conn, http.MethodPost, endpoint, "application/x-www-form-urlencoded", []byte(params.Encode()))
	}
	return proxyGET(ctx, conn, endpoint+"?"+params.Encode())
}

func (s *Service) ListMetricNames(ctx context.Context, conn *Connection) (json.RawMessage, error) {
	return proxyGET(ctx, conn, conn.Endpoint+"/api/v1/label/__name__/values")
}

func (s *Service) QueryLogs(ctx context.Context, conn *Connection, in LogsQueryInput) (json.RawMessage, error) {
	q := strings.TrimSpace(in.Query)
	if q == "" {
		return nil, errx.Validation("empty_query", "log query is required")
	}
	cfg := parseSettings(conn.Settings)
	limit := in.Limit
	if limit <= 0 {
		if cfg.MaxLines > 0 {
			limit = cfg.MaxLines
		} else {
			limit = 200
		}
	}

	switch conn.Provider {
	case "clickhouse":
		return queryClickHouseLogs(ctx, conn, cfg, q)
	case "elasticsearch":
		return queryElasticsearchLogs(ctx, conn, cfg, q, in.Start, in.End, limit)
	default:
		params := url.Values{
			"query": {q},
			"start": {in.Start},
			"end":   {in.End},
			"limit": {strconv.Itoa(limit)},
		}
		return proxyGET(ctx, conn, conn.Endpoint+"/loki/api/v1/query_range?"+params.Encode())
	}
}

func (s *Service) ListLogLabels(ctx context.Context, conn *Connection) (json.RawMessage, error) {
	cfg := parseSettings(conn.Settings)
	switch conn.Provider {
	case "clickhouse":
		return listClickHouseColumns(ctx, conn, cfg)
	case "elasticsearch":
		return listElasticsearchFields(ctx, conn, cfg)
	default:
		return proxyGET(ctx, conn, conn.Endpoint+"/loki/api/v1/labels")
	}
}

func (s *Service) SearchTraces(ctx context.Context, conn *Connection, in TracesSearchInput) (json.RawMessage, error) {
	cfg := parseSettings(conn.Settings)
	limit := in.Limit
	if limit <= 0 {
		if cfg.SearchLimit > 0 {
			limit = cfg.SearchLimit
		} else {
			limit = 50
		}
	}
	switch conn.Provider {
	case "jaeger":
		return searchJaegerTraces(ctx, conn, in, limit)
	default:
		params := url.Values{"q": {in.Query}, "limit": {strconv.Itoa(limit)}}
		if v := strings.TrimSpace(in.Start); v != "" {
			params.Set("start", v)
		}
		if v := strings.TrimSpace(in.End); v != "" {
			params.Set("end", v)
		}
		if v := strings.TrimSpace(in.MinDuration); v != "" {
			params.Set("minDuration", v)
		}
		if v := strings.TrimSpace(in.MaxDuration); v != "" {
			params.Set("maxDuration", v)
		}
		return proxyGET(ctx, conn, conn.Endpoint+"/api/search?"+params.Encode())
	}
}

func (s *Service) GetTrace(ctx context.Context, conn *Connection, traceID string) (json.RawMessage, error) {
	switch conn.Provider {
	case "jaeger":
		return getJaegerTrace(ctx, conn, traceID)
	default:
		return proxyGET(ctx, conn, conn.Endpoint+"/api/traces/"+url.PathEscape(traceID))
	}
}

func queryClickHouseLogs(ctx context.Context, conn *Connection, cfg connSettings, userSQL string) (json.RawMessage, error) {
	dbName := strings.TrimSpace(cfg.Database)
	if dbName == "" {
		dbName = "default"
	}
	timeCol := strings.TrimSpace(cfg.TimeColumn)
	if timeCol == "" {
		timeCol = "timestamp"
	}
	params := url.Values{
		"database":       {dbName},
		"default_format": {"JSON"},
		"readonly":       {"1"},
	}
	raw, err := proxyRequest(ctx, conn, http.MethodPost, conn.Endpoint+"/?"+params.Encode(), "text/plain; charset=utf-8", []byte(userSQL))
	if err != nil {
		return nil, err
	}

	var chResp struct {
		Data []map[string]any `json:"data"`
	}
	if err := json.Unmarshal(raw, &chResp); err != nil {
		return nil, errx.BadGateway("obs_parse_failed", "clickhouse returned non-JSON response")
	}

	values := make([][2]string, 0, len(chResp.Data))
	for _, row := range chResp.Data {
		tsNs := extractTimestampNanos(row, timeCol, "timestamp", "ts", "ingress_time_nanos", "time")
		values = append(values, [2]string{strconv.FormatInt(tsNs, 10), formatMapAsLogfmt(row)})
	}
	stream := map[string]string{"provider": "clickhouse", "database": dbName}
	if t := strings.TrimSpace(cfg.Table); t != "" {
		stream["table"] = t
	}
	return marshalUnifiedLogs(stream, values)
}

func listClickHouseColumns(ctx context.Context, conn *Connection, cfg connSettings) (json.RawMessage, error) {
	tbl := strings.TrimSpace(cfg.Table)
	if tbl == "" || !isSafeSQLIdent(tbl) {
		return json.RawMessage(`{"status":"success","data":[]}`), nil
	}
	dbName := strings.TrimSpace(cfg.Database)
	if dbName == "" {
		dbName = "default"
	}
	params := url.Values{"database": {dbName}, "default_format": {"JSON"}, "readonly": {"1"}}
	raw, err := proxyRequest(ctx, conn, http.MethodPost, conn.Endpoint+"/?"+params.Encode(), "text/plain; charset=utf-8", []byte("DESCRIBE TABLE "+tbl))
	if err != nil {
		return nil, err
	}
	var resp struct {
		Data []struct {
			Name string `json:"name"`
		} `json:"data"`
	}
	if err := json.Unmarshal(raw, &resp); err != nil {
		return json.RawMessage(`{"status":"success","data":[]}`), nil
	}
	cols := make([]string, 0, len(resp.Data))
	for _, c := range resp.Data {
		if c.Name != "" {
			cols = append(cols, c.Name)
		}
	}
	return json.Marshal(map[string]any{"status": "success", "data": cols})
}

func queryElasticsearchLogs(ctx context.Context, conn *Connection, cfg connSettings, userQuery, startStr, endStr string, limit int) (json.RawMessage, error) {
	indexPattern := strings.TrimSpace(cfg.IndexPattern)
	if indexPattern == "" {
		indexPattern = "*"
	}
	timeField := strings.TrimSpace(cfg.TimeField)
	if timeField == "" {
		timeField = "@timestamp"
	}

	var body []byte
	if strings.HasPrefix(userQuery, "{") {
		if !json.Valid([]byte(userQuery)) {
			return nil, errx.Validation("invalid_es_dsl", "Elasticsearch JSON query DSL is not valid JSON")
		}
		body = []byte(userQuery)
	} else {
		must := []any{map[string]any{"query_string": map[string]any{"query": userQuery}}}
		if rng := buildESTimerange(startStr, endStr); rng != nil {
			must = append(must, map[string]any{"range": map[string]any{timeField: rng}})
		}
		payload := map[string]any{
			"size":  limit,
			"sort":  []any{map[string]any{timeField: map[string]any{"order": "desc", "unmapped_type": "date"}}},
			"query": map[string]any{"bool": map[string]any{"must": must}},
		}
		var err error
		body, err = json.Marshal(payload)
		if err != nil {
			return nil, err
		}
	}

	searchURL := conn.Endpoint + "/" + url.PathEscape(indexPattern) + "/_search"
	raw, err := proxyRequest(ctx, conn, http.MethodPost, searchURL, "application/json", body)
	if err != nil {
		return nil, err
	}

	var esResp struct {
		Hits struct {
			Hits []struct {
				Index  string         `json:"_index"`
				Source map[string]any `json:"_source"`
			} `json:"hits"`
		} `json:"hits"`
	}
	if err := json.Unmarshal(raw, &esResp); err != nil {
		return nil, errx.BadGateway("obs_parse_failed", "elasticsearch returned unexpected payload")
	}

	values := make([][2]string, 0, len(esResp.Hits.Hits))
	for _, h := range esResp.Hits.Hits {
		tsNs := extractTimestampNanos(h.Source, timeField, "@timestamp", "timestamp", "ts")
		values = append(values, [2]string{strconv.FormatInt(tsNs, 10), formatMapAsLogfmt(h.Source)})
	}
	stream := map[string]string{"provider": "elasticsearch", "index": indexPattern}
	return marshalUnifiedLogs(stream, values)
}

func listElasticsearchFields(ctx context.Context, conn *Connection, cfg connSettings) (json.RawMessage, error) {
	indexPattern := strings.TrimSpace(cfg.IndexPattern)
	if indexPattern == "" {
		indexPattern = "*"
	}
	raw, err := proxyGET(ctx, conn, conn.Endpoint+"/"+url.PathEscape(indexPattern)+"/_mapping")
	if err != nil {
		return nil, err
	}
	var mapping map[string]struct {
		Mappings struct {
			Properties map[string]any `json:"properties"`
		} `json:"mappings"`
	}
	if err := json.Unmarshal(raw, &mapping); err != nil {
		return json.RawMessage(`{"status":"success","data":[]}`), nil
	}
	seen := map[string]struct{}{}
	for _, idx := range mapping {
		for k := range idx.Mappings.Properties {
			seen[k] = struct{}{}
		}
	}
	fields := make([]string, 0, len(seen))
	for k := range seen {
		fields = append(fields, k)
	}
	sort.Strings(fields)
	return json.Marshal(map[string]any{"status": "success", "data": fields})
}

type jaegerTag struct {
	Key   string `json:"key"`
	Type  string `json:"type"`
	Value any    `json:"value"`
}

type jaegerSpan struct {
	TraceID       string      `json:"traceID"`
	SpanID        string      `json:"spanID"`
	OperationName string      `json:"operationName"`
	StartTime     int64       `json:"startTime"`
	Duration      int64       `json:"duration"`
	ProcessID     string      `json:"processID"`
	Tags          []jaegerTag `json:"tags"`
	References    []struct {
		RefType string `json:"refType"`
		SpanID  string `json:"spanID"`
	} `json:"references"`
}

type jaegerTrace struct {
	TraceID   string       `json:"traceID"`
	Spans     []jaegerSpan `json:"spans"`
	Processes map[string]struct {
		ServiceName string      `json:"serviceName"`
		Tags        []jaegerTag `json:"tags"`
	} `json:"processes"`
}

func searchJaegerTraces(ctx context.Context, conn *Connection, in TracesSearchInput, limit int) (json.RawMessage, error) {
	params := parseJaegerQueryParams(in.Query)
	if params.Get("service") == "" {
		return nil, errx.Validation("missing_service", "Jaeger search requires a service name (e.g. service=velda-edge)")
	}
	params.Set("limit", strconv.Itoa(limit))
	if v := unixSecToMicros(in.Start); v != "" {
		params.Set("start", v)
	}
	if v := unixSecToMicros(in.End); v != "" {
		params.Set("end", v)
	}
	if v := strings.TrimSpace(in.MinDuration); v != "" {
		params.Set("minDuration", v)
	}
	if v := strings.TrimSpace(in.MaxDuration); v != "" {
		params.Set("maxDuration", v)
	}

	raw, err := proxyGET(ctx, conn, conn.Endpoint+"/api/traces?"+params.Encode())
	if err != nil {
		return nil, err
	}
	var resp struct {
		Data []jaegerTrace `json:"data"`
	}
	if err := json.Unmarshal(raw, &resp); err != nil {
		return nil, errx.BadGateway("obs_parse_failed", "jaeger returned unexpected payload")
	}

	summaries := make([]map[string]any, 0, len(resp.Data))
	for _, tr := range resp.Data {
		if len(tr.Spans) == 0 {
			continue
		}
		root := tr.Spans[0]
		minStart := root.StartTime
		maxEnd := root.StartTime + root.Duration
		for _, sp := range tr.Spans {
			if len(sp.References) == 0 {
				root = sp
			}
			if sp.StartTime < minStart {
				minStart = sp.StartTime
			}
			if sp.StartTime+sp.Duration > maxEnd {
				maxEnd = sp.StartTime + sp.Duration
			}
		}
		svcName := tr.Processes[root.ProcessID].ServiceName
		summaries = append(summaries, map[string]any{
			"traceID":           tr.TraceID,
			"rootServiceName":   svcName,
			"rootTraceName":     root.OperationName,
			"startTimeUnixNano": strconv.FormatInt(minStart*1000, 10),
			"durationMs":        float64(maxEnd-minStart) / 1000.0,
		})
	}
	return json.Marshal(map[string]any{"traces": summaries})
}

func getJaegerTrace(ctx context.Context, conn *Connection, traceID string) (json.RawMessage, error) {
	raw, err := proxyGET(ctx, conn, conn.Endpoint+"/api/traces/"+url.PathEscape(traceID))
	if err != nil {
		return nil, err
	}
	var resp struct {
		Data []jaegerTrace `json:"data"`
	}
	if err := json.Unmarshal(raw, &resp); err != nil || len(resp.Data) == 0 {
		return nil, errx.NotFound("trace_not_found", "trace not found in Jaeger")
	}
	tr := resp.Data[0]

	byProc := map[string][]map[string]any{}
	for _, sp := range tr.Spans {
		parentID := ""
		for _, ref := range sp.References {
			if ref.RefType == "CHILD_OF" && ref.SpanID != "" {
				parentID = ref.SpanID
				break
			}
		}
		attrs := make([]map[string]any, 0, len(sp.Tags))
		kind := "SPAN_KIND_INTERNAL"
		isErr := false
		for _, tag := range sp.Tags {
			if tag.Key == "span.kind" {
				switch strings.ToLower(fmt.Sprint(tag.Value)) {
				case "server":
					kind = "SPAN_KIND_SERVER"
				case "client":
					kind = "SPAN_KIND_CLIENT"
				}
			}
			if tag.Key == "error" && (tag.Value == true || fmt.Sprint(tag.Value) == "true") {
				isErr = true
			}
			attrs = append(attrs, map[string]any{
				"key":   tag.Key,
				"value": map[string]any{"stringValue": fmt.Sprint(tag.Value)},
			})
		}
		otlpSpan := map[string]any{
			"traceId":           sp.TraceID,
			"spanId":            sp.SpanID,
			"parentSpanId":      parentID,
			"name":              sp.OperationName,
			"kind":              kind,
			"startTimeUnixNano": strconv.FormatInt(sp.StartTime*1000, 10),
			"endTimeUnixNano":   strconv.FormatInt((sp.StartTime+sp.Duration)*1000, 10),
			"attributes":        attrs,
		}
		if isErr {
			otlpSpan["status"] = map[string]any{"code": "STATUS_CODE_ERROR"}
		}
		byProc[sp.ProcessID] = append(byProc[sp.ProcessID], otlpSpan)
	}

	batches := make([]map[string]any, 0, len(byProc))
	for pid, spans := range byProc {
		proc := tr.Processes[pid]
		resAttrs := []map[string]any{
			{"key": "service.name", "value": map[string]any{"stringValue": proc.ServiceName}},
		}
		for _, t := range proc.Tags {
			resAttrs = append(resAttrs, map[string]any{
				"key":   t.Key,
				"value": map[string]any{"stringValue": fmt.Sprint(t.Value)},
			})
		}
		batches = append(batches, map[string]any{
			"resource":   map[string]any{"attributes": resAttrs},
			"scopeSpans": []map[string]any{{"scope": map[string]any{"name": "jaeger"}, "spans": spans}},
		})
	}
	return json.Marshal(map[string]any{"batches": batches})
}

func parseJaegerQueryParams(input string) url.Values {
	params := url.Values{}
	trimmed := strings.TrimSpace(input)
	if trimmed == "" {
		return params
	}
	if !strings.Contains(trimmed, "=") {
		params.Set("service", trimmed)
		return params
	}
	tags := map[string]string{}
	for _, tok := range strings.Fields(trimmed) {
		k, v, ok := strings.Cut(tok, "=")
		if !ok {
			continue
		}
		v = strings.Trim(v, `"'`)
		switch strings.ToLower(k) {
		case "service":
			params.Set("service", v)
		case "operation":
			params.Set("operation", v)
		case "tags":
			params.Set("tags", v)
		case "minduration":
			params.Set("minDuration", v)
		case "maxduration":
			params.Set("maxDuration", v)
		default:
			tags[k] = v
		}
	}
	if len(tags) > 0 && params.Get("tags") == "" {
		if b, err := json.Marshal(tags); err == nil {
			params.Set("tags", string(b))
		}
	}
	return params
}

func unixSecToMicros(secStr string) string {
	n, err := strconv.ParseInt(strings.TrimSpace(secStr), 10, 64)
	if err != nil || n <= 0 {
		return ""
	}
	return strconv.FormatInt(n*1_000_000, 10)
}

func buildESTimerange(startNsStr, endNsStr string) map[string]any {
	rng := map[string]any{}
	if n, err := strconv.ParseInt(strings.TrimSpace(startNsStr), 10, 64); err == nil && n > 0 {
		rng["gte"] = n / 1_000_000
	}
	if n, err := strconv.ParseInt(strings.TrimSpace(endNsStr), 10, 64); err == nil && n > 0 {
		rng["lte"] = n / 1_000_000
	}
	if len(rng) == 0 {
		return nil
	}
	return rng
}

func extractTimestampNanos(row map[string]any, keys ...string) int64 {
	for _, k := range keys {
		val, ok := row[k]
		if !ok || val == nil {
			continue
		}
		switch v := val.(type) {
		case float64:
			n := int64(v)
			if n > 1e16 {
				return n
			}
			if n > 1e12 {
				return n * 1_000_000
			}
			return n * 1_000_000_000
		case string:
			if n, err := strconv.ParseInt(v, 10, 64); err == nil {
				if n > 1e16 {
					return n
				}
				if n > 1e12 {
					return n * 1_000_000
				}
				return n * 1_000_000_000
			}
			for _, layout := range []string{time.RFC3339Nano, time.RFC3339, "2006-01-02 15:04:05.999999999", "2006-01-02 15:04:05"} {
				if t, err := time.Parse(layout, v); err == nil {
					return t.UnixNano()
				}
			}
		}
	}
	return time.Now().UnixNano()
}

func formatMapAsLogfmt(row map[string]any) string {
	keys := make([]string, 0, len(row))
	for k := range row {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	var b strings.Builder
	for i, k := range keys {
		if i > 0 {
			b.WriteByte(' ')
		}
		val := fmt.Sprint(row[k])
		b.WriteString(k)
		b.WriteByte('=')
		if strings.ContainsAny(val, " \t\n\"") {
			b.WriteString(strconv.Quote(val))
		} else {
			b.WriteString(val)
		}
	}
	return b.String()
}

func marshalUnifiedLogs(stream map[string]string, values [][2]string) (json.RawMessage, error) {
	result := []any{}
	if len(values) > 0 {
		result = append(result, map[string]any{"stream": stream, "values": values})
	}
	return json.Marshal(map[string]any{
		"status": "success",
		"data":   map[string]any{"result": result},
	})
}

func isSafeSQLIdent(s string) bool {
	if s == "" || len(s) > 128 {
		return false
	}
	for _, r := range s {
		if !((r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') || r == '_' || r == '.') {
			return false
		}
	}
	return true
}
