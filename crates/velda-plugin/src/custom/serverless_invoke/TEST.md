# `serverless_invoke` — Verification & Test Report

---

## 1. Commands

```bash
cargo test -p velda-plugin -- custom::serverless_invoke
cargo test -p velda-plugin -- factory::tests::build_route_plan_and_task_plan
cargo clippy -p velda-plugin --all-targets -- -D warnings
```

---

## 2. Verified Unit Test Cases

| Test | Verifies | Result |
| :--- | :--- | :---: |
| `custom::serverless_invoke::plugin::tests::sync_aws_lambda_api_gateway_v2` | Pre-baked `AwsLambdaProvider` builds `/2015-03-31/functions/orders-fn/invocations?Qualifier=prod`, signs `AWS4-HMAC-SHA256`, sets `X-Amz-Invocation-Type: RequestResponse`, encodes API Gateway v2 event (`rawPath`), and decodes Lambda JSON response (`201`, headers, body). | **PASS** |
| `custom::serverless_invoke::plugin::tests::async_openfaas_returns_202` | Pre-baked `OpenFaaSProvider` returns `202 Accepted` synchronously on Frontline via bounded `mpsc`, while Shadow drainer task invokes `POST /async-function/image-resize HTTP/1.1` with pre-baked `X-Hub-Signature: sha256=...` HMAC and shuts down cleanly on watch signal. | **PASS** |
| `factory::tests::build_route_plan_and_task_plan` | Verifies `TaskPlan` math for `serverless_invoke`: hot-path `async` ignores `w_input` (`weight = 0 + 10 = 10` on `Shadow`), while `background` sums `0 + 10 + 25 = 35` (`TaskKind::Dynamic` on `Shadow`). | **PASS** |
