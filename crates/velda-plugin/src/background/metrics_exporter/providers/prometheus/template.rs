use velda_core::lut::Reason;
use velda_observability::{MetricsSnapshot, TOTAL_PIPELINE_SLOTS};

use crate::error::PluginError;
use velda_core::lut::decimal::{fast_write_i64, fast_write_u64};

const HELP_TYPE_REQUESTS_TOTAL: &[u8] = b"\
# HELP velda_requests_total Total number of requests processed across all pipeline dimensions.\n\
# TYPE velda_requests_total counter\n";

const HELP_TYPE_ACTIVE_STREAMS: &[u8] = b"\
# HELP velda_active_streams Current number of active in-flight streams.\n\
# TYPE velda_active_streams gauge\n";

const HELP_TYPE_BYTES_RX: &[u8] = b"\
# HELP velda_bytes_rx_total Total payload bytes received from downstream.\n\
# TYPE velda_bytes_rx_total counter\n";

const HELP_TYPE_BYTES_TX: &[u8] = b"\
# HELP velda_bytes_tx_total Total payload bytes transmitted to downstream.\n\
# TYPE velda_bytes_tx_total counter\n";

const HELP_TYPE_DURATION: &[u8] = b"\
# HELP velda_request_duration_seconds Request duration latency histogram in seconds.\n\
# TYPE velda_request_duration_seconds histogram\n";

const HELP_TYPE_TTFB: &[u8] = b"\
# HELP velda_request_ttfb_seconds Time to first byte latency histogram in seconds.\n\
# TYPE velda_request_ttfb_seconds histogram\n";

const SKELETON_CONNECTIONS_TOTAL: &[u8] = b"\
# HELP velda_connections_total Total established L4 downstream connections.\n\
# TYPE velda_connections_total counter\n\
velda_connections_total ";

const SKELETON_CONNECTIONS_ACTIVE: &[u8] = b"\
# HELP velda_connections_active Number of active L4 downstream connections.\n\
# TYPE velda_connections_active gauge\n\
velda_connections_active ";

const SKELETON_CONNECTIONS_REJECTED: &[u8] = b"\
# HELP velda_connections_rejected_total Total rejected L4 connections.\n\
# TYPE velda_connections_rejected_total counter\n\
velda_connections_rejected_total ";

const SKELETON_TLS_HANDSHAKES: &[u8] = b"\
# HELP velda_tls_handshakes_total Total successful TLS handshakes.\n\
# TYPE velda_tls_handshakes_total counter\n\
velda_tls_handshakes_total ";

const SKELETON_TLS_ERRORS: &[u8] = b"\
# HELP velda_tls_handshake_errors_total Total failed TLS handshakes.\n\
# TYPE velda_tls_handshake_errors_total counter\n\
velda_tls_handshake_errors_total ";

const SKELETON_H2_RST: &[u8] = b"\
# HELP velda_h2_rst_stream_total Total HTTP/2 RST_STREAM frames encountered.\n\
# TYPE velda_h2_rst_stream_total counter\n\
velda_h2_rst_stream_total ";

const SKELETON_CONFIG_RELOADS: &[u8] = b"\
# HELP velda_config_reloads_total Total configuration reload cycles performed.\n\
# TYPE velda_config_reloads_total counter\n\
velda_config_reloads_total ";

const SKELETON_CONFIG_ERRORS: &[u8] = b"\
# HELP velda_config_reload_errors_total Total failed configuration reload cycles.\n\
# TYPE velda_config_reload_errors_total counter\n\
velda_config_reload_errors_total ";

const SKELETON_POOL_CONTAINERS: &[u8] = b"\
# HELP velda_pool_containers_active Total active SubPool key containers resident in memory.\n\
# TYPE velda_pool_containers_active gauge\n\
velda_pool_containers_active ";

const SKELETON_POOL_IDLE: &[u8] = b"\
# HELP velda_pool_connections_idle Sequential upstream connections currently idle in pool.\n\
# TYPE velda_pool_connections_idle gauge\n\
velda_pool_connections_idle ";

const SKELETON_POOL_LEASED: &[u8] = b"\
# HELP velda_pool_connections_leased Sequential upstream connections actively checked out and in use.\n\
# TYPE velda_pool_connections_leased gauge\n\
velda_pool_connections_leased ";

const SKELETON_POOL_MULTIPLEXED: &[u8] = b"\
# HELP velda_pool_connections_multiplexed Multiplexed upstream connections currently active.\n\
# TYPE velda_pool_connections_multiplexed gauge\n\
velda_pool_connections_multiplexed ";

const SKELETON_POOL_MUX_STREAMS: &[u8] = b"\
# HELP velda_pool_multiplexed_active_streams Active concurrent streams across all multiplexed connections.\n\
# TYPE velda_pool_multiplexed_active_streams gauge\n\
velda_pool_multiplexed_active_streams ";

const SKELETON_POOL_HITS: &[u8] = b"\
# HELP velda_pool_lease_hits_total Upstream connection leases satisfied from warm pool.\n\
# TYPE velda_pool_lease_hits_total counter\n\
velda_pool_lease_hits_total ";

const SKELETON_POOL_MISSES: &[u8] = b"\
# HELP velda_pool_lease_misses_total Upstream connection leases requiring fresh socket establishment.\n\
# TYPE velda_pool_lease_misses_total counter\n\
velda_pool_lease_misses_total ";

