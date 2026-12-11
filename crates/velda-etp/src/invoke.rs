use std::time::Duration;

use crate::connect::EtpStream;
use crate::registry::{EtpBackend, EtpInstance};

const VERB_GET: u16 = 1;
const VERB_SET: u16 = 2;
const VERB_DEL: u16 = 3;
const VERB_INCR: u16 = 4;
const VERB_EXPIRE: u16 = 5;
const VERB_HGET: u16 = 6;
const VERB_HSET: u16 = 7;

const VERB_QUERY: u16 = 10;
const VERB_EXEC: u16 = 11;

const VERB_PUBLISH: u16 = 31;

const VERB_INVOKE: u16 = 40;
const VERB_HTTP_GET: u16 = 41;
const VERB_HTTP_POST: u16 = 42;
const VERB_HTTP_PUT: u16 = 43;
const VERB_HTTP_DELETE: u16 = 44;
const VERB_HTTP_PATCH: u16 = 45;

const VERB_RAW: u16 = 255;

pub const INVOKE_STATUS_OK: u16 = 0;
pub const INVOKE_STATUS_NOT_FOUND: u16 = 1;
pub const INVOKE_STATUS_INVALID_REQUEST: u16 = 2;
pub const INVOKE_STATUS_TIMEOUT: u16 = 4;
pub const INVOKE_STATUS_BACKEND_ERROR: u16 = 5;
pub const INVOKE_STATUS_UNAVAILABLE: u16 = 6;

const MAX_RESPONSE_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;

pub struct EtpInvokeReq<'a> {
    pub verb: u16,
    pub flags: u16,
    pub target: &'a [u8],
    pub meta: &'a [(&'a [u8], &'a [u8])],
    pub body: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtpInvokeResp {
    pub status: u16,
    pub flags: u16,
    pub meta: Vec<(Vec<u8>, Vec<u8>)>,
    pub body: Vec<u8>,
}

impl EtpInvokeResp {
    #[inline]
    pub fn ok(body: Vec<u8>) -> Self {
        Self {
            status: INVOKE_STATUS_OK,
            flags: 0,
            meta: Vec::new(),
            body,
        }
    }

    #[inline]
    pub fn err(status: u16, msg: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            flags: 0,
            meta: Vec::new(),
            body: msg.into(),
        }
    }
}

fn find_meta<'a>(meta: &'a [(&'a [u8], &'a [u8])], key: &[u8]) -> Option<&'a [u8]> {
    meta.iter()
        .find(|&&(k, _)| k.eq_ignore_ascii_case(key))
        .map(|&(_, v)| v)
}

impl EtpInstance {
    pub async fn invoke(&self, req: &EtpInvokeReq<'_>) -> EtpInvokeResp {
        let timeout = Duration::from_millis(self.config.pool.connect_timeout_ms.max(5_000));
        match tokio::time::timeout(timeout, self.invoke_inner(req)).await {
            Ok(resp) => resp,
            Err(_) => EtpInvokeResp::err(INVOKE_STATUS_TIMEOUT, b"etp call timed out".to_vec()),
        }
    }

