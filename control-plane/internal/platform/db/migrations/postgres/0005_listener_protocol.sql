UPDATE listeners SET application_protocol = 'http3' WHERE transport_protocol = 'udp' AND application_protocol = 'http';
UPDATE listeners SET application_protocol = 'grpc_h3' WHERE transport_protocol = 'udp' AND application_protocol = 'grpc';
UPDATE listeners SET application_protocol = 'ai_h3' WHERE transport_protocol = 'udp' AND application_protocol = 'ai';
UPDATE listeners SET application_protocol = 'udp' WHERE transport_protocol = 'udp' AND application_protocol = 'raw';
UPDATE listeners SET application_protocol = 'tcp' WHERE transport_protocol = 'tcp' AND application_protocol = 'raw';
ALTER TABLE listeners RENAME COLUMN application_protocol TO protocol;
ALTER TABLE listeners DROP COLUMN IF EXISTS transport_protocol;
