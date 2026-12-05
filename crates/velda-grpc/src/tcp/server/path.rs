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
    fn parse_grpc_path_cases() {
        assert_eq!(
            parse_grpc_path("/helloworld.Greeter/SayHello").unwrap(),
            ("helloworld.Greeter", "SayHello")
        );
        for invalid in [
            "helloworld.Greeter/SayHello",
            "/helloworld.Greeter",
            "/service/method/extra",
            "//SayHello",
            "/service/",
            "/service\0/method",
            "/../method",
            "/service/..",
        ] {
            assert!(parse_grpc_path(invalid).is_err());
        }
    }
}
