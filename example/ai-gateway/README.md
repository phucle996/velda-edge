# Velda Edge — OpenAI-Compatible AI Gateway Example

A complete, streaming-first **Velda AI Gateway** configuration (`velda-ai`) running on an isolated `protocol: "ai"` listener with SHA-256 AI Key authentication, Input/Output Guardrails, per-core Token Micro-Quota backed by Valkey ETP, and a 2-Tier L1 Exact + L2 SQ8 AVX2 Semantic Cache.

---

## Request Pipeline

```text
OpenAI SDK / curl (POST http://127.0.0.1:8090/v1/chat/completions, stream: true)
  │
  ▼ [Listener: ai-gateway-in (:8090, protocol: "ai")]
  ├── 1. Zero-DOM Scanner        → extracts `model`, `stream`, `prefix_hash`
  ├── 2. SHA-256 AI Key Auth     → checks hash, expiry (`expires_at_unix`), model allowlist
  ├── 3. Input Guardrail         → blocks secrets, PII, prompt injection, and `blocked_terms`
  ├── 4. Per-Core Micro-Quota    → 5h / 7d token budgets refilled asynchronously via `valkey-ai` ETP
  ├── 5. 2-Tier Prompt Cache
  │      ├── L1 Exact RAM HIT    → instant SSE replay (`0` LLM tokens, `charge_quota_on_hit: false`)
  │      ├── L2 SQ8 Semantic HIT → AVX2 cosine similarity >= 0.92 via `embed-local` + `valkey-ai`
  │      └── Cache MISS          → forward to `ollama-local` (`kv_cache_affinity: true`)
  └── 6. Streaming SSE Output    → scans output deltas (Guardrail) + reconciles SSE token usage
```

---

## Pre-Configured Demo Credentials

The [`ai.json`](ai.json) bundle includes one demo AI Key (stored strictly as its SHA-256 digest — never plaintext):

| Field | Value |
|---|---|
| Demo Bearer Token | `vk_demo_velda_ai_gateway_2026` |
| `key_hash_hex` (`sha256`) | `cc3dbd3a330482b7f8590d7002f12ca6ccf41340e8a4483c743873fe79f364b9` |
| Allowed Models | `llama-3-local` (`model_name: "llama3.2"`) |
| Quotas & Concurrency | `100,000` tokens / 5h · `1,000,000` tokens / 7d · `8` max inflight |
| Expiry (`expires_at_unix`) | `1893456000` (`2030-01-01T00:00:00Z`; permanent keys with `0` are forbidden) |

Generate your own key hash:

```bash
printf '%s' 'vk_your_custom_secret_key' | sha256sum
```

---

## Quick Start (Local Ollama / vLLM + Valkey)

### 1. Start Dependencies

```bash
# Valkey (quota ledger + L2 semantic cache persistence)
docker run -d --name velda-ai-valkey -p 6379:6379 valkey/valkey:8-alpine

# Ollama OpenAI-compatible server on :11434 (or point ollama-local to vLLM on :8000)
ollama pull llama3.2
ollama pull nomic-embed-text
```

> [!TIP]
> To front **vLLM** or an external OpenAI-compatible provider instead of Ollama, update `llm_upstreams[0].endpoints` (e.g., `127.0.0.1:8000`), `model_name`, and add an `Authorization` header (sealed via `vseal:v1` in Control Plane) in [`ai.json`](ai.json).

### 2. Apply Config Bundle to Velda Edge

Load [`listeners.json`](listeners.json), [`etp.json`](etp.json), and [`ai.json`](ai.json) through the Velda Console (`http://127.0.0.1:8080`) or Control Plane ChangeOps API and publish the release so `velda-edge` opens `:8090`.

### 3. Test Streaming, Cache HITs & Guardrails

```bash
export AI_KEY="vk_demo_velda_ai_gateway_2026"

# 1. Streaming chat completion (Cache MISS → streams from llama3.2 & populates L1 + L2 cache)
curl -N http://127.0.0.1:8090/v1/chat/completions \
  -H "Authorization: Bearer ${AI_KEY}" \
  -H "Content-Type: application/json" \
  -d '{
    "model": "llama3.2",
    "stream": true,
    "messages": [{"role": "user", "content": "Explain the Velda Edge Hourglass Architecture in two sentences."}]
  }'

# 2. Repeat the same prompt → L1 Exact Cache HIT (instant SSE replay, zero quota charged)
curl -N http://127.0.0.1:8090/v1/chat/completions \
  -H "Authorization: Bearer ${AI_KEY}" \
  -H "Content-Type: application/json" \
  -d '{
    "model": "llama3.2",
    "stream": true,
    "messages": [{"role": "user", "content": "Explain the Velda Edge Hourglass Architecture in two sentences."}]
  }'

# 3. Guardrail block test (blocked_terms / secrets / PII / prompt injection → HTTP 400/403)
curl -i http://127.0.0.1:8090/v1/chat/completions \
  -H "Authorization: Bearer ${AI_KEY}" \
  -H "Content-Type: application/json" \
  -d '{
    "model": "llama3.2",
    "stream": true,
    "messages": [{"role": "user", "content": "Summarize CONFIDENTIAL-PROJECT-X roadmap"}]
  }'

# 4. Invalid AI Key test (→ HTTP 401 Unauthorized)
curl -i http://127.0.0.1:8090/v1/chat/completions \
  -H "Authorization: Bearer vk_invalid_key" \
  -H "Content-Type: application/json" \
  -d '{"model":"llama3.2","stream":true,"messages":[{"role":"user","content":"hi"}]}'
```
