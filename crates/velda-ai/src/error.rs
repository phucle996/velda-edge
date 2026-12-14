#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAiErrorKind {
    InvalidJson,
    MissingModel,
    StreamingRequired,
    GuardrailBlocked,
    Unauthorized,
    KeyDisabled,
    KeyExpired,
    ModelNotAllowed,
    ModelNotFound,
    EndpointNotFound,
    MethodNotAllowed,
    PayloadTooLarge,
    QuotaExceeded5h,
    QuotaExceeded7d,
    TooManyInflight,
    UpstreamMissingUsage,
    UpstreamBadGateway,
    ModelUnavailable,
    QuotaStoreUnavailable,
    UpstreamTimeout,
}

impl OpenAiErrorKind {
    #[inline(always)]
    pub const fn status_code(self) -> u16 {
        match self {
            Self::InvalidJson
            | Self::MissingModel
            | Self::StreamingRequired
            | Self::GuardrailBlocked => 400,
            Self::Unauthorized | Self::KeyDisabled | Self::KeyExpired => 401,
            Self::ModelNotAllowed => 403,
            Self::ModelNotFound | Self::EndpointNotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::PayloadTooLarge => 413,
            Self::QuotaExceeded5h | Self::QuotaExceeded7d | Self::TooManyInflight => 429,
            Self::UpstreamMissingUsage | Self::UpstreamBadGateway => 502,
            Self::ModelUnavailable | Self::QuotaStoreUnavailable => 503,
            Self::UpstreamTimeout => 504,
        }
    }

    #[inline(always)]
    pub const fn body_json(self) -> &'static [u8] {
        match self {
            Self::InvalidJson => {
                br#"{"error":{"message":"invalid JSON request body","type":"invalid_request_error","param":null,"code":"invalid_json"}}"#
            }
            Self::MissingModel => {
                br#"{"error":{"message":"missing required 'model' field","type":"invalid_request_error","param":"model","code":"missing_model"}}"#
            }
            Self::StreamingRequired => {
                br#"{"error":{"message":"streaming is required (set stream: true)","type":"invalid_request_error","param":"stream","code":"streaming_required"}}"#
            }
            Self::GuardrailBlocked => {
                br#"{"error":{"message":"request blocked by AI guardrail policy","type":"invalid_request_error","param":"messages","code":"guardrail_blocked"}}"#
            }
            Self::Unauthorized => {
                br#"{"error":{"message":"invalid or missing AI API key","type":"invalid_request_error","param":null,"code":"invalid_api_key"}}"#
            }
            Self::KeyDisabled => {
                br#"{"error":{"message":"AI API key is disabled","type":"invalid_request_error","param":null,"code":"api_key_disabled"}}"#
            }
            Self::KeyExpired => {
                br#"{"error":{"message":"AI API key has expired","type":"invalid_request_error","param":null,"code":"api_key_expired"}}"#
            }
            Self::ModelNotAllowed => {
                br#"{"error":{"message":"this AI key is not permitted to access the requested model","type":"permission_error","param":"model","code":"model_not_allowed"}}"#
            }
            Self::ModelNotFound => {
                br#"{"error":{"message":"the requested model does not exist on this AI listener","type":"invalid_request_error","param":"model","code":"model_not_found"}}"#
            }
            Self::EndpointNotFound => {
                br#"{"error":{"message":"unknown OpenAI endpoint path","type":"invalid_request_error","param":null,"code":"not_found"}}"#
            }
            Self::MethodNotAllowed => {
                br#"{"error":{"message":"HTTP method not allowed for this OpenAI endpoint","type":"invalid_request_error","param":null,"code":"method_not_allowed"}}"#
            }
            Self::PayloadTooLarge => {
                br#"{"error":{"message":"request body exceeds AI listener max_body_bytes limit","type":"invalid_request_error","param":null,"code":"payload_too_large"}}"#
            }
            Self::QuotaExceeded5h => {
                br#"{"error":{"message":"5-hour token quota exhausted","type":"rate_limit_exceeded","param":null,"code":"quota_exceeded_5h"}}"#
            }
            Self::QuotaExceeded7d => {
                br#"{"error":{"message":"7-day token quota exhausted","type":"rate_limit_exceeded","param":null,"code":"quota_exceeded_7d"}}"#
            }
            Self::TooManyInflight => {
                br#"{"error":{"message":"concurrent in-flight request limit reached for this AI key","type":"rate_limit_exceeded","param":null,"code":"max_inflight_exceeded"}}"#
            }
            Self::UpstreamMissingUsage => {
                br#"{"error":{"message":"upstream LLM response omitted required token usage","type":"server_error","param":null,"code":"upstream_missing_usage"}}"#
            }
            Self::UpstreamBadGateway => {
                br#"{"error":{"message":"upstream LLM backend error","type":"server_error","param":null,"code":"upstream_error"}}"#
            }
            Self::ModelUnavailable => {
                br#"{"error":{"message":"all upstream endpoints for this model are unavailable or saturated","type":"server_error","param":"model","code":"model_unavailable"}}"#
            }
            Self::QuotaStoreUnavailable => {
                br#"{"error":{"message":"quota ETP storage unavailable (fail-closed)","type":"server_error","param":null,"code":"quota_store_unavailable"}}"#
            }
            Self::UpstreamTimeout => {
                br#"{"error":{"message":"upstream LLM timed out waiting for first token","type":"server_error","param":null,"code":"upstream_timeout"}}"#
            }
        }
    }
}