    async fn invoke_inner(&self, req: &EtpInvokeReq<'_>) -> EtpInvokeResp {
        match &self.backend {
            EtpBackend::Redis(p) => match p.acquire().await {
                Ok(mut lease) => {
                    let (resp, broken) = exec_resp2(&mut lease, req).await;
                    if broken {
                        lease.recreate_in_background();
                    }
                    resp
                }
                Err(e) => EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes()),
            },
            EtpBackend::Valkey(p) => match p.acquire().await {
                Ok(mut lease) => {
                    let (resp, broken) = exec_resp2(&mut lease, req).await;
                    if broken {
                        lease.recreate_in_background();
                    }
                    resp
                }
                Err(e) => EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes()),
            },
            EtpBackend::Dragonfly(p) => match p.acquire().await {
                Ok(mut lease) => {
                    let (resp, broken) = exec_resp2(&mut lease, req).await;
                    if broken {
                        lease.recreate_in_background();
                    }
                    resp
                }
                Err(e) => EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes()),
            },
            EtpBackend::AwsElastiCache(p) => match p.acquire().await {
                Ok(mut lease) => {
                    let (resp, broken) = exec_resp2(&mut lease, req).await;
                    if broken {
                        lease.recreate_in_background();
                    }
                    resp
                }
                Err(e) => EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes()),
            },
            EtpBackend::GcpMemorystore(p) => match p.acquire().await {
                Ok(mut lease) => {
                    let (resp, broken) = exec_resp2(&mut lease, req).await;
                    if broken {
                        lease.recreate_in_background();
                    }
                    resp
                }
                Err(e) => EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes()),
            },
            EtpBackend::Memcached(p) => match p.acquire().await {
                Ok(mut lease) => {
                    let (resp, broken) =
                        exec_memcached(&mut lease, p.config.key_prefix.as_deref(), req).await;
                    if broken {
                        lease.recreate_in_background();
                    }
                    resp
                }
                Err(e) => EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes()),
            },
            EtpBackend::Postgres(p) => match p.acquire().await {
                Ok(mut lease) => {
                    let (resp, broken) = exec_postgres(&mut lease, req).await;
                    if broken {
                        lease.recreate_in_background();
                    }
                    resp
                }
                Err(e) => EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes()),
            },
            EtpBackend::ClickHouse(p) => match p.acquire().await {
                Ok(mut lease) => {
                    let mut extra: Vec<(String, String)> = Vec::new();
                    if let Some(ref u) = p.config.user {
                        extra.push(("X-ClickHouse-User".into(), u.clone()));
                    }
                    if let Some(ref pw) = p.config.password {
                        extra.push(("X-ClickHouse-Key".into(), pw.clone()));
                    }
                    extra.push(("X-ClickHouse-Database".into(), p.config.database.clone()));
                    let path = if p.config.base_path.is_empty() {
                        "/"
                    } else {
                        &p.config.base_path
                    };
                    let body = if !req.body.is_empty() {
                        req.body
                    } else {
                        req.target
                    };
                    let (resp, broken) = exec_http1(
                        &mut lease,
                        "POST",
                        &p.config.host_header,
                        path,
                        &extra,
                        req.meta,
                        body,
                    )
                    .await;
                    if broken {
                        lease.recreate_in_background();
                    }
                    resp
                }
                Err(e) => EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes()),
            },
            EtpBackend::Nats(p) => match p.acquire().await {
                Ok(mut lease) => {
                    let (resp, broken) = exec_nats(&mut lease, req).await;
                    if broken {
                        lease.recreate_in_background();
                    }
                    resp
                }
                Err(e) => EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes()),
            },
            EtpBackend::HttpFaas(p) => match p.acquire().await {
                Ok(mut lease) => {
                    let mut extra = p.config.custom_headers.clone();
                    if let Some(ref tok) = p.config.bearer_token {
                        extra.push(("Authorization".into(), format!("Bearer {tok}")));
                    }
                    if let Some(ref key) = p.config.api_key {
                        extra.push((p.config.api_key_header.clone(), key.clone()));
                    }
                    let method = http_method_for_verb(req.verb);
                    let path = build_http_path(
                        &p.config.base_path,
                        p.config.default_function.as_deref(),
                        req.target,
                    );
                    let (resp, broken) = exec_http1(
                        &mut lease,
                        method,
                        &p.config.host_header,
                        &path,
                        &extra,
                        req.meta,
                        req.body,
                    )
                    .await;
                    if broken {
                        lease.recreate_in_background();
                    }
                    resp
                }
                Err(e) => EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes()),
            },
            EtpBackend::Vault(p) => {
                let token = match p.resolve_token().await {
                    Ok(t) => t,
                    Err(e) => {
                        return EtpInvokeResp::err(
                            INVOKE_STATUS_UNAVAILABLE,
                            e.to_string().into_bytes(),
                        );
                    }
                };
                match p.acquire().await {
                    Ok(mut lease) => {
                        let mut extra = Vec::new();
                        if let Some(t) = token {
                            extra.push(("X-Vault-Token".into(), t));
                        }
                        if let Some(ref ns) = p.config.namespace {
                            extra.push(("X-Vault-Namespace".into(), ns.clone()));
                        }
                        let method = http_method_for_verb(req.verb);
                        let path = build_http_path("", None, req.target);
                        let (resp, broken) = exec_http1(
                            &mut lease,
                            method,
                            &p.config.host_header,
                            &path,
                            &extra,
                            req.meta,
                            req.body,
                        )
                        .await;
                        if broken {
                            lease.recreate_in_background();
                        }
                        resp
                    }
                    Err(e) => {
                        EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, e.to_string().into_bytes())
                    }
                }
            }
            _ => EtpInvokeResp::err(
                INVOKE_STATUS_INVALID_REQUEST,
                format!("invoke not yet implemented for ETP kind '{}'", self.kind).into_bytes(),
            ),
        }
    }
}

