UPDATE plugins
SET phase = 'custom',
    config_json = CASE
        WHEN json_type(config_json, '$.task_weight') IS NULL
        THEN json_set(config_json, '$.task_weight', 0, '$.run_in_background', json('false'))
        ELSE config_json
    END
WHERE kind = 'serverless_invoke';

UPDATE plugins
SET config_json = json_set(config_json, '$.task_weight', 0, '$.run_in_background', json('false'))
WHERE kind = 'custom_wasm'
  AND json_type(config_json, '$.task_weight') IS NULL;
