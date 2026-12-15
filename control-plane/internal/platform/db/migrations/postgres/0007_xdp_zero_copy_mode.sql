UPDATE listeners
SET xdp_json = jsonb_set(
    xdp_json - 'zero_copy',
    '{zero_copy_mode}',
    CASE WHEN (xdp_json->>'zero_copy') = 'true' THEN '"zero_copy"'::jsonb ELSE '"copy"'::jsonb END
)
WHERE xdp_json IS NOT NULL AND xdp_json ? 'zero_copy';
