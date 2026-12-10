use velda_observability::{TelemetryBatch, TelemetryRecord};

#[inline(always)]
fn write_varint(buf: &mut Vec<u8>, mut val: u64) {
    while val >= 0x80 {
        buf.push((val as u8 & 0x7F) | 0x80);
        val >>= 7;
    }
    buf.push(val as u8);
}

#[inline(always)]
const fn varint_len(mut val: u64) -> usize {
    let mut len = 1;
    while val >= 0x80 {
        len += 1;
        val >>= 7;
    }
    len
}

#[inline(always)]
fn write_str_attribute(buf: &mut Vec<u8>, key: &[u8], val: &[u8]) {
    let str_val_len = 1 + varint_len(val.len() as u64) + val.len();
    let kv_len = 1
        + varint_len(key.len() as u64)
        + key.len()
        + 1
        + varint_len(str_val_len as u64)
        + str_val_len;

    buf.push(0x4A);
    write_varint(buf, kv_len as u64);

    buf.push(0x0A);
    write_varint(buf, key.len() as u64);
    buf.extend_from_slice(key);

    buf.push(0x12);
    write_varint(buf, str_val_len as u64);
    buf.push(0x0A);
    write_varint(buf, val.len() as u64);
    buf.extend_from_slice(val);
}

#[inline(always)]
fn write_int_attribute(buf: &mut Vec<u8>, key: &[u8], val: i64) {
    let val_u64 = val as u64;
    let int_val_len = 1 + varint_len(val_u64);
    let kv_len = 1
        + varint_len(key.len() as u64)
        + key.len()
        + 1
        + varint_len(int_val_len as u64)
        + int_val_len;

    buf.push(0x4A);
    write_varint(buf, kv_len as u64);

    buf.push(0x0A);
    write_varint(buf, key.len() as u64);
    buf.extend_from_slice(key);

    buf.push(0x12);
    write_varint(buf, int_val_len as u64);
    buf.push(0x18);
    write_varint(buf, val_u64);
}

pub(crate) struct OtlpTraceProtoEnvelope {
    resource_wire: Vec<u8>,
    scope_wire: Vec<u8>,
    spans_wire: Vec<u8>,
    single_span: Vec<u8>,
}

impl OtlpTraceProtoEnvelope {
    pub(crate) fn new(service_name: impl Into<String>) -> Self {
        let service_bytes = service_name.into().into_bytes();

        let mut kv = Vec::new();
        kv.push(0x0A);
        write_varint(&mut kv, b"service.name".len() as u64);
        kv.extend_from_slice(b"service.name");

        let mut any_val = Vec::new();
        any_val.push(0x0A);
        write_varint(&mut any_val, service_bytes.len() as u64);
        any_val.extend_from_slice(&service_bytes);

        kv.push(0x12);
        write_varint(&mut kv, any_val.len() as u64);
        kv.extend_from_slice(&any_val);

        let mut resource_wire = Vec::new();
        resource_wire.push(0x0A);
        write_varint(&mut resource_wire, kv.len() as u64);
        resource_wire.extend_from_slice(&kv);

        let mut scope_wire = Vec::new();
        scope_wire.push(0x0A);
        write_varint(&mut scope_wire, b"velda.edge.router".len() as u64);
        scope_wire.extend_from_slice(b"velda.edge.router");

        let version_bytes = env!("CARGO_PKG_VERSION").as_bytes();
        scope_wire.push(0x12);
        write_varint(&mut scope_wire, version_bytes.len() as u64);
        scope_wire.extend_from_slice(version_bytes);

        Self {
            resource_wire,
            scope_wire,
            spans_wire: Vec::with_capacity(16 * 1024),
            single_span: Vec::with_capacity(256),
        }
    }

    pub(crate) fn format_spans_wire(
        &mut self,
        batches: &[TelemetryBatch],
        out_buf: &mut Vec<u8>,
    ) -> usize {
        let mut total_spans = 0;
        for b in batches {
            total_spans += b.len();
        }

        if total_spans == 0 {
            out_buf.clear();
            return 0;
        }

        self.spans_wire.clear();
        for batch in batches {
            for record in batch.iter() {
                self.single_span.clear();
                Self::encode_single_span_wire(record, &mut self.single_span);

                self.spans_wire.push(0x12);
                write_varint(&mut self.spans_wire, self.single_span.len() as u64);
                self.spans_wire.extend_from_slice(&self.single_span);
            }
        }

        let scope_part_len = 1 + varint_len(self.scope_wire.len() as u64) + self.scope_wire.len();
        let scope_spans_len = scope_part_len + self.spans_wire.len();

        let res_part_len =
            1 + varint_len(self.resource_wire.len() as u64) + self.resource_wire.len();
        let scope_spans_part_len = 1 + varint_len(scope_spans_len as u64) + scope_spans_len;
        let res_spans_len = res_part_len + scope_spans_part_len;

        let total_req_len = 1 + varint_len(res_spans_len as u64) + res_spans_len;

        out_buf.clear();
        out_buf.reserve(total_req_len);

        out_buf.push(0x0A);
        write_varint(out_buf, res_spans_len as u64);

        out_buf.push(0x0A);
        write_varint(out_buf, self.resource_wire.len() as u64);
        out_buf.extend_from_slice(&self.resource_wire);

        out_buf.push(0x12);
        write_varint(out_buf, scope_spans_len as u64);

        out_buf.push(0x0A);
        write_varint(out_buf, self.scope_wire.len() as u64);
        out_buf.extend_from_slice(&self.scope_wire);

        out_buf.extend_from_slice(&self.spans_wire);

        total_spans
    }

