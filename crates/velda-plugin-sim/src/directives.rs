use velda_plugin::custom::{
    BodyMode, HeaderMode, MAX_BODY_CLONE_BYTES, MAX_HEADER_CLONE_BYTES, VELDA_ABI_VERSION,
    VeldaMeta,
};

pub fn parse_mandatory_directives(source: &str) -> Result<VeldaMeta, String> {
    let mut header: Option<(HeaderMode, u32)> = None;
    let mut body: Option<(BodyMode, u32)> = None;

    for (line_idx, raw_line) in source.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let comment_body = if let Some(rest) = trimmed.strip_prefix("//") {
            rest.trim()
        } else if let Some(rest) = trimmed.strip_prefix(";;") {
            rest.trim()
        } else if let Some(rest) = trimmed.strip_prefix('#') {
            if trimmed.starts_with("#velda.") {
                trimmed
            } else {
                rest.trim()
            }
        } else {
            break;
        };

        let directive = if let Some(rest) = comment_body.strip_prefix("#velda.") {
            rest
        } else if let Some(rest) = comment_body.strip_prefix("@velda.") {
            rest
        } else {
            continue;
        };

        let line_no = line_idx + 1;
        if let Some(hdr_spec) = directive.strip_prefix("header.") {
            if header.is_some() {
                return Err(format!(
                    "Line {line_no}: duplicate #velda.header.* directive"
                ));
            }
            header = Some(parse_header_directive(hdr_spec, line_no)?);
        } else if let Some(body_spec) = directive.strip_prefix("body.") {
            if body.is_some() {
                return Err(format!("Line {line_no}: duplicate #velda.body.* directive"));
            }
            body = Some(parse_body_directive(body_spec, line_no)?);
        } else if directive.starts_with("phase") {
            return Err(format!(
                "Line {line_no}: #velda.phase(...) is forbidden — phase placement is controlled exclusively by Route config"
            ));
        } else {
            return Err(format!(
                "Line {line_no}: unknown Velda directive '#velda.{directive}'"
            ));
        }
    }

    let (header_mode, header_max_bytes) = header.ok_or_else(|| {
        "Missing mandatory #velda.header.* directive at top of file (expected #velda.header.none(), ref(), ref_mut(), clone(BYTES), or clone_mut(BYTES); zero silent fallback)".to_string()
    })?;
    let (body_mode, body_max_bytes) = body.ok_or_else(|| {
        "Missing mandatory #velda.body.* directive at top of file (expected #velda.body.none(), clone(BYTES), or clone_mut(BYTES); zero silent fallback)".to_string()
    })?;

    let meta = VeldaMeta {
        abi_version: VELDA_ABI_VERSION,
        header_mode,
        body_mode,
        header_max_bytes,
        body_max_bytes,
    };
    meta.validate().map_err(|e| e.to_string())?;
    Ok(meta)
}

fn parse_header_directive(spec: &str, line_no: usize) -> Result<(HeaderMode, u32), String> {
    let s = spec.trim();
    if s == "none()" {
        return Ok((HeaderMode::None, 0));
    }
    if s == "ref()" {
        return Ok((HeaderMode::Ref, 0));
    }
    if s == "ref_mut()" {
        return Ok((HeaderMode::RefMut, 0));
    }
    if let Some(arg) = s.strip_prefix("clone(").and_then(|r| r.strip_suffix(')')) {
        let bytes = parse_strict_bytes(arg, "header.clone", MAX_HEADER_CLONE_BYTES, line_no)?;
        return Ok((HeaderMode::Clone, bytes));
    }
    if let Some(arg) = s
        .strip_prefix("clone_mut(")
        .and_then(|r| r.strip_suffix(')'))
    {
        let bytes = parse_strict_bytes(arg, "header.clone_mut", MAX_HEADER_CLONE_BYTES, line_no)?;
        return Ok((HeaderMode::CloneMut, bytes));
    }
    Err(format!(
        "Line {line_no}: invalid #velda.header.{s} (expected none(), ref(), ref_mut(), clone(BYTES), or clone_mut(BYTES))"
    ))
}

