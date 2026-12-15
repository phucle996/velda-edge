UPDATE listeners
SET xdp_json = json_remove(
    json_set(
        xdp_json,
        '$.zero_copy_mode',
        CASE WHEN json_extract(xdp_json, '$.zero_copy') = 1 THEN 'zero_copy' ELSE 'copy' END
    ),
    '$.zero_copy'
)
WHERE xdp_json IS NOT NULL AND json_extract(xdp_json, '$.zero_copy') IS NOT NULL;