const SKELETON_POOL_TIMEOUTS: &[u8] = b"\
# HELP velda_pool_lease_timeouts_total Upstream connection leases that timed out waiting for connection.\n\
# TYPE velda_pool_lease_timeouts_total counter\n\
velda_pool_lease_timeouts_total ";

const SKELETON_POOL_RELEASES: &[u8] = b"\
# HELP velda_pool_lease_releases_total Upstream connection leases returned to the pool.\n\
# TYPE velda_pool_lease_releases_total counter\n\
velda_pool_lease_releases_total ";

const SKELETON_POOL_CREATED: &[u8] = b"\
# HELP velda_pool_connections_created_total Cumulative count of physical upstream connections created.\n\
# TYPE velda_pool_connections_created_total counter\n\
velda_pool_connections_created_total ";

const HELP_TYPE_POOL_EVICTIONS: &[u8] = b"\
# HELP velda_pool_evictions_total Cumulative connection evictions categorized by reason.\n\
# TYPE velda_pool_evictions_total counter\n";

const PREFIX_EVICTION_IDLE: &[u8] = b"velda_pool_evictions_total{reason=\"idle_timeout\"} ";
const PREFIX_EVICTION_MAX_LIFE: &[u8] = b"velda_pool_evictions_total{reason=\"max_lifetime\"} ";
const PREFIX_EVICTION_GOAWAY: &[u8] = b"velda_pool_evictions_total{reason=\"goaway\"} ";
const PREFIX_EVICTION_UNHEALTHY: &[u8] = b"velda_pool_evictions_total{reason=\"unhealthy\"} ";
const PREFIX_EVICTION_CAPACITY: &[u8] =
    b"velda_pool_evictions_total{reason=\"capacity_exceeded\"} ";

const HELP_TYPE_POOL_LIFESPAN: &[u8] = b"\
# HELP velda_pool_connection_lifespan_seconds Upstream connection lifespan distribution in seconds.\n\
# TYPE velda_pool_connection_lifespan_seconds histogram\n";

const PREFIX_LIFESPAN_5: &[u8] = b"velda_pool_connection_lifespan_seconds_bucket{le=\"5\"} ";
const PREFIX_LIFESPAN_30: &[u8] = b"velda_pool_connection_lifespan_seconds_bucket{le=\"30\"} ";
const PREFIX_LIFESPAN_300: &[u8] = b"velda_pool_connection_lifespan_seconds_bucket{le=\"300\"} ";
const PREFIX_LIFESPAN_1800: &[u8] = b"velda_pool_connection_lifespan_seconds_bucket{le=\"1800\"} ";
const PREFIX_LIFESPAN_3600: &[u8] = b"velda_pool_connection_lifespan_seconds_bucket{le=\"3600\"} ";
const PREFIX_LIFESPAN_INF: &[u8] = b"velda_pool_connection_lifespan_seconds_bucket{le=\"+Inf\"} ";
const PREFIX_LIFESPAN_COUNT: &[u8] = b"velda_pool_connection_lifespan_seconds_count ";

const SKELETON_CONTAINER_EXECUTIONS: &[u8] = b"\
# HELP velda_container_executions_total Cumulative serverless container invocations.\n\
# TYPE velda_container_executions_total counter\n\
velda_container_executions_total ";

const HELP_TYPE_CONTAINER_ACTIONS: &[u8] = b"\
# HELP velda_container_actions_total Cumulative container outcomes grouped by action.\n\
# TYPE velda_container_actions_total counter\n";

const PREFIX_CONTAINER_ACTIONS: [&[u8]; 3] = [
    b"velda_container_actions_total{action=\"continue\"} ",
    b"velda_container_actions_total{action=\"respond\"} ",
    b"velda_container_actions_total{action=\"reject\"} ",
];

const HELP_TYPE_CONTAINER_TRAPS: &[u8] = b"\
# HELP velda_container_traps_total Cumulative container traps grouped by trap reason.\n\
# TYPE velda_container_traps_total counter\n";

const PREFIX_CONTAINER_TRAPS: [(usize, &[u8]); 13] = [
    (1, b"velda_container_traps_total{reason=\"out_of_fuel\"} "),
    (2, b"velda_container_traps_total{reason=\"oob_memory\"} "),
    (3, b"velda_container_traps_total{reason=\"rodata_write\"} "),
    (4, b"velda_container_traps_total{reason=\"div_by_zero\"} "),
    (5, b"velda_container_traps_total{reason=\"int_overflow\"} "),
    (
        6,
        b"velda_container_traps_total{reason=\"invalid_float_to_int\"} ",
    ),
    (7, b"velda_container_traps_total{reason=\"unreachable\"} "),
    (
        8,
        b"velda_container_traps_total{reason=\"call_depth_exceeded\"} ",
    ),
    (
        9,
        b"velda_container_traps_total{reason=\"stack_overflow\"} ",
    ),
    (
        10,
        b"velda_container_traps_total{reason=\"indirect_call_undefined\"} ",
    ),
    (
        11,
        b"velda_container_traps_total{reason=\"indirect_call_type_mismatch\"} ",
    ),
    (12, b"velda_container_traps_total{reason=\"host_trap\"} "),
    (
        13,
        b"velda_container_traps_total{reason=\"out_of_memory\"} ",
    ),
];

