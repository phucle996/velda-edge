import { ipFilterPlugin } from './pre_route/ip_filter';
import { corsPreflightPlugin } from './pre_route/cors_preflight';
import { resourceLimitPlugin } from './pre_route/resource_limit';
import { wafLitePlugin } from './pre_route/waf_lite';
import { methodFilterPlugin } from './pre_route/method_filter';
import { httpsRedirectPlugin } from './pre_route/https_redirect';

import { apiKeyAuthPlugin } from './pre_upstream/api_key_auth';
import { jwtAuthPlugin } from './pre_upstream/jwt_auth';
import { hmacAuthPlugin } from './pre_upstream/hmac_auth';
import { oauth2IntrospectionPlugin } from './pre_upstream/oauth2_introspection';
import { csrfPlugin } from './pre_upstream/csrf';
import { ja4FilterPlugin } from './pre_upstream/ja4_filter';
import { botDetectionPlugin } from './pre_upstream/bot_detection';
import { rateLimitPlugin } from './pre_upstream/rate_limit';
import { apiMeteringPlugin } from './pre_upstream/api_metering';
import { headerMutationPlugin } from './pre_upstream/header_mutation';
import { urlRewritePlugin } from './pre_upstream/url_rewrite';
import { canaryPlugin } from './pre_upstream/canary';
import { requestMirrorPlugin } from './pre_upstream/request_mirror';
import { httpCacheLookupPlugin } from './pre_upstream/http_cache_lookup';
import { faultInjectionPlugin } from './pre_upstream/fault_injection';
import { requestTerminationPlugin } from './pre_upstream/request_termination';

import { securityHeadersPlugin } from './post_response/security_headers';
import { corsPlugin } from './post_response/cors';
import { httpCacheStorePlugin } from './post_response/http_cache_store';
import { responseHeaderMutationPlugin } from './post_response/response_header_mutation';
import { responseCompressionPlugin } from './post_response/response_compression';
import { openaiTokenQuotaPlugin } from './post_response/openai_token_quota';

import { healthProbePlugin } from './background/health_probe';
import { logExporterPlugin } from './background/log_exporter';
import { metricsExporterPlugin } from './background/metrics_exporter';
import { traceExporterPlugin } from './background/trace_exporter';

import { customContainerPlugin } from './custom/custom_container';
import { serverlessInvokePlugin } from './custom/serverless_invoke';

import type { PluginDefinition } from './types';

export * from './types';

export const PLUGIN_CATALOG: PluginDefinition[] = [
  ipFilterPlugin,
  corsPreflightPlugin,
  resourceLimitPlugin,
  wafLitePlugin,
  methodFilterPlugin,
  httpsRedirectPlugin,

  apiKeyAuthPlugin,
  jwtAuthPlugin,
  hmacAuthPlugin,
  oauth2IntrospectionPlugin,
  csrfPlugin,
  ja4FilterPlugin,
  botDetectionPlugin,
  rateLimitPlugin,
  apiMeteringPlugin,
  headerMutationPlugin,
  urlRewritePlugin,
  canaryPlugin,
  requestMirrorPlugin,
  httpCacheLookupPlugin,
  faultInjectionPlugin,
  requestTerminationPlugin,

  securityHeadersPlugin,
  corsPlugin,
  httpCacheStorePlugin,
  responseHeaderMutationPlugin,
  responseCompressionPlugin,
  openaiTokenQuotaPlugin,

  healthProbePlugin,
  logExporterPlugin,
  metricsExporterPlugin,
  traceExporterPlugin,

  customContainerPlugin,
  serverlessInvokePlugin,
];

export function findPluginSpec(kind: string): PluginDefinition | undefined {
  return PLUGIN_CATALOG.find((p) => p.kind === kind);
}
