use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;

use crate::SyncError;
use crate::domain::trim_in_place;

use super::host_port::{
    HostListeningSocket, L4Protocol, collect_host_listening_sockets, ip_addresses_overlap,
    probe_socket_conflict,
};
use super::schema::{
    AltSvcConfig, GrpcListenerConfig, Http1ListenerConfig, Http2ListenerConfig,
    Http3ListenerConfig, ListenerConfig, ListenerTelemetrySamplingConfig, ListenerXdpConfig,
    RawListenerConfig,
};

fn validate_xdp(
    id: &str,
    transport_proto: &str,
    xdp: Option<&ListenerXdpConfig>,
) -> Result<(), SyncError> {
    let Some(xdp) = xdp else {
        return Ok(());
    };
    if xdp.interface.trim().is_empty() {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!("Listener '{id}' xdp.interface cannot be empty"),
        });
    }
    match xdp.engine.as_str() {
        "pass_filter" => {}
        "sockmap" => {
            if !transport_proto.eq_ignore_ascii_case("tcp") {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!("Listener '{id}' xdp.engine 'sockmap' requires TCP transport"),
                });
            }
        }
        "af_xdp" => {
            if !transport_proto.eq_ignore_ascii_case("udp") {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!("Listener '{id}' xdp.engine 'af_xdp' requires UDP transport"),
                });
            }
        }
        other => {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!(
                    "Listener '{id}' invalid xdp.engine '{other}' (must be 'pass_filter', 'sockmap', or 'af_xdp')"
                ),
            });
        }
    }
    if !matches!(xdp.attach_mode.as_str(), "skb" | "drv" | "hw") {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!(
                "Listener '{id}' invalid xdp.attach_mode '{}' (must be 'skb', 'drv', or 'hw')",
                xdp.attach_mode
            ),
        });
    }
    if let Some(fc) = xdp.frame_count
        && (fc < 64 || !fc.is_power_of_two())
    {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!(
                "Listener '{id}' invalid xdp.frame_count {fc} (must be power of two >= 64)"
            ),
        });
    }
    for raw_ip in &xdp.drop_ipv4 {
        if raw_ip.parse::<std::net::Ipv4Addr>().is_err() {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!("Listener '{id}' invalid xdp.drop_ipv4 address '{raw_ip}'"),
            });
        }
    }
    Ok(())
}

fn validate_alt_svc(id: &str, alt_svc: Option<AltSvcConfig>) -> Result<(), SyncError> {
    let Some(alt_svc) = alt_svc else {
        return Ok(());
    };
    if alt_svc.port == 0 {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!("Listener '{id}' has invalid alt_svc port 0; must be > 0"),
        });
    }
    if alt_svc.max_age == 0 {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!("Listener '{id}' has invalid alt_svc max_age 0; must be > 0"),
        });
    }
    Ok(())
}

fn check_nonzero_fields(id: &str, fields: &[(&str, bool)]) -> Result<(), SyncError> {
    for &(field, is_zero) in fields {
        if is_zero {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!("Listener '{id}' has invalid {field} 0; must be > 0"),
            });
        }
    }
    Ok(())
}

fn check_idle_timeout(id: &str, idle_timeout_ms: Option<u64>) -> Result<(), SyncError> {
    if idle_timeout_ms == Some(0) {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!(
                "Listener '{id}' has invalid idle_timeout_ms 0; must be > 0 to prevent indefinite connection hold"
            ),
        });
    }
    Ok(())
}

fn validate_http1(id: &str, h1: &Http1ListenerConfig) -> Result<(), SyncError> {
    check_idle_timeout(id, h1.idle_timeout_ms)?;
    check_nonzero_fields(
        id,
        &[
            ("max_header_size", h1.max_header_size == Some(0)),
            (
                "max_keepalive_requests",
                h1.max_keepalive_requests == Some(0),
            ),
            (
                "header_read_timeout_ms",
                h1.header_read_timeout_ms == Some(0),
            ),
        ],
    )?;
    validate_alt_svc(id, h1.alt_svc)
}