const SKELETON_CONTAINER_FUEL: &[u8] = b"\
# HELP velda_container_fuel_used_total Cumulative Wasm fuel consumed by containers.\n\
# TYPE velda_container_fuel_used_total counter\n\
velda_container_fuel_used_total ";

const SKELETON_CONTAINER_HOST_CALLS: &[u8] = b"\
# HELP velda_container_host_calls_total Cumulative host ABI calls invoked by containers.\n\
# TYPE velda_container_host_calls_total counter\n\
velda_container_host_calls_total ";

const SKELETON_CONTAINER_DIRTY_PAGES: &[u8] = b"\
# HELP velda_container_dirty_pages_total Cumulative dirty memory pages touched by containers.\n\
# TYPE velda_container_dirty_pages_total counter\n\
velda_container_dirty_pages_total ";

const SKELETON_CONTAINER_LOG_BYTES: &[u8] = b"\
# HELP velda_container_log_bytes_total Cumulative container log bytes emitted.\n\
# TYPE velda_container_log_bytes_total counter\n\
velda_container_log_bytes_total ";

const SKELETON_CONTAINER_LOG_TRUNCATED: &[u8] = b"\
# HELP velda_container_log_truncated_total Cumulative container invocations with truncated log buffers.\n\
# TYPE velda_container_log_truncated_total counter\n\
velda_container_log_truncated_total ";

const HELP_TYPE_CONTAINER_DURATION: &[u8] = b"\
# HELP velda_container_duration_seconds Container execution duration histogram in seconds.\n\
# TYPE velda_container_duration_seconds histogram\n";

const PREFIX_CONTAINER_DUR_1US: &[u8] =
    b"velda_container_duration_seconds_bucket{le=\"0.000001\"} ";
const PREFIX_CONTAINER_DUR_5US: &[u8] =
    b"velda_container_duration_seconds_bucket{le=\"0.000005\"} ";
const PREFIX_CONTAINER_DUR_20US: &[u8] =
    b"velda_container_duration_seconds_bucket{le=\"0.00002\"} ";
const PREFIX_CONTAINER_DUR_100US: &[u8] =
    b"velda_container_duration_seconds_bucket{le=\"0.0001\"} ";
const PREFIX_CONTAINER_DUR_500US: &[u8] =
    b"velda_container_duration_seconds_bucket{le=\"0.0005\"} ";
const PREFIX_CONTAINER_DUR_2MS: &[u8] = b"velda_container_duration_seconds_bucket{le=\"0.002\"} ";
const PREFIX_CONTAINER_DUR_10MS: &[u8] = b"velda_container_duration_seconds_bucket{le=\"0.01\"} ";
const PREFIX_CONTAINER_DUR_INF: &[u8] = b"velda_container_duration_seconds_bucket{le=\"+Inf\"} ";
const PREFIX_CONTAINER_DUR_COUNT: &[u8] = b"velda_container_duration_seconds_count ";

const SKELETON_AI_REQUESTS: &[u8] = b"\n\
# HELP velda_ai_requests_total Cumulative AI Gateway requests.\n\
# TYPE velda_ai_requests_total counter\n\
velda_ai_requests_total ";

const HELP_TYPE_AI_STATUS: &[u8] = b"\n\
# HELP velda_ai_responses_total Cumulative AI Gateway responses by status class.\n\
# TYPE velda_ai_responses_total counter\n";
const PREFIX_AI_STATUS_OK: &[u8] = b"velda_ai_responses_total{class=\"2xx\"} ";
const PREFIX_AI_STATUS_4XX: &[u8] = b"velda_ai_responses_total{class=\"4xx\"} ";
const PREFIX_AI_STATUS_5XX: &[u8] = b"velda_ai_responses_total{class=\"5xx\"} ";

const SKELETON_AI_QUOTA_REJECTED: &[u8] = b"\n\
# HELP velda_ai_quota_rejected_total Cumulative AI requests rejected by token or inflight quota.\n\
# TYPE velda_ai_quota_rejected_total counter\n\
velda_ai_quota_rejected_total ";

const SKELETON_AI_QUOTA_FAIL_CLOSED: &[u8] = b"\n\
# HELP velda_ai_quota_store_fail_closed_total Cumulative AI requests fail-closed due to ETP quota store unavailability.\n\
# TYPE velda_ai_quota_store_fail_closed_total counter\n\
velda_ai_quota_store_fail_closed_total ";

const SKELETON_AI_MODEL_UNAVAILABLE: &[u8] = b"\n\
# HELP velda_ai_model_unavailable_total Cumulative AI requests returning 503 model_unavailable.\n\
# TYPE velda_ai_model_unavailable_total counter\n\
velda_ai_model_unavailable_total ";

const SKELETON_AI_MISSING_USAGE: &[u8] = b"\n\
# HELP velda_ai_missing_usage_total Cumulative upstream LLM responses missing OpenAI token usage.\n\
# TYPE velda_ai_missing_usage_total counter\n\
velda_ai_missing_usage_total ";

const HELP_TYPE_AI_GUARDRAIL: &[u8] = b"\n\
# HELP velda_ai_guardrail_events_total Cumulative AI L1 guardrail actions triggered.\n\
# TYPE velda_ai_guardrail_events_total counter\n";
const PREFIX_AI_GUARDRAIL_BLOCKED: &[u8] =
    b"velda_ai_guardrail_events_total{action=\"input_blocked\"} ";
