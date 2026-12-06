use http::header::HeaderValue;

use crate::error::PluginError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseDynamicVar {
    RequestId,
    Status,
    TimestampEpoch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseHeaderValueSpec {
    Static(HeaderValue),
    Variable(ResponseDynamicVar),
}

impl ResponseHeaderValueSpec {
    pub fn parse(s: &str) -> Result<Self, PluginError> {
        if let Some(rest) = s.strip_prefix('$') {
            if rest == "$" {
                return Ok(Self::Static(HeaderValue::from_static("$")));
            }
            let var = match rest {
                "request_id" => ResponseDynamicVar::RequestId,
                "status" => ResponseDynamicVar::Status,
                "timestamp_epoch" => ResponseDynamicVar::TimestampEpoch,
                _ => {
                    return Err(PluginError::Config(format!(
                        "Unknown response dynamic variable '{s}'; supported variables are: $request_id, $status, $timestamp_epoch (use '$$' to escape literal '$')"
                    )));
                }
            };
            Ok(Self::Variable(var))
        } else {
            let val = HeaderValue::from_str(s).map_err(|e| {
                PluginError::Config(format!("Invalid header value string '{s}': {e}"))
            })?;
            Ok(Self::Static(val))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_value_spec() {
        assert_eq!(
            ResponseHeaderValueSpec::parse("velda-edge").unwrap(),
            ResponseHeaderValueSpec::Static(HeaderValue::from_static("velda-edge"))
        );
        assert_eq!(
            ResponseHeaderValueSpec::parse("$request_id").unwrap(),
            ResponseHeaderValueSpec::Variable(ResponseDynamicVar::RequestId)
        );
        assert_eq!(
            ResponseHeaderValueSpec::parse("$$").unwrap(),
            ResponseHeaderValueSpec::Static(HeaderValue::from_static("$"))
        );
        assert!(ResponseHeaderValueSpec::parse("$unknown_variable").is_err());
    }
}
