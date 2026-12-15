UPDATE listeners SET protocol = 'grpc_h2' WHERE protocol = 'grpc';
UPDATE listeners SET protocol = 'ai' WHERE protocol = 'ai_h3';
UPDATE listeners
SET protocol_config_json = jsonb_set(protocol_config_json - 'raw', '{tcp}', protocol_config_json->'raw')
WHERE protocol IN ('tcp', 'etp') AND protocol_config_json ? 'raw';
UPDATE listeners
SET protocol_config_json = '{}'::jsonb
WHERE protocol = 'udp';

UPDATE upstreams SET application_protocol = 'grpc_h3' WHERE application_protocol = 'grpc' AND transport_protocol IN ('quic', 'udp');
UPDATE upstreams SET application_protocol = 'grpc_h2' WHERE application_protocol = 'grpc';
UPDATE upstreams SET application_protocol = 'udp' WHERE application_protocol = 'raw' AND transport_protocol = 'udp';
UPDATE upstreams SET application_protocol = 'tcp' WHERE application_protocol = 'raw';
