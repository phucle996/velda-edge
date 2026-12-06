use velda_core::lut::decimal::{fast_format_ts_19digits_simd, fast_write_i64, fast_write_u64};
use velda_core::lut::{InternalStatus, PipeKind};
use velda_observability::MetricsSnapshot;

use crate::background::metrics_exporter::config::OtlpTemporality;

const METRIC1_TO_METRIC2: &[u8] = b"]}},{\"name\":\"velda.active_streams\",\"description\":\"Number of streams actively in-flight\",\"unit\":\"1\",\"gauge\":{\"dataPoints\":[";
const METRIC2_TO_METRIC3_DELTA: &[u8] = b"]}},{\"name\":\"velda.bytes_received_total\",\"description\":\"Total bytes received from downstream clients\",\"unit\":\"By\",\"sum\":{\"aggregationTemporality\":1,\"isMonotonic\":true,\"dataPoints\":[";
const METRIC2_TO_METRIC3_CUMULATIVE: &[u8] = b"]}},{\"name\":\"velda.bytes_received_total\",\"description\":\"Total bytes received from downstream clients\",\"unit\":\"By\",\"sum\":{\"aggregationTemporality\":2,\"isMonotonic\":true,\"dataPoints\":[";
const METRIC3_TO_METRIC4_DELTA: &[u8] = b"]}},{\"name\":\"velda.bytes_transmitted_total\",\"description\":\"Total bytes transmitted to downstream clients\",\"unit\":\"By\",\"sum\":{\"aggregationTemporality\":1,\"isMonotonic\":true,\"dataPoints\":[";
const METRIC3_TO_METRIC4_CUMULATIVE: &[u8] = b"]}},{\"name\":\"velda.bytes_transmitted_total\",\"description\":\"Total bytes transmitted to downstream clients\",\"unit\":\"By\",\"sum\":{\"aggregationTemporality\":2,\"isMonotonic\":true,\"dataPoints\":[";
const ROOT_FOOTER: &[u8] = b"]}}]}]}]}";

pub(crate) struct OtlpJsonTemplate {
    temporality: OtlpTemporality,
    root_header: Vec<u8>,
    req_tails: Vec<Vec<u8>>,
    pipe_tails: Vec<Vec<u8>>,
}

impl OtlpJsonTemplate {
    pub(crate) fn new(service_name: &str, temporality: OtlpTemporality) -> Self {
        let agg = match temporality {
            OtlpTemporality::Delta => "1",
            OtlpTemporality::Cumulative => "2",
        };
        let mut root_header = Vec::with_capacity(512);
        root_header.extend_from_slice(b"{\"resourceMetrics\":[{\"resource\":{\"attributes\":[{\"key\":\"service.name\",\"value\":{\"stringValue\":\"");
        root_header.extend_from_slice(service_name.as_bytes());
        root_header.extend_from_slice(b"\"}},{\"key\":\"telemetry.sdk.name\",\"value\":{\"stringValue\":\"velda-edge\"}},{\"key\":\"telemetry.sdk.language\",\"value\":{\"stringValue\":\"rust\"}}]},\"scopeMetrics\":[{\"scope\":{\"name\":\"velda-edge\",\"version\":\"");
        root_header.extend_from_slice(env!("CARGO_PKG_VERSION").as_bytes());
        root_header.extend_from_slice(b"\"},\"metrics\":[{\"name\":\"velda.requests.total\",\"description\":\"Total number of HTTP requests processed across pipeline dimensions\",\"unit\":\"1\",\"sum\":{\"aggregationTemporality\":");
        root_header.extend_from_slice(agg.as_bytes());
        root_header.extend_from_slice(b",\"isMonotonic\":true,\"dataPoints\":[");

        let mut req_tails = Vec::with_capacity(PipeKind::COUNT * InternalStatus::COUNT);
        for &pipe in &PipeKind::ALL {
            let down = pipe.downstream_protocol().as_str();
            let up = pipe.upstream_protocol().as_str();
            let strat = pipe.strategy_str();
            for &status in &InternalStatus::ALL {
                let mut tail = Vec::with_capacity(256);
                tail.extend_from_slice(
                    b"\",\"attributes\":[{\"key\":\"downstream\",\"value\":{\"stringValue\":\"",
                );
                tail.extend_from_slice(down.as_bytes());
                tail.extend_from_slice(b"\"}},{\"key\":\"upstream\",\"value\":{\"stringValue\":\"");
                tail.extend_from_slice(up.as_bytes());
                tail.extend_from_slice(b"\"}},{\"key\":\"pipe\",\"value\":{\"stringValue\":\"");
                tail.extend_from_slice(strat.as_bytes());
                tail.extend_from_slice(
                    b"\"}},{\"key\":\"internal_status\",\"value\":{\"stringValue\":\"",
                );
                tail.extend_from_slice(status.as_bytes());
                tail.extend_from_slice(b"\"}}]}");
                req_tails.push(tail);
            }
        }

        let mut pipe_tails = Vec::with_capacity(PipeKind::COUNT);
        for &pipe in &PipeKind::ALL {
            let down = pipe.downstream_protocol().as_str();
            let up = pipe.upstream_protocol().as_str();
            let strat = pipe.strategy_str();
            let mut tail = Vec::with_capacity(200);
            tail.extend_from_slice(
                b"\",\"attributes\":[{\"key\":\"downstream\",\"value\":{\"stringValue\":\"",
            );
            tail.extend_from_slice(down.as_bytes());
            tail.extend_from_slice(b"\"}},{\"key\":\"upstream\",\"value\":{\"stringValue\":\"");
            tail.extend_from_slice(up.as_bytes());
            tail.extend_from_slice(b"\"}},{\"key\":\"pipe\",\"value\":{\"stringValue\":\"");
            tail.extend_from_slice(strat.as_bytes());
            tail.extend_from_slice(b"\"}}]}");
            pipe_tails.push(tail);
        }

        Self {
            temporality,
            root_header,
            req_tails,
            pipe_tails,
        }
    }

