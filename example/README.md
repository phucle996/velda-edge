# Velda Edge — Examples & Configuration Schemas

| Directory | Pillar | Contents |
|---|---|---|
| [`schema/`](schema/README.md) | Reference | Canonical declarative JSON configuration schemas and specifications (`listeners`, `routes`, `upstreams`, `plugins`, `tls`, `runtime`, `manifest`). |
| [`container/`](container/README.md) | Container + ETP | Runnable Rust (`no_std`) `.wasm` edge workers (`hello-worker` starter and `etp-session-guard` Valkey/Redis ETP auth + rate limiter) with ABI v1 guide and offline `velda-container` simulation commands. |
| [`reverse-proxy/`](reverse-proxy/README.md) | Traffic Gateway | Full L7 Reverse Proxy & API Gateway bundle fronting the [Pulse](https://github.com/phucle996/pulse) 5-microservice social network (WRR replicas, `waf_lite`, HS256 `jwt_auth`, `rate_limit`, `response_compression`, SSE streaming, and `/internal/*` edge blocking). |
| [`ai-gateway/`](ai-gateway/README.md) | AI Gateway | Dedicated OpenAI-compatible streaming `ai` listener with SHA-256 AI Keys, Input/Output Guardrails, per-core Token Micro-Quota (`valkey-ai` ETP), and 2-Tier L1 Exact + L2 SQ8 Semantic Cache (ready for local Ollama / vLLM). |
