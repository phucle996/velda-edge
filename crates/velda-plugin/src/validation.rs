use crate::config::PluginConfig;
use crate::error::PluginError;

pub fn is_known_plugin_kind(kind: &str) -> bool {
    crate::pre_route::owns_kind(kind)
        || crate::pre_upstream::owns_kind(kind)
        || crate::post_response::owns_kind(kind)
        || crate::background::owns_kind(kind)
        || crate::custom::owns_kind(kind)
}

pub fn canonical_protocol_family_for_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "cors_preflight"
        | "https_redirect"
        | "resource_limit"
        | "waf_lite"
        | "method_filter"
        | "hmac_auth"
        | "csrf"
        | "bot_detection"
        | "url_rewrite"
        | "http_cache_lookup"
        | "request_termination"
        | "serverless_invoke"
        | "security_headers"
        | "cors"
        | "http_cache_store"
        | "response_header_mutation"
        | "response_compression"
        | "openai_token_quota"
        | "custom_container" => Some("http"),
        "ip_filter"
        | "api_key_auth"
        | "jwt_auth"
        | "oauth2_introspection"
        | "ja4_filter"
        | "rate_limit"
        | "api_metering"
        | "header_mutation"
        | "canary"
        | "request_mirror"
        | "fault_injection" => Some("l7"),
        _ => None,
    }
}

#[inline]
fn trim_in_place(s: &mut String) {
    let trimmed_len = s.trim().len();
    if trimmed_len != s.len() {
        *s = s.trim().to_string();
    }
}