fn http_method_for_verb(verb: u16) -> &'static str {
    match verb {
        VERB_HTTP_GET | VERB_GET => "GET",
        VERB_HTTP_PUT | VERB_SET => "PUT",
        VERB_HTTP_DELETE | VERB_DEL => "DELETE",
        VERB_HTTP_PATCH => "PATCH",
        VERB_INVOKE | VERB_HTTP_POST => "POST",
        _ => "POST",
    }
}

fn build_http_path(base_path: &str, default_fn: Option<&str>, target: &[u8]) -> String {
    let raw = std::str::from_utf8(target).unwrap_or("").trim();
    let suffix = if !raw.is_empty() {
        raw
    } else {
        default_fn.unwrap_or_default()
    };
    let base = base_path.trim_end_matches('/');
    if suffix.is_empty() {
        if base.is_empty() {
            "/".to_string()
        } else {
            base.to_string()
        }
    } else if suffix.starts_with('/') {
        format!("{base}{suffix}")
    } else {
        format!("{base}/{suffix}")
    }
}

fn write_resp_array(out: &mut Vec<u8>, parts: &[&[u8]]) {
    out.extend_from_slice(format!("*{}\r\n", parts.len()).as_bytes());
    for p in parts {
        out.extend_from_slice(format!("${}\r\n", p.len()).as_bytes());
        out.extend_from_slice(p);
        out.extend_from_slice(b"\r\n");
    }
}

async fn read_crlf_line(
    stream: &mut EtpStream,
    buf: &mut Vec<u8>,
) -> Result<Vec<u8>, &'static str> {
    let mut tmp = [0u8; 256];
    loop {
        if let Some(pos) = buf.windows(2).position(|w| w == b"\r\n") {
            let line = buf[..pos].to_vec();
            buf.drain(..pos + 2);
            return Ok(line);
        }
        if buf.len() > MAX_RESPONSE_BODY_BYTES {
            return Err("resp line too large");
        }
        let n = stream.read(&mut tmp).await.map_err(|_| "io read error")?;
        if n == 0 {
            return Err("unexpected eof");
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

async fn read_exact_from_buf(
    stream: &mut EtpStream,
    buf: &mut Vec<u8>,
    n: usize,
) -> Result<Vec<u8>, &'static str> {
    if n > MAX_RESPONSE_BODY_BYTES {
        return Err("response exceeds max size");
    }
    let mut tmp = [0u8; 4096];
    while buf.len() < n {
        let got = stream.read(&mut tmp).await.map_err(|_| "io read error")?;
        if got == 0 {
            return Err("unexpected eof");
        }
        buf.extend_from_slice(&tmp[..got]);
    }
    let out = buf[..n].to_vec();
    buf.drain(..n);
    Ok(out)
}

async fn exec_resp2(stream: &mut EtpStream, req: &EtpInvokeReq<'_>) -> (EtpInvokeResp, bool) {
    let mut wire = Vec::with_capacity(128 + req.target.len() + req.body.len());
    match req.verb {
        VERB_GET => write_resp_array(&mut wire, &[b"GET", req.target]),
        VERB_SET => {
            if let Some(ttl) = find_meta(req.meta, b"ttl").or_else(|| find_meta(req.meta, b"ex")) {
                write_resp_array(&mut wire, &[b"SET", req.target, req.body, b"EX", ttl]);
            } else {
                write_resp_array(&mut wire, &[b"SET", req.target, req.body]);
            }
        }
        VERB_DEL => write_resp_array(&mut wire, &[b"DEL", req.target]),
        VERB_INCR => {
            if req.body.is_empty() {
                write_resp_array(&mut wire, &[b"INCR", req.target]);
            } else {
                write_resp_array(&mut wire, &[b"INCRBY", req.target, req.body]);
            }
        }
        VERB_EXPIRE => write_resp_array(&mut wire, &[b"EXPIRE", req.target, req.body]),
        VERB_HGET => {
            let field = find_meta(req.meta, b"field").unwrap_or(req.body);
            write_resp_array(&mut wire, &[b"HGET", req.target, field]);
        }
        VERB_HSET => {
            let Some(field) = find_meta(req.meta, b"field") else {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_INVALID_REQUEST, b"missing meta 'field'"),
                    false,
                );
            };
            write_resp_array(&mut wire, &[b"HSET", req.target, field, req.body]);
        }
        VERB_RAW => {
            let mut parts: Vec<&[u8]> = Vec::with_capacity(2 + req.meta.len());
            if !req.target.is_empty() {
                parts.push(req.target);
            }
            for &(_, v) in req.meta {
                parts.push(v);
            }
            if !req.body.is_empty() {
                parts.push(req.body);
            }
            if parts.is_empty() {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_INVALID_REQUEST, b"empty raw command"),
                    false,
                );
            }
            write_resp_array(&mut wire, &parts);
        }
        _ => {
            return (
                EtpInvokeResp::err(INVOKE_STATUS_INVALID_REQUEST, b"unsupported redis verb"),
                false,
            );
        }
    }

    if stream.write_all(&wire).await.is_err() || stream.flush().await.is_err() {
        return (
            EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, b"redis write failed"),
            true,
        );
    }

    let mut rbuf = Vec::with_capacity(256);
    let line = match read_crlf_line(stream, &mut rbuf).await {
        Ok(l) if !l.is_empty() => l,
        _ => {
            return (
                EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"redis read failed"),
                true,
            );
        }
    };
    match line[0] {
        b'+' | b':' => (EtpInvokeResp::ok(line[1..].to_vec()), false),
        b'-' => (
            EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, line[1..].to_vec()),
            false,
        ),
        b'$' => {
            let len: isize = std::str::from_utf8(&line[1..])
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(-2);
            if len == -1 {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_NOT_FOUND, Vec::new()),
                    false,
                );
            }
            if len < 0 {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"invalid bulk length"),
                    true,
                );
            }
            match read_exact_from_buf(stream, &mut rbuf, len as usize + 2).await {
                Ok(mut payload) => {
                    payload.truncate(len as usize);
                    (EtpInvokeResp::ok(payload), false)
                }
                Err(e) => (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, e.as_bytes()),
                    true,
                ),
            }
        }
        _ => (
            EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"unsupported resp2 reply type"),
            true,
        ),
    }
}