fn validate_http2(id: &str, h2: &Http2ListenerConfig) -> Result<(), SyncError> {
    check_idle_timeout(id, h2.idle_timeout_ms)?;
    check_nonzero_fields(
        id,
        &[
            ("max_header_size", h2.max_header_size == Some(0)),
            (
                "max_concurrent_streams",
                h2.max_concurrent_streams == Some(0),
            ),
            (
                "max_consecutive_resets",
                h2.max_consecutive_resets == Some(0),
            ),
            (
                "max_pending_control_frames",
                h2.max_pending_control_frames == Some(0),
            ),
            (
                "max_continuation_frames",
                h2.max_continuation_frames == Some(0),
            ),
            ("max_send_buffer_size", h2.max_send_buffer_size == Some(0)),
        ],
    )?;
    if let Some(stream_win) = h2.initial_stream_window_size
        && stream_win < 65_535
    {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!(
                "Listener '{id}' has invalid initial_stream_window_size {stream_win}; must be at least 65535 (RFC 9113 minimum floor)"
            ),
        });
    }
    if let Some(conn_win) = h2.initial_connection_window_size
        && conn_win < 65_535
    {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!(
                "Listener '{id}' has invalid initial_connection_window_size {conn_win}; must be at least 65535 (RFC 9113 minimum floor)"
            ),
        });
    }
    validate_alt_svc(id, h2.alt_svc)
}

fn validate_grpc(id: &str, grpc: &GrpcListenerConfig) -> Result<(), SyncError> {
    check_idle_timeout(id, grpc.idle_timeout_ms)?;
    check_nonzero_fields(
        id,
        &[
            ("max_header_size", grpc.max_header_size == Some(0)),
            ("max_message_size", grpc.max_message_size == Some(0)),
            (
                "keepalive_ping_interval_ms",
                grpc.keepalive_ping_interval_ms == Some(0),
            ),
            (
                "keepalive_ping_timeout_ms",
                grpc.keepalive_ping_timeout_ms == Some(0),
            ),
            ("max_call_duration_ms", grpc.max_call_duration_ms == Some(0)),
        ],
    )
}

fn validate_http3(id: &str, h3: &Http3ListenerConfig) -> Result<(), SyncError> {
    check_idle_timeout(id, h3.idle_timeout_ms)?;
    check_nonzero_fields(
        id,
        &[
            ("max_header_size", h3.max_header_size == Some(0)),
            (
                "max_concurrent_streams",
                h3.max_concurrent_streams == Some(0),
            ),
            (
                "max_concurrent_uni_streams",
                h3.max_concurrent_uni_streams == Some(0),
            ),
            (
                "max_qpack_table_capacity",
                h3.max_qpack_table_capacity == Some(0),
            ),
        ],
    )
}

fn validate_telemetry_sampling(
    id: &str,
    app_protocol: &str,
    telemetry_sampling: Option<ListenerTelemetrySamplingConfig>,
) -> Result<(), SyncError> {
    if app_protocol == "raw" || app_protocol == "etp" || app_protocol == "ai" {
        if app_protocol != "ai" && telemetry_sampling.is_some() {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!(
                    "Listener '{id}' has protocol '{app_protocol}' which does not support telemetry_sampling"
                ),
            });
        }
        return Ok(());
    }

    let Some(sampling) = telemetry_sampling else {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!(
                "Listener '{id}' (protocol '{app_protocol}') must explicitly declare 'telemetry_sampling' (zero silent fallback)"
            ),
        });
    };

    if !sampling.rate.is_finite() || !(0.0..=1.0).contains(&sampling.rate) {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!(
                "Listener '{id}' has invalid telemetry_sampling.rate '{}'; must be finite in 0.0..=1.0",
                sampling.rate
            ),
        });
    }

    Ok(())
}

fn validate_raw(id: &str, raw: &RawListenerConfig) -> Result<(), SyncError> {
    check_idle_timeout(id, raw.idle_timeout_ms)?;
    check_nonzero_fields(id, &[("copy_buffer_size", raw.copy_buffer_size == Some(0))])
}