    #[inline]
    fn encode_single_span_wire(record: &TelemetryRecord, buf: &mut Vec<u8>) {
        if record.is_container_span() {
            Self::encode_container_span_wire(record, buf);
            return;
        }
        buf.push(0x0A);
        buf.push(16);
        buf.extend_from_slice(&record.trace_id_bytes());

        buf.push(0x12);
        buf.push(8);
        buf.extend_from_slice(&record.span_id_bytes());

        let method_bytes = record.method.as_bytes();
        velda_router::with_route_bytes(record.route_id, |route_bytes| {
            let name_len = method_bytes.len() + 1 + route_bytes.len();
            buf.push(0x2A);
            write_varint(buf, name_len as u64);
            buf.extend_from_slice(method_bytes);
            buf.push(b' ');
            buf.extend_from_slice(route_bytes);
        });

        buf.push(0x30);
        write_varint(buf, 2);

        buf.push(0x39);
        buf.extend_from_slice(&record.ingress_time_nanos.to_le_bytes());

        let end_time_unix_nano = record.ingress_time_nanos.saturating_add(record.duration_ns);
        buf.push(0x41);
        buf.extend_from_slice(&end_time_unix_nano.to_le_bytes());

        write_int_attribute(buf, b"status_code", record.status_code as i64);
        write_str_attribute(buf, b"velda.reason", record.reason.as_bytes());
        write_str_attribute(buf, b"http.method", method_bytes);

        velda_router::with_route_bytes(record.route_id, |route_bytes| {
            write_str_attribute(buf, b"http.target", route_bytes);
        });

        if record.route_id != velda_core::UNMATCHED_ROUTE_ID {
            write_int_attribute(buf, b"velda.route_id", record.route_id as i64);
        }

        if record.upstream_id != velda_core::UNASSIGNED_UPSTREAM_ID {
            velda_upstream::with_upstream_bytes(record.upstream_id, |up_bytes| {
                write_str_attribute(buf, b"net.peer.name", up_bytes);
            });
        }

        if record.peer_ip != 0 {
            let (ip_buf, ip_len) = velda_core::lut::ip::format_ip_bytes(record.peer_ip);
            write_str_attribute(buf, b"net.peer.ip", &ip_buf[..ip_len]);
        }

        let status_code = if record.is_error_status() { 2 } else { 1 };
        let status_len = 1 + varint_len(status_code);
        buf.push(0x7A);
        write_varint(buf, status_len as u64);
        buf.push(0x18);
        write_varint(buf, status_code);
    }