const PREFIX_AI_GUARDRAIL_REDACTED: &[u8] =
    b"velda_ai_guardrail_events_total{action=\"input_redacted\"} ";
const PREFIX_AI_GUARDRAIL_OUTPUT_BLOCKED: &[u8] =
    b"velda_ai_guardrail_events_total{action=\"output_blocked\"} ";

const HELP_TYPE_AI_CACHE: &[u8] = b"\n\
# HELP velda_ai_cache_hits_total Cumulative AI Gateway prompt/semantic cache hits by tier.\n\
# TYPE velda_ai_cache_hits_total counter\n";
const PREFIX_AI_CACHE_EXACT: &[u8] = b"velda_ai_cache_hits_total{tier=\"exact\"} ";
const PREFIX_AI_CACHE_SEMANTIC: &[u8] = b"velda_ai_cache_hits_total{tier=\"semantic\"} ";

const SKELETON_AI_CACHE_TOKENS_SAVED: &[u8] = b"\n\
# HELP velda_ai_cache_tokens_saved_total Cumulative LLM tokens saved by AI prompt/semantic cache hits.\n\
# TYPE velda_ai_cache_tokens_saved_total counter\n\
velda_ai_cache_tokens_saved_total ";

const HELP_TYPE_AI_TOKENS: &[u8] = b"\n\
# HELP velda_ai_tokens_total Cumulative LLM tokens metered by direction.\n\
# TYPE velda_ai_tokens_total counter\n";
const PREFIX_AI_TOKENS_IN: &[u8] = b"velda_ai_tokens_total{direction=\"input\"} ";
const PREFIX_AI_TOKENS_OUT: &[u8] = b"velda_ai_tokens_total{direction=\"output\"} ";

const SKELETON_AI_ACTIVE_INFLIGHT: &[u8] = b"\n\
# HELP velda_ai_active_inflight Current in-flight AI Gateway streams.\n\
# TYPE velda_ai_active_inflight gauge\n\
velda_ai_active_inflight ";

const HELP_TYPE_AI_TTFT: &[u8] = b"\n\
# HELP velda_ai_ttft_ms AI Gateway Time-To-First-Token histogram in milliseconds.\n\
# TYPE velda_ai_ttft_ms histogram\n";
const PREFIX_AI_TTFT_BUCKETS: [&[u8]; 12] = [
    b"velda_ai_ttft_ms_bucket{le=\"50\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"100\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"200\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"350\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"500\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"750\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"1000\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"2000\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"5000\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"10000\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"30000\"} ",
    b"velda_ai_ttft_ms_bucket{le=\"+Inf\"} ",
];
const PREFIX_AI_TTFT_SUM: &[u8] = b"velda_ai_ttft_ms_sum ";
const PREFIX_AI_TTFT_COUNT: &[u8] = b"velda_ai_ttft_ms_count ";

const HELP_TYPE_AI_TPOT: &[u8] = b"\n\
# HELP velda_ai_tpot_ms AI Gateway Time-Per-Output-Token histogram in milliseconds.\n\
# TYPE velda_ai_tpot_ms histogram\n";
const PREFIX_AI_TPOT_BUCKETS: [&[u8]; 10] = [
    b"velda_ai_tpot_ms_bucket{le=\"5\"} ",
    b"velda_ai_tpot_ms_bucket{le=\"10\"} ",
    b"velda_ai_tpot_ms_bucket{le=\"20\"} ",
    b"velda_ai_tpot_ms_bucket{le=\"35\"} ",
    b"velda_ai_tpot_ms_bucket{le=\"50\"} ",
    b"velda_ai_tpot_ms_bucket{le=\"75\"} ",
    b"velda_ai_tpot_ms_bucket{le=\"100\"} ",
    b"velda_ai_tpot_ms_bucket{le=\"200\"} ",
    b"velda_ai_tpot_ms_bucket{le=\"500\"} ",
    b"velda_ai_tpot_ms_bucket{le=\"+Inf\"} ",
];
const PREFIX_AI_TPOT_SUM: &[u8] = b"velda_ai_tpot_ms_sum ";
const PREFIX_AI_TPOT_COUNT: &[u8] = b"velda_ai_tpot_ms_count ";

struct PipelineSlotPrefixes {
    status_requests: Box<[Box<[u8]>]>,
    active_streams: Box<[u8]>,
    bytes_rx: Box<[u8]>,
    bytes_tx: Box<[u8]>,
    duration_buckets: [Box<[u8]>; 7],
    duration_count: Box<[u8]>,
    ttfb_buckets: [Box<[u8]>; 6],
    ttfb_count: Box<[u8]>,
}