async fn exec_memcached(
    stream: &mut EtpStream,
    prefix: Option<&str>,
    req: &EtpInvokeReq<'_>,
) -> (EtpInvokeResp, bool) {
    let key_raw = std::str::from_utf8(req.target).unwrap_or("");
    if key_raw.is_empty() || key_raw.bytes().any(|b| b <= b' ') {
        return (
            EtpInvokeResp::err(INVOKE_STATUS_INVALID_REQUEST, b"invalid memcached key"),
            false,
        );
    }
    let key = match prefix {
        Some(p) => format!("{p}{key_raw}"),
        None => key_raw.to_string(),
    };

    let mut wire = Vec::with_capacity(64 + key.len() + req.body.len());
    match req.verb {
        VERB_GET => {
            wire.extend_from_slice(format!("get {key}\r\n").as_bytes());
            if stream.write_all(&wire).await.is_err() || stream.flush().await.is_err() {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, b"memcached write failed"),
                    true,
                );
            }
            let mut rbuf = Vec::with_capacity(256);
            let Ok(line) = read_crlf_line(stream, &mut rbuf).await else {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"memcached read failed"),
                    true,
                );
            };
            if line == b"END" {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_NOT_FOUND, Vec::new()),
                    false,
                );
            }
            let Ok(s) = std::str::from_utf8(&line) else {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"bad memcached header"),
                    true,
                );
            };
            let Some(byte_len) = s
                .split_whitespace()
                .nth(3)
                .and_then(|v| v.parse::<usize>().ok())
            else {
                return (EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, line), true);
            };
            let Ok(mut payload) = read_exact_from_buf(stream, &mut rbuf, byte_len + 2).await else {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"truncated value"),
                    true,
                );
            };
            payload.truncate(byte_len);
            if read_crlf_line(stream, &mut rbuf).await.is_err() {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"missing END"),
                    true,
                );
            }
            (EtpInvokeResp::ok(payload), false)
        }
        VERB_SET => {
            let ttl = find_meta(req.meta, b"ttl")
                .and_then(|v| std::str::from_utf8(v).ok())
                .unwrap_or("0");
            wire.extend_from_slice(format!("set {key} 0 {ttl} {}\r\n", req.body.len()).as_bytes());
            wire.extend_from_slice(req.body);
            wire.extend_from_slice(b"\r\n");
            if stream.write_all(&wire).await.is_err() || stream.flush().await.is_err() {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, b"memcached write failed"),
                    true,
                );
            }
            let mut rbuf = Vec::with_capacity(64);
            match read_crlf_line(stream, &mut rbuf).await {
                Ok(l) if l == b"STORED" => (EtpInvokeResp::ok(b"STORED".to_vec()), false),
                Ok(l) => (EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, l), false),
                Err(e) => (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, e.as_bytes()),
                    true,
                ),
            }
        }
        VERB_DEL => {
            wire.extend_from_slice(format!("delete {key}\r\n").as_bytes());
            if stream.write_all(&wire).await.is_err() || stream.flush().await.is_err() {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, b"memcached write failed"),
                    true,
                );
            }
            let mut rbuf = Vec::with_capacity(64);
            match read_crlf_line(stream, &mut rbuf).await {
                Ok(l) if l == b"DELETED" => (EtpInvokeResp::ok(b"DELETED".to_vec()), false),
                Ok(l) if l == b"NOT_FOUND" => (
                    EtpInvokeResp::err(INVOKE_STATUS_NOT_FOUND, Vec::new()),
                    false,
                ),
                Ok(l) => (EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, l), false),
                Err(e) => (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, e.as_bytes()),
                    true,
                ),
            }
        }
        _ => (
            EtpInvokeResp::err(INVOKE_STATUS_INVALID_REQUEST, b"unsupported memcached verb"),
            false,
        ),
    }
}

