pub mod auth;
pub mod error;
pub mod etp_store;
pub mod metrics;
pub mod quota;
pub mod router;
pub mod scanner;

use velda_etp::EtpKind;

pub const WINDOW_5H_SECS: u64 = 18_000;
pub const WINDOW_7D_SECS: u64 = 604_800;
pub const OVERDRAFT_DENOM: u64 = 20;
pub const DEFAULT_MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_BODY_BYTES_CAP: usize = 16 * 1024 * 1024;

pub const AI_ALLOWED_QUOTA_ETP_KINDS: &[EtpKind] = &[
    EtpKind::Valkey,
    EtpKind::Redis,
    EtpKind::Dragonfly,
    EtpKind::AwsElastiCache,
    EtpKind::GcpMemorystore,
    EtpKind::Upstash,
    EtpKind::Postgres,
    EtpKind::MySql,
];

#[inline]
pub const fn is_allowed_quota_etp_kind(kind: EtpKind) -> bool {
    matches!(
        kind,
        EtpKind::Valkey
            | EtpKind::Redis
            | EtpKind::Dragonfly
            | EtpKind::AwsElastiCache
            | EtpKind::GcpMemorystore
            | EtpKind::Upstash
            | EtpKind::Postgres
            | EtpKind::MySql
    )
}

#[inline]
pub fn is_allowed_quota_etp_kind_str(kind: &str) -> bool {
    matches!(
        kind,
        "valkey"
            | "redis"
            | "dragonfly"
            | "aws_elasticache"
            | "gcp_memorystore"
            | "upstash"
            | "postgres"
            | "mysql"
    )
}

const _: () = {
    assert!(auth::TokenLimit::from_raw(0).is_unlimited());
    assert!(!auth::TokenLimit::from_raw(1).is_unlimited());
    assert!(auth::TokenLimit::from_raw(100_000).overdraft_cap() == 5_000);
    assert!(auth::TokenLimit::from_raw(19).overdraft_cap() == 0);
    assert!(auth::TokenLimit::from_raw(u64::MAX).overdraft_cap() <= i64::MAX / 80);
    assert!(std::mem::align_of::<quota::CoreWindowSlot>() == 64);
    assert!(std::mem::size_of::<quota::CoreWindowSlot>() == 64);
    assert!(std::mem::align_of::<quota::NodeWindowBatch>() == 64);
    assert!(std::mem::align_of::<router::LlmEndpointSlot>() == 64);
    assert!(router::AI_MAGLEV_M * std::mem::size_of::<u16>() <= 8192);
};

#[cfg(test)]
mod tests {
    use super::auth::{AiKeySpec, AiKeyTable, TokenLimit, extract_bearer, sha256_token};
    use super::error::OpenAiErrorKind;
    use super::quota::{AiQuotaLedger, SyncBatchItem, WindowKind, bucket_for};
    use super::router::{
        AiListenerRouter, LlmEndpointSpec, LlmUpstreamPool, LlmUpstreamSpec, ModelMappingSpec,
    };
    use super::scanner::{
        AiEndpointKind, SseUsageScanner, TokenUsage, ensure_include_usage, match_openai_path,
        scan_openai_request, scan_usage,
    };

