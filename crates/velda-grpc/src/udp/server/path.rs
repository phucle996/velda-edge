use crate::outcome::GrpcOutcome;

#[inline]
pub fn parse_grpc_path(path: &str) -> Result<(&str, &str), GrpcOutcome> {
    let bytes = path.as_bytes();
    if bytes.is_empty() || bytes[0] != b'/' {
        return Err(GrpcOutcome::Protocol(
            "gRPC path must start with leading slash '/'".into(),
        ));
    }

    if bytes.contains(&b'\0') || bytes.contains(&b'\\') {
        return Err(GrpcOutcome::Protocol(
            "Prohibited character in gRPC path".into(),
        ));
    }

    let remainder = &path[1..];
    let Some(slash_idx) = remainder.find('/') else {
        return Err(GrpcOutcome::Protocol(
            "gRPC path must contain both service and method (/{service}/{method})".into(),
        ));
    };

    let service = &remainder[..slash_idx];
    let method = &remainder[slash_idx + 1..];

    if service.is_empty() {
        return Err(GrpcOutcome::Protocol(
            "gRPC service name cannot be empty".into(),
        ));
    }

    if method.is_empty() || method.contains('/') {
        return Err(GrpcOutcome::Protocol(
            "gRPC method name cannot be empty or contain additional slashes".into(),
        ));
    }

    if service == ".." || method == ".." || service.contains("..") || method.contains("..") {
        return Err(GrpcOutcome::Protocol(
            "Path traversal prohibited in gRPC path".into(),
        ));
    }

    Ok((service, method))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_valid_grpc_udp_path() {
        let (service, method) =
            parse_grpc_path("/helloworld.Greeter/SayHello").expect("valid path");
        assert_eq!(service, "helloworld.Greeter");
        assert_eq!(method, "SayHello");
    }

    #[test]
    fn test_parse_grpc_udp_path_rejects_missing_leading_slash() {
        assert!(parse_grpc_path("helloworld.Greeter/SayHello").is_err());
    }

    #[test]
    fn test_parse_grpc_udp_path_rejects_single_segment() {
        assert!(parse_grpc_path("/helloworld.Greeter").is_err());
    }

    #[test]
    fn test_parse_grpc_udp_path_rejects_extra_slashes() {
        assert!(parse_grpc_path("/service/method/extra").is_err());
    }

    #[test]
    fn test_parse_grpc_udp_path_rejects_empty_components() {
        assert!(parse_grpc_path("//SayHello").is_err());
        assert!(parse_grpc_path("/service/").is_err());
    }

    #[test]
    fn test_parse_grpc_udp_path_rejects_null_byte_and_traversal() {
        assert!(parse_grpc_path("/service\0/method").is_err());
        assert!(parse_grpc_path("/../method").is_err());
        assert!(parse_grpc_path("/service/..").is_err());
    }
}