pub fn validate_listeners(listeners: &mut [ListenerConfig]) -> Result<(), SyncError> {
    validate_listeners_with_lkg(listeners, &[])
}

pub fn validate_listeners_with_lkg(
    listeners: &mut [ListenerConfig],
    current_lkg: &[ListenerConfig],
) -> Result<(), SyncError> {
    let mut seen_ids = HashSet::with_capacity(listeners.len());
    let mut seen_hash_ids: HashMap<u32, &str> = HashMap::with_capacity(listeners.len());
    let mut parsed_bindings: Vec<(&str, L4Protocol, SocketAddr)> =
        Vec::with_capacity(listeners.len());

    let mut lkg_bindings = HashSet::new();
    for l in current_lkg {
        if let Ok(addr) = l.address.parse::<SocketAddr>() {
            let proto = match l.transport.protocol.to_ascii_lowercase().as_str() {
                "udp" => L4Protocol::Udp,
                _ => L4Protocol::Tcp,
            };
            lkg_bindings.insert((proto, addr.port()));
        }
    }

    for listener in listeners.iter_mut() {
        trim_in_place(&mut listener.id);
        trim_in_place(&mut listener.address);
        trim_in_place(&mut listener.transport.protocol);
        listener.transport.protocol.make_ascii_lowercase();
        trim_in_place(&mut listener.application.protocol);
        listener.application.protocol.make_ascii_lowercase();

        if listener.id.is_empty() {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: "Listener ID cannot be empty".into(),
            });
        }

        if !seen_ids.insert(listener.id.as_str()) {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!("Duplicate listener ID '{}'", listener.id),
            });
        }

        let listener_hash_id = listener.listener_id();
        if let Some(prev) = seen_hash_ids.insert(listener_hash_id, listener.id.as_str()) {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!(
                    "ListenerId u32 hash collision ({listener_hash_id}) between '{}' and '{prev}'",
                    listener.id
                ),
            });
        }

        if listener.address.is_empty() {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!(
                    "Listener '{}' must specify an address (e.g. '0.0.0.0:80')",
                    listener.id
                ),
            });
        }

        let socket_addr: SocketAddr =
            listener
                .address
                .parse()
                .map_err(|e| SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!(
                        "Listener '{}' has invalid socket address '{}': {e}",
                        listener.id, listener.address
                    ),
                })?;

        if socket_addr.port() == 0 {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!(
                    "Listener '{}' has invalid port 0 in address '{}'; a valid assigned port (> 0) is strictly required",
                    listener.id, listener.address
                ),
            });
        }

        let l4_proto = match listener.transport.protocol.as_str() {
            "tcp" => L4Protocol::Tcp,
            "udp" => L4Protocol::Udp,
            other => {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!(
                        "Listener '{}' has unsupported transport protocol '{other}'; must be 'tcp' or 'udp'",
                        listener.id
                    ),
                });
            }
        };

        match listener.application.protocol.as_str() {
            "http1" => {
                if listener.http2.is_some()
                    || listener.grpc.is_some()
                    || listener.http3.is_some()
                    || listener.raw.is_some()
                {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has protocol 'http1' but configures conflicting protocol blocks",
                            listener.id
                        ),
                    });
                }
                if let Some(ref h1) = listener.http1 {
                    validate_http1(&listener.id, h1)?;
                }
            }
            "http2" => {
                if listener.http1.is_some()
                    || listener.grpc.is_some()
                    || listener.http3.is_some()
                    || listener.raw.is_some()
                {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has protocol 'http2' but configures conflicting protocol blocks",
                            listener.id
                        ),
                    });
                }
                if let Some(ref h2) = listener.http2 {
                    validate_http2(&listener.id, h2)?;
                }
            }
            "grpc" => {
                if listener.http1.is_some()
                    || listener.http2.is_some()
                    || listener.http3.is_some()
                    || listener.raw.is_some()
                {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has protocol 'grpc' but configures conflicting protocol blocks",
                            listener.id
                        ),
                    });
                }
                if let Some(ref grpc) = listener.grpc {
                    validate_grpc(&listener.id, grpc)?;
                }
            }
            "http3" => {
                if listener.http1.is_some()
                    || listener.http2.is_some()
                    || listener.grpc.is_some()
                    || listener.raw.is_some()
                {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has protocol 'http3' but configures conflicting protocol blocks",
                            listener.id
                        ),
                    });
                }
                if let Some(ref h3) = listener.http3 {
                    validate_http3(&listener.id, h3)?;
                }
            }
            "http" => {
                if listener.grpc.is_some() || listener.raw.is_some() {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has protocol 'http' but configures conflicting protocol blocks (must not specify grpc or raw)",
                            listener.id
                        ),
                    });
                }
                if let Some(ref h1) = listener.http1 {
                    validate_http1(&listener.id, h1)?;
                }
                if let Some(ref h2) = listener.http2 {
                    validate_http2(&listener.id, h2)?;
                }
                if let Some(ref h3) = listener.http3 {
                    validate_http3(&listener.id, h3)?;
                }
            }
            "raw" | "etp" => {
                if listener.application.protocol == "etp" && listener.transport.protocol != "tcp" {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has protocol 'etp' which requires transport 'tcp'",
                            listener.id
                        ),
                    });
                }
                if listener.http1.is_some()
                    || listener.http2.is_some()
                    || listener.grpc.is_some()
                    || listener.http3.is_some()
                    || listener.ai.is_some()
                {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has protocol '{}' but configures conflicting protocol blocks",
                            listener.id, listener.application.protocol
                        ),
                    });
                }
                if let Some(ref raw) = listener.raw {
                    validate_raw(&listener.id, raw)?;
                }
            }
            "ai" => {
                if !matches!(listener.transport.protocol.as_str(), "tcp" | "udp") {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has protocol 'ai' which requires transport 'tcp' or 'udp'",
                            listener.id
                        ),
                    });
                }
                if listener.transport.protocol == "udp" && !listener.tls.enabled {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has udp/ai (HTTP/3 QUIC) which requires tls.enabled = true",
                            listener.id
                        ),
                    });
                }
                if listener.http1.is_some()
                    || listener.http2.is_some()
                    || listener.grpc.is_some()
                    || listener.http3.is_some()
                    || listener.raw.is_some()
                {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has protocol 'ai' but configures conflicting protocol blocks",
                            listener.id
                        ),
                    });
                }
                let Some(ref mut ai_cfg) = listener.ai else {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "Listener '{}' has protocol 'ai' and requires an 'ai' configuration block with mandatory 'quota_etp_id'",
                            listener.id
                        ),
                    });
                };
                ai_cfg.quota_etp_id = ai_cfg.quota_etp_id.trim().to_string();
                if ai_cfg.quota_etp_id.is_empty() {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "AI listener '{}' requires a non-empty 'quota_etp_id' (local-only mode is forbidden)",
                            listener.id
                        ),
                    });
                }
                if let Some(max_body) = ai_cfg.max_body_bytes
                    && (max_body == 0 || max_body > velda_ai::MAX_BODY_BYTES_CAP)
                {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "AI listener '{}' max_body_bytes must be between 1 and {} bytes",
                            listener.id,
                            velda_ai::MAX_BODY_BYTES_CAP
                        ),
                    });
                }
                let mut seen_models =
                    std::collections::HashSet::with_capacity(ai_cfg.model_mappings.len());
                for m in &mut ai_cfg.model_mappings {
                    m.model = m.model.trim().to_string();
                    m.llm_upstream_id = m.llm_upstream_id.trim().to_string();
                    if m.model.is_empty() || m.llm_upstream_id.is_empty() {
                        return Err(SyncError::Validation {
                            domain: "listeners".into(),
                            reason: format!(
                                "AI listener '{}' model_mappings entries require non-empty 'model' and 'llm_upstream_id'",
                                listener.id
                            ),
                        });
                    }
                    if !seen_models.insert(m.model.clone()) {
                        return Err(SyncError::Validation {
                            domain: "listeners".into(),
                            reason: format!(
                                "AI listener '{}' declares duplicate model mapping '{}'",
                                listener.id, m.model
                            ),
                        });
                    }
                }
                if let Some(ref mut g) = ai_cfg.guardrail {
                    g.action = g.action.trim().to_ascii_lowercase();
                    if g.action.is_empty() {
                        g.action = "block".into();
                    }
                    if velda_ai::guardrail::GuardrailAction::from_str_opt(&g.action).is_none() {
                        return Err(SyncError::Validation {
                            domain: "listeners".into(),
                            reason: format!(
                                "AI listener '{}' guardrail.action '{}' must be 'block' or 'redact'",
                                listener.id, g.action
                            ),
                        });
                    }
                    let mut clean_terms = Vec::with_capacity(g.blocked_terms.len());
                    let mut seen_terms =
                        std::collections::HashSet::with_capacity(g.blocked_terms.len());
                    for raw in &g.blocked_terms {
                        let t = raw.trim();
                        if t.is_empty() {
                            continue;
                        }
                        if t.len() > velda_ai::guardrail::GUARDRAIL_MAX_TERM_LEN {
                            return Err(SyncError::Validation {
                                domain: "listeners".into(),
                                reason: format!(
                                    "AI listener '{}' guardrail blocked term exceeds {} bytes",
                                    listener.id,
                                    velda_ai::guardrail::GUARDRAIL_MAX_TERM_LEN
                                ),
                            });
                        }
                        if seen_terms.insert(t.to_ascii_lowercase()) {
                            clean_terms.push(t.to_string());
                        }
                    }
                    if clean_terms.len() > velda_ai::guardrail::GUARDRAIL_MAX_BLOCKED_TERMS {
                        return Err(SyncError::Validation {
                            domain: "listeners".into(),
                            reason: format!(
                                "AI listener '{}' guardrail exceeds max {} blocked_terms",
                                listener.id,
                                velda_ai::guardrail::GUARDRAIL_MAX_BLOCKED_TERMS
                            ),
                        });
                    }
                    g.blocked_terms = clean_terms;
                }
                if let Some(ref mut c) = ai_cfg.cache
                    && c.enabled
                {
                    if c.l1_max_bytes < velda_ai::cache::CACHE_MIN_L1_BYTES
                        || c.l1_max_bytes > velda_ai::cache::CACHE_MAX_L1_BYTES
                    {
                        return Err(SyncError::Validation {
                            domain: "listeners".into(),
                            reason: format!(
                                "AI listener '{}' cache.l1_max_bytes must be between {} and {}",
                                listener.id,
                                velda_ai::cache::CACHE_MIN_L1_BYTES,
                                velda_ai::cache::CACHE_MAX_L1_BYTES
                            ),
                        });
                    }
                    if c.ttl_secs == 0 || c.ttl_secs > velda_ai::cache::CACHE_MAX_TTL_SECS {
                        return Err(SyncError::Validation {
                            domain: "listeners".into(),
                            reason: format!(
                                "AI listener '{}' cache.ttl_secs must be between 1 and {}",
                                listener.id,
                                velda_ai::cache::CACHE_MAX_TTL_SECS
                            ),
                        });
                    }
                    if !c.similarity_threshold.is_finite()
                        || c.similarity_threshold < velda_ai::cache::CACHE_MIN_THRESHOLD
                        || c.similarity_threshold > velda_ai::cache::CACHE_MAX_THRESHOLD
                    {
                        return Err(SyncError::Validation {
                            domain: "listeners".into(),
                            reason: format!(
                                "AI listener '{}' cache.similarity_threshold must be between {:.2} and {:.4}",
                                listener.id,
                                velda_ai::cache::CACHE_MIN_THRESHOLD,
                                velda_ai::cache::CACHE_MAX_THRESHOLD
                            ),
                        });
                    }
                    if c.max_l2_candidates < 8
                        || c.max_l2_candidates > velda_ai::cache::CACHE_MAX_L2_CANDIDATES
                    {
                        return Err(SyncError::Validation {
                            domain: "listeners".into(),
                            reason: format!(
                                "AI listener '{}' cache.max_l2_candidates must be between 8 and {}",
                                listener.id,
                                velda_ai::cache::CACHE_MAX_L2_CANDIDATES
                            ),
                        });
                    }
                    if c.semantic_enabled {
                        let emb_uid = c
                            .embedding_upstream_id
                            .as_deref()
                            .map(str::trim)
                            .unwrap_or("");
                        let emb_model = c.embedding_model.as_deref().map(str::trim).unwrap_or("");
                        if emb_uid.is_empty() || emb_model.is_empty() {
                            return Err(SyncError::Validation {
                                domain: "listeners".into(),
                                reason: format!(
                                    "AI listener '{}' semantic cache requires non-empty 'embedding_upstream_id' and 'embedding_model'",
                                    listener.id
                                ),
                            });
                        }
                        c.embedding_upstream_id = Some(emb_uid.to_string());
                        c.embedding_model = Some(emb_model.to_string());
                        if let Some(ref mut v_etp) = c.vector_etp_id {
                            let t = v_etp.trim().to_string();
                            if t.is_empty() {
                                c.vector_etp_id = None;
                            } else {
                                *v_etp = t;
                            }
                        }
                    }
                }
            }
            other => {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!(
                        "Listener '{}' has unsupported application protocol '{other}'; must be 'raw', 'etp', 'ai', 'http', 'http1', 'http2', 'http3', or 'grpc'",
                        listener.id
                    ),
                });
            }
        }

        if matches!(listener.application.protocol.as_str(), "raw" | "etp")
            && listener.application.streaming.is_streaming_enabled()
        {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!(
                    "Listener '{}' has streaming mode '{}' enabled, but protocol '{}' does not support L7 streaming; must be 'disable'",
                    listener.id,
                    listener.application.streaming.as_str(),
                    listener.application.protocol
                ),
            });
        }

        validate_telemetry_sampling(
            &listener.id,
            &listener.application.protocol,
            listener.telemetry_sampling,
        )?;
        validate_xdp(
            &listener.id,
            &listener.transport.protocol,
            listener.xdp.as_ref(),
        )?;

        for &(prev_id, prev_proto, prev_addr) in &parsed_bindings {
            if prev_proto == l4_proto
                && prev_addr.port() == socket_addr.port()
                && ip_addresses_overlap(prev_addr.ip(), socket_addr.ip())
            {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!(
                        "Internal port conflict: listener '{}' and listener '{}' both bind to {} ({:?})",
                        listener.id, prev_id, listener.address, l4_proto
                    ),
                });
            }
        }

        parsed_bindings.push((&listener.id, l4_proto, socket_addr));
    }

    let host_sockets = collect_host_listening_sockets();
    let has_proc_data = !host_sockets.is_empty();

    let mut host_sockets_by_port: HashMap<u16, Vec<HostListeningSocket>> =
        HashMap::with_capacity(host_sockets.len());
    for s in host_sockets {
        host_sockets_by_port.entry(s.port).or_default().push(s);
    }

    for &(id, proto, socket_addr) in &parsed_bindings {
        if lkg_bindings.contains(&(proto, socket_addr.port())) {
            continue;
        }

        let in_use = if has_proc_data {
            host_sockets_by_port
                .get(&socket_addr.port())
                .is_some_and(|matching| {
                    matching
                        .iter()
                        .any(|h| h.proto == proto && ip_addresses_overlap(h.ip, socket_addr.ip()))
                })
        } else {
            probe_socket_conflict(socket_addr, proto)
        };

        if in_use {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!(
                    "Host OS port conflict: listener '{}' cannot bind to {} ({:?}); port is already in use by another service on the host",
                    id, socket_addr, proto
                ),
            });
        }
    }

    Ok(())
}
