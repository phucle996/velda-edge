UPDATE plugins
SET kind = 'custom_container',
    config_json = CASE
        WHEN config_json ? 'max_log_bytes' THEN config_json
        ELSE config_json || '{"max_log_bytes": 4096}'::jsonb
    END
WHERE kind = 'custom_wasm';