impl PipelineSlotPrefixes {
    fn new(pipe: velda_core::PipeKind) -> Self {
        let d = pipe.downstream_protocol().as_str();
        let u = pipe.upstream_protocol().as_str();
        let p = pipe.strategy_str();

        let status_requests: Box<[Box<[u8]>]> = Reason::ALL
            .iter()
            .map(|status| {
                let name = status.as_str();
                format!("velda_requests_total{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",reason=\"{name}\"}} ")
                    .into_bytes()
                    .into_boxed_slice()
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();

        let active_streams =
            format!("velda_active_streams{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\"}} ")
                .into_bytes()
                .into_boxed_slice();

        let bytes_rx =
            format!("velda_bytes_rx_total{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\"}} ")
                .into_bytes()
                .into_boxed_slice();

        let bytes_tx =
            format!("velda_bytes_tx_total{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\"}} ")
                .into_bytes()
                .into_boxed_slice();

        let dur_les = ["0.001", "0.005", "0.01", "0.05", "0.25", "1.0", "+Inf"];
        let duration_buckets = [
            format!("velda_request_duration_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", dur_les[0]).into_bytes().into_boxed_slice(),
            format!("velda_request_duration_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", dur_les[1]).into_bytes().into_boxed_slice(),
            format!("velda_request_duration_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", dur_les[2]).into_bytes().into_boxed_slice(),
            format!("velda_request_duration_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", dur_les[3]).into_bytes().into_boxed_slice(),
            format!("velda_request_duration_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", dur_les[4]).into_bytes().into_boxed_slice(),
            format!("velda_request_duration_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", dur_les[5]).into_bytes().into_boxed_slice(),
            format!("velda_request_duration_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", dur_les[6]).into_bytes().into_boxed_slice(),
        ];

        let duration_count = format!("velda_request_duration_seconds_count{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\"}} ")
            .into_bytes()
            .into_boxed_slice();

        let ttfb_les = ["0.001", "0.005", "0.01", "0.05", "0.25", "+Inf"];
        let ttfb_buckets = [
            format!("velda_request_ttfb_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", ttfb_les[0]).into_bytes().into_boxed_slice(),
            format!("velda_request_ttfb_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", ttfb_les[1]).into_bytes().into_boxed_slice(),
            format!("velda_request_ttfb_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", ttfb_les[2]).into_bytes().into_boxed_slice(),
            format!("velda_request_ttfb_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", ttfb_les[3]).into_bytes().into_boxed_slice(),
            format!("velda_request_ttfb_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", ttfb_les[4]).into_bytes().into_boxed_slice(),
            format!("velda_request_ttfb_seconds_bucket{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\",le=\"{}\"}} ", ttfb_les[5]).into_bytes().into_boxed_slice(),
        ];

        let ttfb_count = format!(
            "velda_request_ttfb_seconds_count{{downstream=\"{d}\",upstream=\"{u}\",pipe=\"{p}\"}} "
        )
        .into_bytes()
        .into_boxed_slice();

        Self {
            status_requests,
            active_streams,
            bytes_rx,
            bytes_tx,
            duration_buckets,
            duration_count,
            ttfb_buckets,
            ttfb_count,
        }
    }
}

pub(super) struct PrometheusTemplate {
    slots: Box<[PipelineSlotPrefixes; TOTAL_PIPELINE_SLOTS]>,
}

impl PrometheusTemplate {
    pub(super) fn new() -> Self {
        let mut slots_vec = Vec::with_capacity(TOTAL_PIPELINE_SLOTS);
        for &pipe in &velda_core::lut::PipeKind::ALL {
            slots_vec.push(PipelineSlotPrefixes::new(pipe));
        }
        let boxed_slice = slots_vec.into_boxed_slice();
        let slots = match boxed_slice.try_into() {
            Ok(arr) => arr,
            Err(_) => unreachable!("TOTAL_PIPELINE_SLOTS is exactly 64"),
        };
        Self { slots }
    }

    pub(super) fn format_snapshot_into(
        &self,
        snapshot: &MetricsSnapshot,
        buf: &mut Vec<u8>,
        max_buffer_size_bytes: usize,
    ) -> Result<(), PluginError> {
        buf.clear();

        let estimated_bytes = snapshot.pipelines.len() * 640 + 2048;
        buf.reserve(estimated_bytes);

        buf.extend_from_slice(HELP_TYPE_REQUESTS_TOTAL);
        for p in &snapshot.pipelines {
            let slot = &self.slots[p.pipe as usize];
            let mut mask = p.status_mask;
            while mask != 0 {
                let idx = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                buf.extend_from_slice(&slot.status_requests[idx]);
                fast_write_u64(buf, p.status_counts[idx]);
                buf.push(b'\n');
            }
        }

        buf.extend_from_slice(HELP_TYPE_ACTIVE_STREAMS);
        for p in &snapshot.pipelines {
            let slot = &self.slots[p.pipe as usize];

            buf.extend_from_slice(&slot.active_streams);
            fast_write_i64(buf, p.active_streams);
            buf.push(b'\n');
        }

        buf.extend_from_slice(HELP_TYPE_BYTES_RX);
        for p in &snapshot.pipelines {
            let slot = &self.slots[p.pipe as usize];

            buf.extend_from_slice(&slot.bytes_rx);
            fast_write_u64(buf, p.bytes_rx);
            buf.push(b'\n');
        }

        buf.extend_from_slice(HELP_TYPE_BYTES_TX);
        for p in &snapshot.pipelines {
            let slot = &self.slots[p.pipe as usize];

            buf.extend_from_slice(&slot.bytes_tx);
            fast_write_u64(buf, p.bytes_tx);
            buf.push(b'\n');
        }

        buf.extend_from_slice(HELP_TYPE_DURATION);
        for p in &snapshot.pipelines {
            let slot = &self.slots[p.pipe as usize];
            let total_count = p.duration_le_1000ms.saturating_add(p.duration_gt_1000ms);

            buf.extend_from_slice(&slot.duration_buckets[0]);
            fast_write_u64(buf, p.duration_le_1ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.duration_buckets[1]);
            fast_write_u64(buf, p.duration_le_5ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.duration_buckets[2]);
            fast_write_u64(buf, p.duration_le_10ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.duration_buckets[3]);
            fast_write_u64(buf, p.duration_le_50ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.duration_buckets[4]);
            fast_write_u64(buf, p.duration_le_250ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.duration_buckets[5]);
            fast_write_u64(buf, p.duration_le_1000ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.duration_buckets[6]);
            fast_write_u64(buf, total_count);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.duration_count);
            fast_write_u64(buf, total_count);
            buf.push(b'\n');
        }

        buf.extend_from_slice(HELP_TYPE_TTFB);
        for p in &snapshot.pipelines {
            let slot = &self.slots[p.pipe as usize];
            let total_ttfb = p.ttfb_le_250ms.saturating_add(p.ttfb_gt_250ms);

            buf.extend_from_slice(&slot.ttfb_buckets[0]);
            fast_write_u64(buf, p.ttfb_le_1ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.ttfb_buckets[1]);
            fast_write_u64(buf, p.ttfb_le_5ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.ttfb_buckets[2]);
            fast_write_u64(buf, p.ttfb_le_10ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.ttfb_buckets[3]);
            fast_write_u64(buf, p.ttfb_le_50ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.ttfb_buckets[4]);
            fast_write_u64(buf, p.ttfb_le_250ms);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.ttfb_buckets[5]);
            fast_write_u64(buf, total_ttfb);
            buf.push(b'\n');

            buf.extend_from_slice(&slot.ttfb_count);
            fast_write_u64(buf, total_ttfb);
            buf.push(b'\n');
        }

        buf.extend_from_slice(SKELETON_CONNECTIONS_TOTAL);
        fast_write_u64(buf, snapshot.global.connections_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_CONNECTIONS_ACTIVE);
        fast_write_i64(buf, snapshot.global.connections_active);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_CONNECTIONS_REJECTED);
        fast_write_u64(buf, snapshot.global.connections_rejected);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_TLS_HANDSHAKES);
        fast_write_u64(buf, snapshot.global.tls_handshakes_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_TLS_ERRORS);
        fast_write_u64(buf, snapshot.global.tls_handshake_errors);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_H2_RST);
        fast_write_u64(buf, snapshot.global.h2_rst_stream_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_CONFIG_RELOADS);
        fast_write_u64(buf, snapshot.global.config_reloads_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_CONFIG_ERRORS);
        fast_write_u64(buf, snapshot.global.config_reload_errors);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_POOL_CONTAINERS);
        fast_write_u64(buf, snapshot.pool.pool_containers_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_POOL_IDLE);
        fast_write_u64(buf, snapshot.pool.connections_idle);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_POOL_LEASED);
        fast_write_i64(buf, snapshot.pool.connections_leased);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_POOL_MULTIPLEXED);
        fast_write_u64(buf, snapshot.pool.connections_multiplexed);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_POOL_MUX_STREAMS);
        fast_write_i64(buf, snapshot.pool.multiplexed_active_streams);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_POOL_HITS);
        fast_write_u64(buf, snapshot.pool.lease_hits_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_POOL_MISSES);
        fast_write_u64(buf, snapshot.pool.lease_misses_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_POOL_TIMEOUTS);
        fast_write_u64(buf, snapshot.pool.lease_timeouts_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_POOL_RELEASES);
        fast_write_u64(buf, snapshot.pool.lease_releases_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_POOL_CREATED);
        fast_write_u64(buf, snapshot.pool.connections_created_total);
        buf.push(b'\n');

        buf.extend_from_slice(HELP_TYPE_POOL_EVICTIONS);
        buf.extend_from_slice(PREFIX_EVICTION_IDLE);
        fast_write_u64(buf, snapshot.pool.evictions_idle_timeout);
        buf.push(b'\n');

        buf.extend_from_slice(PREFIX_EVICTION_MAX_LIFE);
        fast_write_u64(buf, snapshot.pool.evictions_max_lifetime);
        buf.push(b'\n');

        buf.extend_from_slice(PREFIX_EVICTION_GOAWAY);
        fast_write_u64(buf, snapshot.pool.evictions_goaway);
        buf.push(b'\n');

        buf.extend_from_slice(PREFIX_EVICTION_UNHEALTHY);
        fast_write_u64(buf, snapshot.pool.evictions_unhealthy);
        buf.push(b'\n');

        buf.extend_from_slice(PREFIX_EVICTION_CAPACITY);
        fast_write_u64(buf, snapshot.pool.evictions_capacity_exceeded);
        buf.push(b'\n');

        buf.extend_from_slice(HELP_TYPE_POOL_LIFESPAN);
        let total_lifespans = snapshot.pool.total_lifespan_recorded();

        buf.extend_from_slice(PREFIX_LIFESPAN_5);
        fast_write_u64(buf, snapshot.pool.lifespan_le_5s);
        buf.push(b'\n');

        buf.extend_from_slice(PREFIX_LIFESPAN_30);
        fast_write_u64(buf, snapshot.pool.lifespan_le_30s);
        buf.push(b'\n');

        buf.extend_from_slice(PREFIX_LIFESPAN_300);
        fast_write_u64(buf, snapshot.pool.lifespan_le_5m);
        buf.push(b'\n');

        buf.extend_from_slice(PREFIX_LIFESPAN_1800);
        fast_write_u64(buf, snapshot.pool.lifespan_le_30m);
        buf.push(b'\n');

        buf.extend_from_slice(PREFIX_LIFESPAN_3600);
        fast_write_u64(buf, snapshot.pool.lifespan_le_1h);
        buf.push(b'\n');

        buf.extend_from_slice(PREFIX_LIFESPAN_INF);
        fast_write_u64(buf, total_lifespans);
        buf.push(b'\n');

        buf.extend_from_slice(PREFIX_LIFESPAN_COUNT);
        fast_write_u64(buf, total_lifespans);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_CONTAINER_EXECUTIONS);
        fast_write_u64(buf, snapshot.container.invocations);
        buf.push(b'\n');

        buf.extend_from_slice(HELP_TYPE_CONTAINER_ACTIONS);
        for (i, prefix) in PREFIX_CONTAINER_ACTIONS.iter().enumerate() {
            buf.extend_from_slice(prefix);
            fast_write_u64(buf, snapshot.container.actions[i]);
            buf.push(b'\n');
        }

        buf.extend_from_slice(HELP_TYPE_CONTAINER_TRAPS);
        for &(idx, prefix) in &PREFIX_CONTAINER_TRAPS {
            buf.extend_from_slice(prefix);
            fast_write_u64(buf, snapshot.container.traps[idx]);
            buf.push(b'\n');
        }

        buf.extend_from_slice(SKELETON_CONTAINER_FUEL);
        fast_write_u64(buf, snapshot.container.fuel_used_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_CONTAINER_HOST_CALLS);
        fast_write_u64(buf, snapshot.container.host_calls_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_CONTAINER_DIRTY_PAGES);
        fast_write_u64(buf, snapshot.container.dirty_pages_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_CONTAINER_LOG_BYTES);
        fast_write_u64(buf, snapshot.container.log_bytes_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_CONTAINER_LOG_TRUNCATED);
        fast_write_u64(buf, snapshot.container.log_truncated_total);
        buf.push(b'\n');

        buf.extend_from_slice(HELP_TYPE_CONTAINER_DURATION);
        let c = &snapshot.container;
        let b1 = c.duration_le_1us;
        let b2 = b1.saturating_add(c.duration_le_5us);
        let b3 = b2.saturating_add(c.duration_le_20us);
        let b4 = b3.saturating_add(c.duration_le_100us);
        let b5 = b4.saturating_add(c.duration_le_500us);
        let b6 = b5.saturating_add(c.duration_le_2ms);
        let b7 = b6.saturating_add(c.duration_le_10ms);
        let b_inf = b7.saturating_add(c.duration_gt_10ms);

        for (prefix, val) in [
            (PREFIX_CONTAINER_DUR_1US, b1),
            (PREFIX_CONTAINER_DUR_5US, b2),
            (PREFIX_CONTAINER_DUR_20US, b3),
            (PREFIX_CONTAINER_DUR_100US, b4),
            (PREFIX_CONTAINER_DUR_500US, b5),
            (PREFIX_CONTAINER_DUR_2MS, b6),
            (PREFIX_CONTAINER_DUR_10MS, b7),
            (PREFIX_CONTAINER_DUR_INF, b_inf),
            (PREFIX_CONTAINER_DUR_COUNT, b_inf),
        ] {
            buf.extend_from_slice(prefix);
            fast_write_u64(buf, val);
            buf.push(b'\n');
        }

        let ai = velda_ai::metrics::global_ai_metrics().snapshot();
        buf.extend_from_slice(SKELETON_AI_REQUESTS);
        fast_write_u64(buf, ai.requests_total);
        buf.push(b'\n');

        buf.extend_from_slice(HELP_TYPE_AI_STATUS);
        buf.extend_from_slice(PREFIX_AI_STATUS_OK);
        fast_write_u64(buf, ai.requests_ok);
        buf.push(b'\n');
        buf.extend_from_slice(PREFIX_AI_STATUS_4XX);
        fast_write_u64(buf, ai.requests_4xx);
        buf.push(b'\n');
        buf.extend_from_slice(PREFIX_AI_STATUS_5XX);
        fast_write_u64(buf, ai.requests_5xx);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_AI_QUOTA_REJECTED);
        fast_write_u64(buf, ai.quota_rejected_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_AI_QUOTA_FAIL_CLOSED);
        fast_write_u64(buf, ai.quota_store_fail_closed_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_AI_MODEL_UNAVAILABLE);
        fast_write_u64(buf, ai.model_unavailable_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_AI_MISSING_USAGE);
        fast_write_u64(buf, ai.missing_usage_total);
        buf.push(b'\n');

        buf.extend_from_slice(HELP_TYPE_AI_GUARDRAIL);
        buf.extend_from_slice(PREFIX_AI_GUARDRAIL_BLOCKED);
        fast_write_u64(buf, ai.guardrail_blocked_total);
        buf.push(b'\n');
        buf.extend_from_slice(PREFIX_AI_GUARDRAIL_REDACTED);
        fast_write_u64(buf, ai.guardrail_redacted_total);
        buf.push(b'\n');
        buf.extend_from_slice(PREFIX_AI_GUARDRAIL_OUTPUT_BLOCKED);
        fast_write_u64(buf, ai.guardrail_output_blocked_total);
        buf.push(b'\n');

        buf.extend_from_slice(HELP_TYPE_AI_CACHE);
        buf.extend_from_slice(PREFIX_AI_CACHE_EXACT);
        fast_write_u64(buf, ai.cache_hit_exact_total);
        buf.push(b'\n');
        buf.extend_from_slice(PREFIX_AI_CACHE_SEMANTIC);
        fast_write_u64(buf, ai.cache_hit_semantic_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_AI_CACHE_TOKENS_SAVED);
        fast_write_u64(buf, ai.cache_tokens_saved_total);
        buf.push(b'\n');

        buf.extend_from_slice(HELP_TYPE_AI_TOKENS);
        buf.extend_from_slice(PREFIX_AI_TOKENS_IN);
        fast_write_u64(buf, ai.input_tokens_total);
        buf.push(b'\n');
        buf.extend_from_slice(PREFIX_AI_TOKENS_OUT);
        fast_write_u64(buf, ai.output_tokens_total);
        buf.push(b'\n');

        buf.extend_from_slice(SKELETON_AI_ACTIVE_INFLIGHT);
        fast_write_i64(buf, ai.active_inflight);
        buf.push(b'\n');

        buf.extend_from_slice(HELP_TYPE_AI_TTFT);
        let mut ttft_cum = 0u64;
        for (i, prefix) in PREFIX_AI_TTFT_BUCKETS.iter().enumerate() {
            ttft_cum = ttft_cum.saturating_add(ai.ttft_buckets[i]);
            buf.extend_from_slice(prefix);
            fast_write_u64(buf, ttft_cum);
            buf.push(b'\n');
        }
        buf.extend_from_slice(PREFIX_AI_TTFT_SUM);
        fast_write_u64(buf, ai.ttft_sum_ms);
        buf.push(b'\n');
        buf.extend_from_slice(PREFIX_AI_TTFT_COUNT);
        fast_write_u64(buf, ai.ttft_count);
        buf.push(b'\n');

        buf.extend_from_slice(HELP_TYPE_AI_TPOT);
        let mut tpot_cum = 0u64;
        for (i, prefix) in PREFIX_AI_TPOT_BUCKETS.iter().enumerate() {
            tpot_cum = tpot_cum.saturating_add(ai.tpot_buckets[i]);
            buf.extend_from_slice(prefix);
            fast_write_u64(buf, tpot_cum);
            buf.push(b'\n');
        }
        buf.extend_from_slice(PREFIX_AI_TPOT_SUM);
        fast_write_u64(buf, ai.tpot_sum_ms);
        buf.push(b'\n');
        buf.extend_from_slice(PREFIX_AI_TPOT_COUNT);
        fast_write_u64(buf, ai.tpot_count);
        buf.push(b'\n');

        if buf.len() > max_buffer_size_bytes {
            return Err(PluginError::BufferOverflow(max_buffer_size_bytes / 1024));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::lut::PipeKind;
    use velda_observability::{MetricsStore, StreamCompletion};

    #[test]
    fn format_snapshot() {
        let store = MetricsStore::new();
        store.record_stream_completion_on_core(
            0,
            PipeKind::BufferedH1H1,
            StreamCompletion::new(Reason::Ok, 10, 20, 1_000_000, 500_000),
        );
        store.record_stream_completion_on_core(
            0,
            PipeKind::BufferedH1H1,
            StreamCompletion::new(Reason::UpstreamTimeout, 0, 0, 2_000_000, 0),
        );
        let snapshot = store.snapshot();
        let template = PrometheusTemplate::new();
        let mut buf = Vec::with_capacity(32 * 1024);

        template
            .format_snapshot_into(&snapshot, &mut buf, 1024 * 1024)
            .expect("formatting succeeds");
        let text = std::str::from_utf8(&buf).expect("valid ASCII");

        assert!(text.contains(r#"velda_requests_total{downstream="http/1.1",upstream="http/1.1",pipe="buffered",reason="ok"} 1"#));
        assert!(text.contains(r#"velda_requests_total{downstream="http/1.1",upstream="http/1.1",pipe="buffered",reason="upstream_timeout"} 1"#));
        assert!(!text.contains("reason=\"pool_exhausted\""));
        assert!(text.contains("velda_active_streams{"));
        assert!(text.contains("velda_request_duration_seconds_bucket{"));
        assert!(text.contains("velda_connections_total 0"));
        assert!(text.contains("velda_pool_connection_lifespan_seconds_bucket{le=\"+Inf\"} 0"));
        assert!(text.contains("velda_container_executions_total 0"));
        assert!(text.contains(r#"velda_container_actions_total{action="respond"} 0"#));
        assert!(text.contains(r#"velda_container_traps_total{reason="out_of_memory"} 0"#));
        assert!(text.contains("velda_container_fuel_used_total 0"));
        assert!(text.contains("velda_container_duration_seconds_bucket{le=\"+Inf\"} 0"));
        assert!(text.contains("velda_ai_requests_total 0"));
        assert!(text.contains("velda_ai_missing_usage_total 0"));
        assert!(text.contains("velda_ai_ttft_ms_bucket{le=\"+Inf\"} 0"));

        let err = template
            .format_snapshot_into(&snapshot, &mut buf, 100)
            .expect_err("must overflow");
        assert!(matches!(err, PluginError::BufferOverflow(_)));
    }
}