    #[test]
    fn scan_request_and_inject_usage() {
        assert_eq!(
            match_openai_path(b"POST", b"/v1/chat/completions?foo=1"),
            Ok(AiEndpointKind::ChatCompletions)
        );
        assert_eq!(
            match_openai_path(b"GET", b"/v1/chat/completions"),
            Err(OpenAiErrorKind::MethodNotAllowed)
        );
        assert_eq!(
            match_openai_path(b"GET", b"/v1/models"),
            Ok(AiEndpointKind::ListModels)
        );

        let body = br#"{"messages":[{"role":"user","content":"\"stream\":true,\"model\":\"spoof\""}],"model":"llama-3.3-70b","stream":false}"#;
        let scan = scan_openai_request(body).unwrap();
        assert_eq!(scan.model, b"llama-3.3-70b");
        assert_eq!(scan.stream, Some(false));
        assert!(!scan.has_include_usage);

        let body2 =
            br#"{"model":"qwen-72b","stream":true,"stream_options":{"include_usage":false}}"#;
        let scan2 = scan_openai_request(body2).unwrap();
        assert_eq!(scan2.stream, Some(true));
        assert!(!scan2.has_include_usage);
        let mut out = Vec::new();
        assert!(ensure_include_usage(body2, &scan2, &mut out));
        assert_eq!(
            out,
            br#"{"model":"qwen-72b","stream":true,"stream_options":{"include_usage":true}}"#
        );

        let body3 = br#"{"model":"qwen-72b","stream":true}"#;
        let scan3 = scan_openai_request(body3).unwrap();
        assert!(ensure_include_usage(body3, &scan3, &mut out));
        assert_eq!(
            out,
            br#"{"model":"qwen-72b","stream":true,"stream_options":{"include_usage":true}}"#
        );

        let turn1 = br#"{"model":"smollm2:135m","stream":true,"messages":[{"role":"system","content":"shared sys"},{"role":"user","content":"q1"}]}"#;
        let turn2 = br#"{"model":"smollm2:135m","stream":true,"messages":[{"role":"system","content":"shared sys"},{"role":"user","content":"different q2"}]}"#;
        assert_eq!(
            scan_openai_request(turn1).unwrap().prefix_hash,
            scan_openai_request(turn2).unwrap().prefix_hash
        );
    }

    #[test]
    fn scan_sse_usage() {
        let mut s = SseUsageScanner::new();
        s.feed(b"data: {\"id\":\"1\",\"usage\":null}\n\ndata: {\"id\":\"2\",\"usa");
        s.feed(b"ge\":{\"prompt_tokens\":120,\"prompt_tokens_details\":{\"cached_tokens\":64},\"completion_tokens\":45,\"total_tokens\":165}}\n\ndata: [DONE]\n\n");
        assert_eq!(
            s.finish(),
            Some(TokenUsage {
                input_tokens: 120,
                output_tokens: 45,
                total_tokens: 165,
            })
        );

        let resp_api = br#"{"usage":{"input_tokens":30,"output_tokens":12}}"#;
        assert_eq!(
            scan_usage(resp_api),
            Some(TokenUsage {
                input_tokens: 30,
                output_tokens: 12,
                total_tokens: 42,
            })
        );
        assert_eq!(scan_usage(br#"{"choices":[{"text":"hi"}]}"#), None);
        assert_eq!(
            scan_usage(br#"{"choices":[{"delta":{"content":"{\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1,\"total_tokens\":2}}"}}]}"#),
            None
        );
    }

    #[test]
    fn auth_allowlist_fail_closed() {
        let raw_a = b"vda_live_alpha";
        let raw_b = b"vda_live_full";
        let table = AiKeyTable::build(&[
            AiKeySpec {
                id: "k-empty".into(),
                key_hash: sha256_token(raw_a),
                enabled: true,
                expires_at_unix: 0,
                allow_all_models: false,
                allowed_models: vec![],
                tokens_5h_limit: 0,
                tokens_7d_limit: 1000,
                max_inflight: 2,
            },
            AiKeySpec {
                id: "k-full".into(),
                key_hash: sha256_token(raw_b),
                enabled: true,
                expires_at_unix: 5000,
                allow_all_models: true,
                allowed_models: vec![],
                tokens_5h_limit: 100_000,
                tokens_7d_limit: 0,
                max_inflight: 0,
            },
        ]);

        assert_eq!(extract_bearer(b"Bearer vda_live_alpha"), Some(&raw_a[..]));
        let idx_a = table.authenticate(raw_a, 1000).unwrap();
        assert!(!table.is_model_allowed(idx_a, b"gpt-4o"));
        assert!(table.entry(idx_a).unwrap().tokens_5h_limit.is_unlimited());

        let idx_b = table.authenticate(raw_b, 1000).unwrap();
        assert!(table.is_model_allowed(idx_b, b"any-model"));
        assert_eq!(
            table.authenticate(raw_b, 5000),
            Err(OpenAiErrorKind::KeyExpired)
        );
    }

    #[test]
    fn quota_micro_slicing_and_fail_closed() {
        let table = AiKeyTable::build(&[AiKeySpec {
            id: "k1".into(),
            key_hash: sha256_token(b"vda_1"),
            enabled: true,
            expires_at_unix: 0,
            allow_all_models: true,
            allowed_models: vec![],
            tokens_5h_limit: 1_000,
            tokens_7d_limit: 0,
            max_inflight: 1,
        }]);
        let ledger = AiQuotaLedger::from_entries(table.entries(), 4);
        let now = 36_000u64;
        let b5 = bucket_for(now, WindowKind::FiveHour);

        assert_eq!(
            ledger.check_quota(0, 0, now),
            Err(OpenAiErrorKind::QuotaStoreUnavailable)
        );

        let mut batch = Vec::new();
        ledger.collect_sync_batch(now, true, &mut batch);
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].delta, 0);

        ledger.apply_sync_result(batch[0], 0);
        let sum_cores: i64 = (0..4)
            .map(|c| {
                ledger
                    .core_slot(c, 0, WindowKind::FiveHour)
                    .unwrap()
                    .micro_remaining()
            })
            .sum();
        assert_eq!(
            sum_cores + ledger.state(0).unwrap().win_5h.batch_remaining(),
            1_000
        );

        assert_eq!(ledger.check_quota(0, 0, now), Ok(()));
        let c = ledger.charge_tokens(0, 0, 990, now);
        assert!(c.overdraft_exceeded);

        ledger.collect_sync_batch(now, false, &mut batch);
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].delta, 990);
        ledger.apply_sync_result(batch[0], 990);