pub fn validate_plugin_config(plugin: &mut PluginConfig) -> Result<(), PluginError> {
    trim_in_place(&mut plugin.id);
    trim_in_place(&mut plugin.kind);

    if plugin.id.is_empty() {
        return Err(PluginError::Config("Plugin ID cannot be empty".into()));
    }

    if plugin.kind.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{}' kind cannot be empty",
            plugin.id
        )));
    }

    if !is_known_plugin_kind(&plugin.kind) {
        return Err(PluginError::Config(format!(
            "Unknown plugin kind '{}' for plugin '{}'",
            plugin.kind, plugin.id
        )));
    }

    match plugin.kind.as_str() {
        "ip_filter" => {
            let normalized = crate::pre_route::ip_filter::validation::validate_ip_filter_config(
                &plugin.id,
                &plugin.config,
            )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "cors_preflight" => {
            let normalized =
                crate::pre_route::cors_preflight::validation::validate_cors_preflight_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "resource_limit" => {
            let normalized =
                crate::pre_route::resource_limit::validation::validate_resource_limit_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "waf_lite" => {
            let normalized = crate::pre_route::waf_lite::validation::validate_waf_lite_config(
                &plugin.id,
                &plugin.config,
            )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "method_filter" => {
            let normalized =
                crate::pre_route::method_filter::validation::validate_method_filter_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "https_redirect" => {
            let normalized =
                crate::pre_route::https_redirect::validation::validate_https_redirect_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "api_key_auth" => {
            let normalized =
                crate::pre_upstream::api_key_auth::validation::validate_api_key_auth_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "jwt_auth" => {
            let normalized = crate::pre_upstream::jwt_auth::validation::validate_jwt_auth_config(
                &plugin.id,
                &plugin.config,
            )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "rate_limit" => {
            let normalized =
                crate::pre_upstream::rate_limit::validation::validate_rate_limit_config(
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "api_metering" => {
            crate::pre_upstream::api_metering::validate_api_metering_config(plugin)?;
        }
        "canary" => {
            let normalized = crate::pre_upstream::canary::validation::validate_canary_config(
                &plugin.id,
                &plugin.config,
            )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "request_mirror" => {
            let normalized =
                crate::pre_upstream::request_mirror::validation::validate_request_mirror_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "url_rewrite" => {
            let normalized =
                crate::pre_upstream::url_rewrite::validation::validate_url_rewrite_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "fault_injection" => {
            let normalized =
                crate::pre_upstream::fault_injection::validation::validate_fault_injection_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "request_termination" => {
            let normalized = crate::pre_upstream::request_termination::validation::validate_request_termination_config(&plugin.id, &plugin.config)?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "header_mutation" => {
            let normalized =
                crate::pre_upstream::header_mutation::validation::validate_header_mutation_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "hmac_auth" => {
            let normalized = crate::pre_upstream::hmac_auth::validation::validate_hmac_auth_config(
                &plugin.id,
                &plugin.config,
            )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "oauth2_introspection" => {
            let normalized = crate::pre_upstream::oauth2_introspection::validation::validate_oauth2_introspection_config(&plugin.id, &plugin.config)?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "http_cache_lookup" => {
            let normalized = crate::pre_upstream::http_cache_lookup::validation::validate_http_cache_lookup_config(&plugin.id, &plugin.config)?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "csrf" => {
            let normalized = crate::pre_upstream::csrf::validation::validate_csrf_config(
                &plugin.id,
                &plugin.config,
            )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "ja4_filter" => {
            plugin.config =
                crate::pre_upstream::ja4_filter::validation::validate_ja4_filter_config(
                    &plugin.id,
                    &plugin.config,
                )?;
        }
        "bot_detection" => {
            plugin.config =
                crate::pre_upstream::bot_detection::validation::validate_bot_detection_config(
                    &plugin.id,
                    &plugin.config,
                )?;
        }
        "security_headers" => {
            let normalized = crate::post_response::security_headers::validation::validate_security_headers_config(&plugin.id, &plugin.config)?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "openai_token_quota" => {
            let normalized = crate::post_response::openai_token_quota::validation::validate_openai_token_quota_config(
                &plugin.id,
                &plugin.config,
            )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "cors" => {
            let normalized = crate::post_response::cors::validation::validate_cors_response_config(
                &plugin.id,
                &plugin.config,
            )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "http_cache_store" => {
            let normalized = crate::post_response::http_cache_store::validation::validate_http_cache_store_config(&plugin.id, &plugin.config)?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "response_header_mutation" => {
            let normalized = crate::post_response::response_header_mutation::validation::validate_response_header_mutation_config(&plugin.id, &plugin.config)?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "response_compression" => {
            let normalized = crate::post_response::response_compression::validation::validate_response_compression_config(&plugin.id, &plugin.config)?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "health_probe" => {
            let normalized =
                crate::background::health_probe::validation::validate_health_probe_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "log_exporter" => {
            let normalized =
                crate::background::log_exporter::validation::validate_log_exporter_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "metrics_exporter" => {
            let normalized =
                crate::background::metrics_exporter::validation::validate_metrics_exporter_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "trace_exporter" => {
            let normalized =
                crate::background::trace_exporter::validation::validate_trace_exporter_config(
                    &plugin.id,
                    &plugin.config,
                )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "custom_container" => {
            let normalized = crate::custom::container::validate_custom_container_config(
                &plugin.id,
                &plugin.config,
            )?;
            plugin.config =
                serde_json::to_value(normalized).map_err(|e| PluginError::Config(e.to_string()))?;
        }
        "serverless_invoke" => {
            crate::custom::serverless_invoke::validation::validate_serverless_invoke_config(
                &plugin.id,
                &mut plugin.config,
            )?;
        }
        _ => {}
    }

    Ok(())
}

fn record_zone_policy(
    zone_raw: &str,
    max_memory_mb: usize,
    key_headers: &[String],
    owner: &'static str,
    zone_budgets: &mut std::collections::HashMap<String, usize>,
    zone_key_headers: &mut std::collections::HashMap<String, (&'static str, Vec<String>)>,
) -> Result<(), PluginError> {
    let zone = zone_raw.trim().to_string();
    let entry = zone_budgets.entry(zone.clone()).or_insert(0);
    *entry = (*entry).max(max_memory_mb);

    let mut norm_keys: Vec<String> = key_headers
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    norm_keys.sort_unstable();
    norm_keys.dedup();

    match zone_key_headers.get(&zone) {
        Some((prev_owner, prev_keys)) if *prev_keys != norm_keys => {
            return Err(PluginError::Config(format!(
                "HTTP cache zone '{zone}' has mismatched key_headers between {prev_owner} ({prev_keys:?}) and {owner} ({norm_keys:?})"
            )));
        }
        None => {
            zone_key_headers.insert(zone, (owner, norm_keys));
        }
        _ => {}
    }
    Ok(())
}

pub fn validate_plugin_dependencies(plugins: &[PluginConfig]) -> Result<(), PluginError> {
    let mut zone_budgets: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    let mut zone_key_headers: std::collections::HashMap<String, (&'static str, Vec<String>)> =
        std::collections::HashMap::new();

    for plugin in plugins {
        match plugin.kind.as_str() {
            "http_cache_lookup" => {
                if let Ok(cfg) = serde_json::from_value::<
                    crate::pre_upstream::http_cache_lookup::validation::HttpCacheLookupConfig,
                >(plugin.config.clone())
                {
                    record_zone_policy(
                        &cfg.zone,
                        cfg.max_memory_mb,
                        &cfg.key_headers,
                        "http_cache_lookup",
                        &mut zone_budgets,
                        &mut zone_key_headers,
                    )?;
                }
            }
            "http_cache_store" => {
                if let Ok(cfg) = serde_json::from_value::<
                    crate::post_response::http_cache_store::validation::HttpCacheStoreConfig,
                >(plugin.config.clone())
                {
                    record_zone_policy(
                        &cfg.zone,
                        cfg.max_memory_mb,
                        &cfg.key_headers,
                        "http_cache_store",
                        &mut zone_budgets,
                        &mut zone_key_headers,
                    )?;
                }
            }
            _ => {}
        }
    }

    let total_cache_mb: usize = zone_budgets
        .values()
        .copied()
        .fold(0usize, usize::saturating_add);
    let max_cache_mb = crate::http_cache::max_cache_memory_mb();
    if total_cache_mb > max_cache_mb {
        return Err(PluginError::Config(format!(
            "Aggregate HTTP cache memory budget across zones ({total_cache_mb} MB) exceeds ceiling {max_cache_mb} MB ({}% of system memory)",
            crate::http_cache::CACHE_MEMORY_CEILING_PERCENT
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cache_pair(
        zone_a: &str,
        keys_a: Vec<&str>,
        zone_b: &str,
        keys_b: Vec<&str>,
    ) -> Vec<PluginConfig> {
        vec![
            PluginConfig {
                id: "cache-lookup-main".into(),
                kind: "http_cache_lookup".into(),
                config: json!({
                    "zone": zone_a,
                    "cacheable_methods": ["GET"],
                    "bypass_authenticated_requests": true,
                    "key_headers": keys_a,
                    "preferred_encodings": ["zstd"],
                    "max_memory_mb": 32,
                    "default_ttl_secs": 300
                }),
            },
            PluginConfig {
                id: "cache-store-main".into(),
                kind: "http_cache_store".into(),
                config: json!({
                    "zone": zone_b,
                    "cacheable_methods": ["GET"],
                    "cacheable_status": [200],
                    "max_payload_bytes": 1024,
                    "default_ttl_secs": 300,
                    "respect_cache_control": true,
                    "bypass_authenticated_requests": true,
                    "key_headers": keys_b,
                    "async_precompression": false,
                    "max_memory_mb": 32
                }),
            },
        ]
    }

    #[test]
    fn cache_zone_key_headers() {
        let matching = cache_pair(
            "api",
            vec!["X-User-ID", "X-Tenant-ID"],
            "api",
            vec!["x-tenant-id", "x-user-id"],
        );
        assert!(validate_plugin_dependencies(&matching).is_ok());

        let mismatched = cache_pair("api", vec!["x-tenant-id"], "api", vec![]);
        let err = validate_plugin_dependencies(&mismatched).unwrap_err();
        assert!(err.to_string().contains("mismatched key_headers"));

        let distinct_zones = cache_pair("api_a", vec!["x-tenant-id"], "api_b", vec![]);
        assert!(validate_plugin_dependencies(&distinct_zones).is_ok());
    }

    #[test]
    fn canonical_protocol_family() {
        assert_eq!(
            canonical_protocol_family_for_kind("bot_detection"),
            Some("http")
        );
        assert_eq!(
            canonical_protocol_family_for_kind("security_headers"),
            Some("http")
        );
        assert_eq!(canonical_protocol_family_for_kind("ja4_filter"), Some("l7"));
        assert_eq!(canonical_protocol_family_for_kind("log_exporter"), None);
    }
}