async fn exec_nats(stream: &mut EtpStream, req: &EtpInvokeReq<'_>) -> (EtpInvokeResp, bool) {
    if req.verb != VERB_PUBLISH {
        return (
            EtpInvokeResp::err(INVOKE_STATUS_INVALID_REQUEST, b"unsupported nats verb"),
            false,
        );
    }
    let subj = std::str::from_utf8(req.target).unwrap_or("");
    if subj.is_empty() || subj.bytes().any(|b| b <= b' ') {
        return (
            EtpInvokeResp::err(INVOKE_STATUS_INVALID_REQUEST, b"invalid nats subject"),
            false,
        );
    }
    let mut wire = Vec::with_capacity(32 + subj.len() + req.body.len());
    wire.extend_from_slice(format!("PUB {subj} {}\r\n", req.body.len()).as_bytes());
    wire.extend_from_slice(req.body);
    wire.extend_from_slice(b"\r\n");
    if stream.write_all(&wire).await.is_err() || stream.flush().await.is_err() {
        return (
            EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, b"nats publish failed"),
            true,
        );
    }
    (EtpInvokeResp::ok(Vec::new()), false)
}

async fn exec_postgres(stream: &mut EtpStream, req: &EtpInvokeReq<'_>) -> (EtpInvokeResp, bool) {
    if req.verb != VERB_QUERY && req.verb != VERB_EXEC {
        return (
            EtpInvokeResp::err(INVOKE_STATUS_INVALID_REQUEST, b"unsupported postgres verb"),
            false,
        );
    }
    let sql = req.target;
    if sql.is_empty() || sql.contains(&0) {
        return (
            EtpInvokeResp::err(INVOKE_STATUS_INVALID_REQUEST, b"invalid sql statement"),
            false,
        );
    }

    let params: Vec<&[u8]> = req
        .meta
        .iter()
        .filter(|&&(k, _)| k == b"p" || k.starts_with(b"p"))
        .map(|&(_, v)| v)
        .collect();

    let mut wire = Vec::with_capacity(sql.len() + 64);
    if params.is_empty() {
        // Simple Query ('Q')
        let msg_len = (4 + sql.len() + 1) as u32;
        wire.push(b'Q');
        wire.extend_from_slice(&msg_len.to_be_bytes());
        wire.extend_from_slice(sql);
        wire.push(0);
    } else {
        // Extended Query: Parse ('P') + Bind ('B') + Describe Portal ('D') + Execute ('E') + Sync ('S')
        let parse_len = (4 + 1 + sql.len() + 1 + 2) as u32;
        wire.push(b'P');
        wire.extend_from_slice(&parse_len.to_be_bytes());
        wire.push(0); // unnamed statement
        wire.extend_from_slice(sql);
        wire.push(0);
        wire.extend_from_slice(&0u16.to_be_bytes()); // let PG infer param OIDs

        let mut bind_body = Vec::with_capacity(64);
        bind_body.push(0); // unnamed portal
        bind_body.push(0); // unnamed statement
        bind_body.extend_from_slice(&0u16.to_be_bytes()); // all text param formats
        bind_body.extend_from_slice(&(params.len() as u16).to_be_bytes());
        for p in &params {
            bind_body.extend_from_slice(&(p.len() as i32).to_be_bytes());
            bind_body.extend_from_slice(p);
        }
        bind_body.extend_from_slice(&0u16.to_be_bytes()); // all text result formats
        wire.push(b'B');
        wire.extend_from_slice(&((4 + bind_body.len()) as u32).to_be_bytes());
        wire.extend_from_slice(&bind_body);

        wire.push(b'D');
        wire.extend_from_slice(&6u32.to_be_bytes());
        wire.push(b'P');
        wire.push(0);

        wire.push(b'E');
        wire.extend_from_slice(&9u32.to_be_bytes());
        wire.push(0);
        wire.extend_from_slice(&0u32.to_be_bytes()); // unlimited rows

        wire.push(b'S');
        wire.extend_from_slice(&4u32.to_be_bytes());
    }

    if stream.write_all(&wire).await.is_err() || stream.flush().await.is_err() {
        return (
            EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, b"postgres write failed"),
            true,
        );
    }

    let mut cols: Vec<String> = Vec::new();
    let mut rows: Vec<serde_json::Value> = Vec::new();
    let mut cmd_tag = String::new();
    let mut pg_error: Option<String> = None;

    loop {
        let mut hdr = [0u8; 5];
        if stream.read_exact(&mut hdr).await.is_err() {
            return (
                EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"postgres read failed"),
                true,
            );
        }
        let tag = hdr[0];
        let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        if len < 4 || len - 4 > MAX_RESPONSE_BODY_BYTES {
            return (
                EtpInvokeResp::err(
                    INVOKE_STATUS_BACKEND_ERROR,
                    b"invalid postgres frame length",
                ),
                true,
            );
        }
        let mut payload = vec![0u8; len - 4];
        if stream.read_exact(&mut payload).await.is_err() {
            return (
                EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"postgres payload truncated"),
                true,
            );
        }

        match tag {
            b'T' => {
                // RowDescription
                cols.clear();
                if payload.len() >= 2 {
                    let n = u16::from_be_bytes([payload[0], payload[1]]) as usize;
                    let mut cur = 2;
                    for _ in 0..n {
                        if let Some(nul) = payload[cur..].iter().position(|&b| b == 0) {
                            let name =
                                String::from_utf8_lossy(&payload[cur..cur + nul]).into_owned();
                            cols.push(name);
                            cur += nul + 1 + 18;
                            if cur > payload.len() {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                }
            }
            b'D' => {
                // DataRow
                if payload.len() >= 2 {
                    let n = u16::from_be_bytes([payload[0], payload[1]]) as usize;
                    let mut cur = 2;
                    let mut obj = serde_json::Map::with_capacity(n);
                    for idx in 0..n {
                        if cur + 4 > payload.len() {
                            break;
                        }
                        let vlen = i32::from_be_bytes([
                            payload[cur],
                            payload[cur + 1],
                            payload[cur + 2],
                            payload[cur + 3],
                        ]);
                        cur += 4;
                        let key = cols
                            .get(idx)
                            .cloned()
                            .unwrap_or_else(|| format!("col{idx}"));
                        if vlen < 0 {
                            obj.insert(key, serde_json::Value::Null);
                        } else {
                            let end = cur + vlen as usize;
                            if end > payload.len() {
                                break;
                            }
                            let val = String::from_utf8_lossy(&payload[cur..end]).into_owned();
                            obj.insert(key, serde_json::Value::String(val));
                            cur = end;
                        }
                    }
                    rows.push(serde_json::Value::Object(obj));
                }
            }
            b'C' => {
                let end = payload
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(payload.len());
                cmd_tag = String::from_utf8_lossy(&payload[..end]).into_owned();
            }
            b'E' => {
                let mut cur = 0;
                let mut msg = String::new();
                while cur < payload.len() && payload[cur] != 0 {
                    let field_type = payload[cur];
                    cur += 1;
                    let end = payload[cur..]
                        .iter()
                        .position(|&b| b == 0)
                        .map(|p| cur + p)
                        .unwrap_or(payload.len());
                    if field_type == b'M' {
                        msg = String::from_utf8_lossy(&payload[cur..end]).into_owned();
                    }
                    cur = (end + 1).min(payload.len());
                }
                pg_error = Some(if msg.is_empty() {
                    "postgres error".to_string()
                } else {
                    msg
                });
            }
            b'Z' => {
                // ReadyForQuery — connection is clean and reusable!
                break;
            }
            _ => {}
        }
    }

    if let Some(err) = pg_error {
        return (
            EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, err.into_bytes()),
            false,
        );
    }

    let body = serde_json::to_vec(&rows).unwrap_or_else(|_| b"[]".to_vec());
    let mut meta = Vec::with_capacity(2);
    meta.push((b"rows".to_vec(), rows.len().to_string().into_bytes()));
    if !cmd_tag.is_empty() {
        meta.push((b"tag".to_vec(), cmd_tag.into_bytes()));
    }
    (
        EtpInvokeResp {
            status: INVOKE_STATUS_OK,
            flags: 0,
            meta,
            body,
        },
        false,
    )
}