    pub(crate) fn format_into(&self, snapshot: &MetricsSnapshot, buf: &mut Vec<u8>) {
        buf.clear();
        buf.reserve(64 * 1024);

        let now_nanos = if snapshot.captured_at_nanos > 0 {
            snapshot.captured_at_nanos as u128
        } else {
            velda_core::clock::now_unix_nanos() as u128
        };

        let mut ts_bytes = [0u8; 19];
        fast_format_ts_19digits_simd(now_nanos, &mut ts_bytes);

        let mut prefix_first = [0u8; 47];
        prefix_first[..17].copy_from_slice(b"{\"timeUnixNano\":\"");
        prefix_first[17..36].copy_from_slice(&ts_bytes);
        prefix_first[36..47].copy_from_slice(b"\",\"asInt\":\"");

        let mut prefix_next = [0u8; 48];
        prefix_next[0] = b',';
        prefix_next[1..18].copy_from_slice(b"{\"timeUnixNano\":\"");
        prefix_next[18..37].copy_from_slice(&ts_bytes);
        prefix_next[37..48].copy_from_slice(b"\",\"asInt\":\"");

        buf.extend_from_slice(&self.root_header);

        let mut first = true;
        for p in &snapshot.pipelines {
            let base = (p.pipe as usize) * InternalStatus::COUNT;
            let mut mask = p.status_mask;
            while mask != 0 {
                let status_idx = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                if first {
                    buf.extend_from_slice(&prefix_first);
                    first = false;
                } else {
                    buf.extend_from_slice(&prefix_next);
                }
                fast_write_u64(buf, p.status_counts[status_idx]);
                buf.extend_from_slice(&self.req_tails[base + status_idx]);
            }
        }

        buf.extend_from_slice(METRIC1_TO_METRIC2);
        first = true;
        for (p, tail) in snapshot.pipelines.iter().zip(&self.pipe_tails) {
            if first {
                buf.extend_from_slice(&prefix_first);
                first = false;
            } else {
                buf.extend_from_slice(&prefix_next);
            }
            fast_write_i64(buf, p.active_streams);
            buf.extend_from_slice(tail);
        }

        let rx_sep = match self.temporality {
            OtlpTemporality::Delta => METRIC2_TO_METRIC3_DELTA,
            OtlpTemporality::Cumulative => METRIC2_TO_METRIC3_CUMULATIVE,
        };
        buf.extend_from_slice(rx_sep);
        first = true;
        for (p, tail) in snapshot.pipelines.iter().zip(&self.pipe_tails) {
            if first {
                buf.extend_from_slice(&prefix_first);
                first = false;
            } else {
                buf.extend_from_slice(&prefix_next);
            }
            fast_write_u64(buf, p.bytes_rx);
            buf.extend_from_slice(tail);
        }

        let tx_sep = match self.temporality {
            OtlpTemporality::Delta => METRIC3_TO_METRIC4_DELTA,
            OtlpTemporality::Cumulative => METRIC3_TO_METRIC4_CUMULATIVE,
        };
        buf.extend_from_slice(tx_sep);
        first = true;
        for (p, tail) in snapshot.pipelines.iter().zip(&self.pipe_tails) {
            if first {
                buf.extend_from_slice(&prefix_first);
                first = false;
            } else {
                buf.extend_from_slice(&prefix_next);
            }
            fast_write_u64(buf, p.bytes_tx);
            buf.extend_from_slice(tail);
        }

        buf.extend_from_slice(ROOT_FOOTER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use velda_observability::{MetricsStore, StreamCompletion};

    #[test]
    fn format_json() {
        let store = Arc::new(MetricsStore::new());
        store.record_stream_completion_on_core(
            0,
            PipeKind::BufferedH1H1,
            StreamCompletion::new(InternalStatus::Completed, 42, 84, 1_000_000, 200_000),
        );
        let snapshot = store.snapshot();
        let template = OtlpJsonTemplate::new("test-service", OtlpTemporality::Delta);
        let mut buf = Vec::new();
        template.format_into(&snapshot, &mut buf);
        let json_str = std::str::from_utf8(&buf).expect("valid UTF-8");

        let official: opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest =
            serde_json::from_str(json_str)
                .expect("OTLP JSON metrics must deserialize into official schema");
        let off_metrics = &official.resource_metrics[0].scope_metrics[0].metrics;
        assert_eq!(off_metrics.len(), 4);
        let Some(opentelemetry_proto::tonic::metrics::v1::metric::Data::Sum(sum)) =
            &off_metrics[0].data
        else {
            panic!("Expected Sum metric");
        };
        assert_eq!(sum.aggregation_temporality, 1);
        assert_eq!(sum.data_points.len(), 1);
        assert_eq!(sum.data_points[0].attributes[3].key, "internal_status");

        let len1 = buf.len();
        template.format_into(&snapshot, &mut buf);
        assert_eq!(buf.len(), len1);
    }
}
