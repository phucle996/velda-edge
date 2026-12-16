ALTER TABLE llm_upstreams
    ADD COLUMN IF NOT EXISTS headers_json JSONB NOT NULL DEFAULT '[]'::jsonb;

ALTER TABLE llm_upstreams
    DROP COLUMN IF EXISTS tls_enabled,
    DROP COLUMN IF EXISTS tls_sni,
    DROP COLUMN IF EXISTS tls_insecure_skip_verify,
    DROP COLUMN IF EXISTS provider_api_key_enc;