async fn exec_http1(
    stream: &mut EtpStream,
    method: &str,
    host_header: &str,
    path: &str,
    etp_headers: &[(String, String)],
    req_meta: &[(&[u8], &[u8])],
    body: &[u8],
) -> (EtpInvokeResp, bool) {
    let mut wire = Vec::with_capacity(256 + body.len());
    wire.extend_from_slice(format!("{method} {path} HTTP/1.1\r\n").as_bytes());
    wire.extend_from_slice(format!("Host: {host_header}\r\n").as_bytes());
    wire.extend_from_slice(b"Connection: keep-alive\r\n");
    wire.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());

    let mut has_content_type = false;
    for (k, v) in etp_headers {
        if k.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        wire.extend_from_slice(k.as_bytes());
        wire.extend_from_slice(b": ");
        wire.extend_from_slice(v.as_bytes());
        wire.extend_from_slice(b"\r\n");
    }
    for &(k, v) in req_meta {
        if k.eq_ignore_ascii_case(b"host")
            || k.eq_ignore_ascii_case(b"content-length")
            || k.eq_ignore_ascii_case(b"connection")
            || k.eq_ignore_ascii_case(b"transfer-encoding")
        {
            continue;
        }
        if k.eq_ignore_ascii_case(b"content-type") {
            has_content_type = true;
        }
        wire.extend_from_slice(k);
        wire.extend_from_slice(b": ");
        wire.extend_from_slice(v);
        wire.extend_from_slice(b"\r\n");
    }
    if !has_content_type && !body.is_empty() {
        wire.extend_from_slice(b"Content-Type: application/json\r\n");
    }
    wire.extend_from_slice(b"\r\n");
    wire.extend_from_slice(body);

    if stream.write_all(&wire).await.is_err() || stream.flush().await.is_err() {
        return (
            EtpInvokeResp::err(INVOKE_STATUS_UNAVAILABLE, b"http write failed"),
            true,
        );
    }

    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > MAX_HTTP_HEADER_BYTES {
            return (
                EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"http headers too large"),
                true,
            );
        }
        let Ok(n) = stream.read(&mut tmp).await else {
            return (
                EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"http read failed"),
                true,
            );
        };
        if n == 0 {
            return (
                EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"http eof before headers"),
                true,
            );
        }
        buf.extend_from_slice(&tmp[..n]);
    };

    let head_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head_str.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(502);

    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    let mut conn_close = false;
    let mut resp_meta: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let k_trim = k.trim();
            let v_trim = v.trim();
            if k_trim.eq_ignore_ascii_case("content-length") {
                content_length = v_trim.parse().ok();
            } else if k_trim.eq_ignore_ascii_case("transfer-encoding")
                && v_trim.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            } else if k_trim.eq_ignore_ascii_case("connection")
                && v_trim.eq_ignore_ascii_case("close")
            {
                conn_close = true;
            }
            if resp_meta.len() < 32 {
                resp_meta.push((
                    k_trim.to_ascii_lowercase().into_bytes(),
                    v_trim.as_bytes().to_vec(),
                ));
            }
        }
    }

    buf.drain(..header_end + 4);
    let resp_body = if chunked {
        let mut out = Vec::new();
        loop {
            let Ok(sz_line) = read_crlf_line(stream, &mut buf).await else {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"invalid chunked body"),
                    true,
                );
            };
            let sz_str = std::str::from_utf8(&sz_line)
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap_or("")
                .trim();
            let Ok(chunk_len) = usize::from_str_radix(sz_str, 16) else {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"invalid chunk length"),
                    true,
                );
            };
            if chunk_len == 0 {
                let _ = read_crlf_line(stream, &mut buf).await;
                break;
            }
            if out.len().saturating_add(chunk_len) > MAX_RESPONSE_BODY_BYTES {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"http body too large"),
                    true,
                );
            }
            let Ok(mut chunk) = read_exact_from_buf(stream, &mut buf, chunk_len + 2).await else {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"truncated chunk"),
                    true,
                );
            };
            chunk.truncate(chunk_len);
            out.extend_from_slice(&chunk);
        }
        out
    } else if let Some(cl) = content_length {
        match read_exact_from_buf(stream, &mut buf, cl).await {
            Ok(b) => b,
            Err(e) => {
                return (
                    EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, e.as_bytes()),
                    true,
                );
            }
        }
    } else {
        conn_close = true;
        loop {
            match stream.read(&mut tmp).await {
                Ok(0) => break,
                Ok(n) => {
                    if buf.len() + n > MAX_RESPONSE_BODY_BYTES {
                        return (
                            EtpInvokeResp::err(INVOKE_STATUS_BACKEND_ERROR, b"http body too large"),
                            true,
                        );
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                Err(_) => break,
            }
        }
        buf
    };

    (
        EtpInvokeResp {
            status,
            flags: 0,
            meta: resp_meta,
            body: resp_body,
        },
        conn_close,
    )
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::config::{EtpEntryConfig, EtpKind};
    use crate::registry::build_instance;

    #[test]
    fn etp_kind_abi_bijection() {
        for code in 1..=44u16 {
            let k = EtpKind::from_abi_code(code).expect("valid abi code");
            assert_eq!(k.abi_code(), code);
        }
        assert!(EtpKind::from_abi_code(0).is_none());
        assert!(EtpKind::from_abi_code(45).is_none());
    }

    #[tokio::test]
    async fn invoke_redis_and_http_faas() {
        // 1. Mock Redis RESP2 server
        let r_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let r_port = r_listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut sock, _) = r_listener.accept().await.unwrap();
            let mut buf = [0u8; 256];
            let _ = sock.read(&mut buf).await;
            let _ = sock.write_all(b"$5\r\nhello\r\n").await;
        });

        let r_cfg: EtpEntryConfig = serde_json::from_value(serde_json::json!({
            "id": "redis-test",
            "kind": "redis",
            "security": "plain",
            "settings": { "host": "127.0.0.1", "port": r_port }
        }))
        .unwrap();
        let r_inst = build_instance(&r_cfg).unwrap();
        let resp = r_inst
            .invoke(&EtpInvokeReq {
                verb: VERB_GET,
                flags: 0,
                target: b"k1",
                meta: &[],
                body: b"",
            })
            .await;
        assert_eq!(resp.status, INVOKE_STATUS_OK);
        assert_eq!(resp.body, b"hello");

        // 2. Mock HTTP FaaS server
        let h_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let h_port = h_listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut sock, _) = h_listener.accept().await.unwrap();
            let mut buf = [0u8; 512];
            let n = sock.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]);
            assert!(req_text.contains("POST /echo HTTP/1.1"));
            assert!(req_text.contains("X-Api-Key: secret-123"));
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n{\"ok\":42}")
                .await;
        });

        let h_cfg: EtpEntryConfig = serde_json::from_value(serde_json::json!({
            "id": "echo-faas",
            "kind": "http_faas",
            "security": "plain",
            "settings": {
                "host": "127.0.0.1",
                "port": h_port,
                "api_key": "secret-123"
            }
        }))
        .unwrap();
        let h_inst = build_instance(&h_cfg).unwrap();
        let resp = h_inst
            .invoke(&EtpInvokeReq {
                verb: VERB_HTTP_POST,
                flags: 0,
                target: b"/echo",
                meta: &[],
                body: b"hi",
            })
            .await;
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, b"{\"ok\":42}");
    }
}