fn parse_body_directive(spec: &str, line_no: usize) -> Result<(BodyMode, u32), String> {
    let s = spec.trim();
    if s == "none()" {
        return Ok((BodyMode::None, 0));
    }
    if let Some(arg) = s.strip_prefix("clone(").and_then(|r| r.strip_suffix(')')) {
        let bytes = parse_strict_bytes(arg, "body.clone", MAX_BODY_CLONE_BYTES, line_no)?;
        return Ok((BodyMode::Clone, bytes));
    }
    if let Some(arg) = s
        .strip_prefix("clone_mut(")
        .and_then(|r| r.strip_suffix(')'))
    {
        let bytes = parse_strict_bytes(arg, "body.clone_mut", MAX_BODY_CLONE_BYTES, line_no)?;
        return Ok((BodyMode::CloneMut, bytes));
    }
    Err(format!(
        "Line {line_no}: invalid #velda.body.{s} (expected none(), clone(BYTES), or clone_mut(BYTES))"
    ))
}

fn parse_strict_bytes(raw: &str, label: &str, max: u32, line_no: usize) -> Result<u32, String> {
    let clean = raw.trim().replace('_', "");
    if clean.is_empty() || !clean.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "Line {line_no}: #velda.{label}(...) requires a pure positive integer in bytes (e.g. 65536), got '{raw}'"
        ));
    }
    let val: u32 = clean
        .parse()
        .map_err(|_| format!("Line {line_no}: #velda.{label} byte size '{raw}' overflows u32"))?;
    if val == 0 || val > max {
        return Err(format!(
            "Line {line_no}: #velda.{label}({val}) out of bounds (1..={max} bytes)"
        ));
    }
    Ok(val)
}

pub fn check_static_source_guard(language: &str, source: &str) -> Result<(), String> {
    if source.len() > 512 * 1024 {
        return Err("Source code exceeds 512 KiB limit".into());
    }

    let forbidden: &[(&str, &str)] = match language {
        "rust" => &[
            ("include_bytes!", "compile-time filesystem read"),
            ("include_str!", "compile-time filesystem read"),
            ("include!", "compile-time filesystem include"),
            ("env!", "compile-time host env read"),
            ("option_env!", "compile-time host env read"),
            ("#[path", "arbitrary module path inclusion"),
            ("std::fs", "filesystem access"),
            ("std::net", "network socket access"),
            ("std::process", "process execution"),
            ("std::env", "host environment access"),
        ],
        "c" => &[
            ("#include \"/", "absolute filesystem include"),
            ("#include </", "absolute filesystem include"),
            ("#include \"..", "parent traversal include"),
            ("#include <..", "parent traversal include"),
            ("#embed", "compile-time binary file embed"),
            ("sys/socket.h", "socket header"),
            ("fcntl.h", "file descriptor header"),
        ],
        "tinygo" | "go" => &[
            ("//go:embed", "compile-time filesystem embed"),
            ("//go:cgo", "cgo native escape"),
            ("\"os\"", "host OS package"),
            ("\"net\"", "network socket package"),
            ("\"syscall\"", "raw syscall package"),
        ],
        "zig" => &[
            ("@embedFile", "compile-time filesystem embed"),
            ("@cImport", "native C header import"),
            ("std.fs", "filesystem access"),
            ("std.net", "network socket access"),
        ],
        _ => &[],
    };

    for (line_idx, line) in source.lines().enumerate() {
        for &(needle, reason) in forbidden {
            if line.contains(needle) {
                return Err(format!(
                    "Security guard rejected line {}: forbidden token '{}' ({})",
                    line_idx + 1,
                    needle,
                    reason
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_directives_strict() {
        let src = "// #velda.header.clone_mut(16384)\n// #velda.body.clone(65536)\nfn handle() {}";
        let m = parse_mandatory_directives(src).unwrap();
        assert_eq!(m.header_mode, HeaderMode::CloneMut);
        assert_eq!(m.header_max_bytes, 16384);
        assert_eq!(m.body_mode, BodyMode::Clone);
        assert_eq!(m.body_max_bytes, 65536);

        assert!(parse_mandatory_directives("// #velda.header.ref()\nfn handle() {}").is_err());
        assert!(
            parse_mandatory_directives("// #velda.header.clone(64KB)\n// #velda.body.none()")
                .is_err()
        );
        assert!(
            parse_mandatory_directives(
                "// #velda.phase(pre_route)\n// #velda.header.none()\n// #velda.body.none()"
            )
            .is_err()
        );
    }

    #[test]
    fn source_guard_blocks_host_reads() {
        assert!(
            check_static_source_guard("rust", r#"let s = include_str!("/etc/passwd");"#).is_err()
        );
        assert!(check_static_source_guard("c", r#"#include "/etc/passwd""#).is_err());
        assert!(
            check_static_source_guard(
                "rust",
                "fn handle(ctx: &mut Context) -> Action { Action::Continue }"
            )
            .is_ok()
        );
    }
}
