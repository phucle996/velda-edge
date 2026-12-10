UPDATE plugins
SET kind = 'custom_container',
    config_json = CASE
        WHEN json_type(config_json, '$.max_log_bytes') IS NOT NULL THEN config_json
        ELSE json_set(config_json, '$.max_log_bytes', 4096)
    END
WHERE kind = 'custom_wasm';