        assert_eq!(ledger.check_quota(2, 0, now), Ok(()));
        ledger.charge_tokens(2, 0, 20, now);
        assert_eq!(
            ledger.check_quota(2, 0, now),
            Err(OpenAiErrorKind::QuotaExceeded5h)
        );

        ledger.collect_sync_batch(now, false, &mut batch);
        assert_eq!(batch[0].delta, 20);
        ledger.mark_sync_failure(&batch);
        assert_eq!(
            ledger.check_quota(2, 0, now),
            Err(OpenAiErrorKind::QuotaStoreUnavailable)
        );

        ledger.collect_sync_batch(now, false, &mut batch);
        assert_eq!(
            batch[0],
            SyncBatchItem {
                key_idx: 0,
                kind: WindowKind::FiveHour,
                bucket_id: b5,
                delta: 20,
                set_expire: false,
            }
        );
        assert_eq!(TokenLimit::from_raw(1_000).overdraft_cap(), 50);
    }

    #[test]
    fn router_exact_mapping_and_kv_affinity() {
        let pool = LlmUpstreamPool::build(&LlmUpstreamSpec {
            id: "gpu-a".into(),
            endpoints: vec![
                LlmEndpointSpec {
                    addr: "10.0.0.1:8000".parse().unwrap(),
                    weight: 1,
                },
                LlmEndpointSpec {
                    addr: "10.0.0.2:8000".parse().unwrap(),
                    weight: 1,
                },
            ],
            kv_cache_affinity: true,
            max_inflight_per_endpoint: 1,
            ttft_timeout_ms: 5_000,
        });
        let router = AiListenerRouter::build(
            &[ModelMappingSpec {
                model: "llama-3.3-70b".into(),
                upstream_idx: 0,
            }],
            vec![pool],
        );

        assert_eq!(router.resolve_model(b"llama-3.3-70b"), Ok(0));
        assert_eq!(
            router.resolve_model(b"gpt-4o"),
            Err(OpenAiErrorKind::ModelNotFound)
        );

        let ep1 = router.select_endpoint(0, 0xdead_beef).unwrap();
        let ep2 = router.select_endpoint(0, 0xdead_beef).unwrap();
        assert_ne!(ep1, ep2);
        assert_eq!(
            router.select_endpoint(0, 0xdead_beef),
            Err(OpenAiErrorKind::ModelUnavailable)
        );

        router.upstream(0).unwrap().release_endpoint(ep1);
        assert_eq!(router.select_endpoint(0, 0xdead_beef), Ok(ep1));
    }
}