    #[inline]
    fn encode_container_span_wire(record: &TelemetryRecord, buf: &mut Vec<u8>) {
        buf.push(0x0A);
        buf.push(16);
        buf.extend_from_slice(&record.trace_id_bytes());

        buf.push(0x12);
        buf.push(8);
        buf.extend_from_slice(&record.container_span_id_bytes());

        buf.push(0x22);
        buf.push(8);
        buf.extend_from_slice(&record.parent_span_id_bytes());

        let plugin_name = record.url().as_bytes();
        let prefix = b"container ";
        buf.push(0x2A);
        write_varint(buf, (prefix.len() + plugin_name.len()) as u64);
        buf.extend_from_slice(prefix);
        buf.extend_from_slice(plugin_name);

        buf.push(0x30);
        write_varint(buf, 1);

        let start_ns = record.container_start_ns();
        let end_ns = start_ns.saturating_add(record.duration_ns);
        buf.push(0x39);
        buf.extend_from_slice(&start_ns.to_le_bytes());
        buf.push(0x41);
        buf.extend_from_slice(&end_ns.to_le_bytes());

        let phase_bytes: &[u8] = match record.container_phase() {
            0 => b"pre_route",
            1 => b"pre_upstream",
            _ => b"post_response",
        };
        let action_bytes: &[u8] = match record.container_action_code() {
            0 => b"continue",
            1 => b"respond",
            _ => b"reject",
        };
        write_str_attribute(buf, b"velda.container.plugin", plugin_name);
        write_str_attribute(buf, b"velda.container.phase", phase_bytes);
        write_str_attribute(buf, b"velda.container.action", action_bytes);
        write_int_attribute(
            buf,
            b"velda.container.fuel_used",
            record.container_fuel_used() as i64,
        );
        write_int_attribute(
            buf,
            b"velda.container.host_calls",
            record.container_host_calls() as i64,
        );
        write_int_attribute(
            buf,
            b"velda.container.dirty_pages",
            record.container_dirty_pages() as i64,
        );

        let trap_code = record.container_trap_code();
        if trap_code != 0 {
            write_int_attribute(buf, b"velda.container.trap_code", trap_code as i64);
        }

        let status_code = if trap_code != 0 { 2 } else { 1 };
        let status_len = 1 + varint_len(status_code);
        buf.push(0x7A);
        write_varint(buf, status_len as u64);
        buf.push(0x18);
        write_varint(buf, status_code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn wire_encode_decode() {
        let route_cat = velda_router::RouteCatalog::build(["/api/health", "/api/orders"]);
        velda_router::set_global_route_catalog(route_cat);
        let up_cat = velda_upstream::UpstreamCatalog::build(["orders-cluster"]);
        velda_upstream::set_global_upstream_catalog(up_cat);

        let mut envelope = OtlpTraceProtoEnvelope::new("order-gateway");
        let mut rec = TelemetryRecord::zeroed();
        rec.ingress_time_nanos = 0x1798_09b1_5174_0000;
        rec.duration_ns = 15_000_000;
        rec.request_id = 0x0a14_1e28_323c_4650;
        rec.reason = velda_core::Reason::Ok;
        rec.status_code = 200;
        rec.route_id = 0;
        rec.upstream_id = 0;
        rec.method = velda_core::HttpMethod::Get;
        rec.peer_ip = velda_core::lut::ip::encode_ipv4_u128(u32::from_be_bytes([10, 20, 30, 40]));

        let expected_trace_id = rec.trace_id_bytes();
        let expected_span_id = rec.span_id_bytes();

        let batch = TelemetryBatch::from_arc(Arc::from([rec]));
        let mut out_buf = Vec::new();
        let total = envelope.format_spans_wire(&[batch], &mut out_buf);

        assert_eq!(total, 1);
        assert!(!out_buf.is_empty());

        let official = <opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest as prost_otlp::Message>::decode(&out_buf[..])
            .expect("Official opentelemetry-proto decode wire buffer");

        assert_eq!(official.resource_spans.len(), 1);
        let res_spans = &official.resource_spans[0];
        let resource = res_spans.resource.as_ref().unwrap();
        assert_eq!(resource.attributes[0].key, "service.name");

        let scope_spans = &res_spans.scope_spans[0];
        let scope = scope_spans.scope.as_ref().unwrap();
        assert_eq!(scope.name, "velda.edge.router");

        let os = &scope_spans.spans[0];
        assert_eq!(os.trace_id, &expected_trace_id);
        assert_eq!(os.span_id, &expected_span_id);
        assert_eq!(os.name, "GET /api/health");
        assert_eq!(os.kind, 2);
        assert_eq!(os.start_time_unix_nano, 0x1798_09b1_5174_0000);
        assert_eq!(os.end_time_unix_nano, 0x1798_09b1_5174_0000 + 15_000_000);
        assert_eq!(os.status.as_ref().unwrap().code, 1);

        let keys: Vec<&str> = os.attributes.iter().map(|kv| kv.key.as_str()).collect();
        assert!(keys.contains(&"status_code"));
        assert!(keys.contains(&"velda.reason"));
        assert!(keys.contains(&"http.method"));
        assert!(keys.contains(&"http.target"));
        assert!(keys.contains(&"velda.route_id"));
        assert!(keys.contains(&"net.peer.name"));
        assert!(keys.contains(&"net.peer.ip"));

        let child = TelemetryRecord::container_span(
            rec.request_id,
            rec.ingress_time_nanos,
            rec.route_id,
            rec.ingress_time_nanos + 5_000,
            12_000,
            420,
            2,
            1,
            7,
            1,
            0,
            0,
            "waf-edge",
        );
        let child_batch = TelemetryBatch::from_arc(Arc::from([rec, child]));
        let total2 = envelope.format_spans_wire(&[child_batch], &mut out_buf);
        assert_eq!(total2, 2);
        let dec2 = <opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest as prost_otlp::Message>::decode(&out_buf[..])
            .expect("Decode parent+child spans");
        let spans2 = &dec2.resource_spans[0].scope_spans[0].spans;
        assert_eq!(spans2.len(), 2);
        assert_eq!(spans2[1].trace_id, spans2[0].trace_id);
        assert_eq!(spans2[1].parent_span_id, spans2[0].span_id);
        assert_ne!(spans2[1].span_id, spans2[0].span_id);
        assert_eq!(spans2[1].name, "container waf-edge");
        assert_eq!(spans2[1].kind, 1);
    }
}
