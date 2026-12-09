UPDATE plugins
SET phase = 'custom',
    config_json = CASE
        WHEN config_json ? 'task_weight' THEN config_json
        ELSE config_json || '{"task_weight": 0, "run_in_background": false}'::jsonb
    END
WHERE kind = 'serverless_invoke';

UPDATE plugins
SET config_json = config_json || '{"task_weight": 0, "run_in_background": false}'::jsonb
WHERE kind = 'custom_wasm'
  AND NOT (config_json ? 'task_weight');
