use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use flate2::read::GzDecoder;
use http::{Request, StatusCode, Uri, header};
use http_body_util::{BodyExt, Empty};
use hyper::client::conn::http1::{self, SendRequest};
use hyper_util::rt::TokioIo;
use rustls_pki_types::ServerName;
use serde::Deserialize;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use velda_tls::ClientTlsConfig;

use crate::SyncError;
use crate::domain::is_valid_domain;

pub const HEADER_CONFIG_HASH: &str = "x-velda-config-hash";
pub const HEADER_REVISION: &str = "x-velda-revision";
pub const HEADER_API_KEY: &str = "x-velda-api-key";
pub const HEADER_API_SECRET: &str = "x-velda-api-secret";
pub const DEFAULT_SYNC_PATH: &str = "/api/v1/sync/snapshot";
pub const MAX_DECOMPRESSED_PAYLOAD_SIZE: usize = 64 * 1024 * 1024;

pub fn encode_hex_sha256(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn decode_hex_sha256(hex: &str) -> Option<[u8; 32]> {
    let s = hex.trim();
    if s.len() != 64 {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = from_hex_nibble(bytes[i * 2])?;
        let lo = from_hex_nibble(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

#[inline]
fn from_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn decompress_payload(data: &[u8]) -> Result<Vec<u8>, io::Error> {
    if data.len() >= 4 && data[0] == 0x28 && data[1] == 0xb5 && data[2] == 0x2f && data[3] == 0xfd {
        let decoder = zstd::stream::read::Decoder::new(data)?;
        return read_bounded(decoder, data.len());
    }

    if data.len() >= 2 && data[0] == 0x1f && data[1] == 0x8b {
        let decoder = GzDecoder::new(data);
        return read_bounded(decoder, data.len());
    }

    if data.len() > MAX_DECOMPRESSED_PAYLOAD_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Payload exceeded safety cap of {} bytes",
                MAX_DECOMPRESSED_PAYLOAD_SIZE
            ),
        ));
    }

    Ok(data.to_vec())
}

fn read_bounded<R: Read>(reader: R, compressed_len: usize) -> Result<Vec<u8>, io::Error> {
    let initial_cap = (compressed_len.saturating_mul(4)).clamp(1024, MAX_DECOMPRESSED_PAYLOAD_SIZE);
    let mut out = Vec::with_capacity(initial_cap);
    let mut bounded = reader.take((MAX_DECOMPRESSED_PAYLOAD_SIZE + 1) as u64);
    bounded.read_to_end(&mut out)?;

    if out.len() > MAX_DECOMPRESSED_PAYLOAD_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Decompressed payload exceeded safety cap of {} bytes (potential zip bomb detected)",
                MAX_DECOMPRESSED_PAYLOAD_SIZE
            ),
        ));
    }

    Ok(out)
}

#[derive(Debug, Deserialize)]
struct SyncBundle {
    schema_version: u32,
    revision: u64,
    domains: HashMap<String, Box<RawValue>>,
}

#[derive(Debug, Clone)]
pub struct FetchedSnapshot {
    pub revision: u64,
    pub sha256: [u8; 32],
    pub sha256_hex: String,
    pub domains: HashMap<String, Vec<u8>>,
}

enum ClientTransport {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl AsyncRead for ClientTransport {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Self::Tls(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for ClientTransport {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Self::Tls(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_flush(cx),
            Self::Tls(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Self::Tls(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

struct ParsedTarget {
    is_https: bool,
    host: String,
    port: u16,
    path_and_query: String,
    host_header: String,
}

#[derive(Clone)]
pub struct ControlPlaneProvider {
    endpoint: String,
    timeout: Duration,
    api_key: Option<String>,
    api_secret: Option<String>,
    ca_cert_path: Option<PathBuf>,
    client_cert_path: Option<PathBuf>,
    client_key_path: Option<PathBuf>,
    insecure_skip_verify: bool,
    tls_cache: Arc<OnceLock<Arc<tokio_rustls::rustls::ClientConfig>>>,
    conn: Arc<Mutex<Option<SendRequest<Empty<Bytes>>>>>,
}

impl std::fmt::Debug for ControlPlaneProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlPlaneProvider")
            .field("endpoint", &self.endpoint)
            .field("timeout", &self.timeout)
            .field(
                "has_api_credentials",
                &(self.api_key.is_some() && self.api_secret.is_some()),
            )
            .field("ca_cert_path", &self.ca_cert_path)
            .field("client_cert_path", &self.client_cert_path)
            .field("client_key_path", &self.client_key_path)
            .finish()
    }
}

impl ControlPlaneProvider {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            timeout: Duration::from_secs(10),
            api_key: None,
            api_secret: None,
            ca_cert_path: None,
            client_cert_path: None,
            client_key_path: None,
            insecure_skip_verify: false,
            tls_cache: Arc::new(OnceLock::new()),
            conn: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_api_credentials(
        mut self,
        api_key: impl Into<String>,
        api_secret: impl Into<String>,
    ) -> Self {
        let key = api_key.into().trim().to_string();
        let secret = api_secret.into().trim().to_string();
        if !key.is_empty() && !secret.is_empty() {
            self.api_key = Some(key);
            self.api_secret = Some(secret);
        }
        self
    }

    pub fn with_tls(mut self, ca_cert_path: impl Into<PathBuf>) -> Self {
        self.ca_cert_path = Some(ca_cert_path.into());
        self
    }

    pub fn with_mtls(
        mut self,
        ca_cert_path: impl Into<PathBuf>,
        client_cert_path: impl Into<PathBuf>,
        client_key_path: impl Into<PathBuf>,
    ) -> Self {
        self.ca_cert_path = Some(ca_cert_path.into());
        self.client_cert_path = Some(client_cert_path.into());
        self.client_key_path = Some(client_key_path.into());
        self
    }

    pub fn with_insecure_skip_verify(mut self, insecure: bool) -> Self {
        self.insecure_skip_verify = insecure;
        self
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    fn resolve_tls_config(&self) -> Result<Arc<tokio_rustls::rustls::ClientConfig>, SyncError> {
        if let Some(cfg) = self.tls_cache.get() {
            return Ok(Arc::clone(cfg));
        }

        let ca_pem = match &self.ca_cert_path {
            Some(path) if !path.as_os_str().is_empty() => Some(fs::read_to_string(path)?),
            _ => None,
        };
        let client_cert_pem = match &self.client_cert_path {
            Some(path) if !path.as_os_str().is_empty() => Some(fs::read_to_string(path)?),
            _ => None,
        };
        let client_key_pem = match &self.client_key_path {
            Some(path) if !path.as_os_str().is_empty() => Some(fs::read_to_string(path)?),
            _ => None,
        };

        let cfg = ClientTlsConfig {
            alpn: vec!["http/1.1".to_string()],
            ca_pem,
            client_cert_pem,
            client_key_pem,
            insecure_skip_verify: self.insecure_skip_verify,
            ..Default::default()
        }
        .build()
        .map_err(|e| {
            SyncError::Manifest(format!("Failed to configure TLS for Control Plane: {e}"))
        })?;

        let _ = self.tls_cache.set(Arc::clone(&cfg));
        Ok(cfg)
    }

    fn parse_target(&self) -> Result<ParsedTarget, SyncError> {
        let uri: Uri = self.endpoint.parse().map_err(|e| {
            SyncError::Manifest(format!(
                "Invalid Control Plane endpoint URI '{}': {e}",
                self.endpoint
            ))
        })?;

        let is_https = match uri.scheme_str() {
            Some("https") => true,
            Some("http") => false,
            other => {
                return Err(SyncError::Manifest(format!(
                    "Unsupported Control Plane URI scheme '{other:?}' (expected http or https)"
                )));
            }
        };

        let host = uri
            .host()
            .ok_or_else(|| {
                SyncError::Manifest(format!(
                    "Control Plane endpoint '{}' is missing host",
                    self.endpoint
                ))
            })?
            .to_string();

        let default_port = if is_https { 443 } else { 80 };
        let port = uri.port_u16().unwrap_or(default_port);

        let path_and_query = match uri.path_and_query() {
            Some(pq) if pq.as_str() != "/" && !pq.as_str().is_empty() => pq.as_str().to_string(),
            _ => DEFAULT_SYNC_PATH.to_string(),
        };

        let host_header = if port == default_port {
            host.clone()
        } else {
            format!("{host}:{port}")
        };

        Ok(ParsedTarget {
            is_https,
            host,
            port,
            path_and_query,
            host_header,
        })
    }

    async fn open_sender(
        &self,
        target: &ParsedTarget,
    ) -> Result<SendRequest<Empty<Bytes>>, SyncError> {
        let addr = format!("{}:{}", target.host, target.port);
        let tcp = tokio::time::timeout(self.timeout, TcpStream::connect(&addr))
            .await
            .map_err(|_| {
                SyncError::Manifest(format!("Timed out connecting to Control Plane at '{addr}'"))
            })?
            .map_err(|e| {
                SyncError::Manifest(format!(
                    "Failed to connect to Control Plane at '{addr}': {e}"
                ))
            })?;
        let _ = tcp.set_nodelay(true);

        let transport = if target.is_https {
            let tls_cfg = self.resolve_tls_config()?;
            let server_name = ServerName::try_from(target.host.clone()).map_err(|e| {
                SyncError::Manifest(format!("Invalid TLS server name '{}': {e}", target.host))
            })?;
            let connector = TlsConnector::from(tls_cfg);
            let tls = tokio::time::timeout(self.timeout, connector.connect(server_name, tcp))
                .await
                .map_err(|_| SyncError::Manifest(format!("TLS handshake timed out for '{addr}'")))?
                .map_err(|e| {
                    SyncError::Manifest(format!("TLS handshake failed for '{addr}': {e}"))
                })?;
            ClientTransport::Tls(Box::new(tls))
        } else {
            ClientTransport::Plain(tcp)
        };

        let (sender, conn) = http1::handshake(TokioIo::new(transport))
            .await
            .map_err(|e| {
                SyncError::Manifest(format!("HTTP/1.1 handshake failed for '{addr}': {e}"))
            })?;

        tokio::spawn(async move {
            let _ = conn.await;
        });

        Ok(sender)
    }

    async fn send_get(
        &self,
        target: &ParsedTarget,
        current_revision: u64,
        current_hash: Option<&str>,
    ) -> Result<http::Response<hyper::body::Incoming>, SyncError> {
        let build_request = || -> Result<Request<Empty<Bytes>>, SyncError> {
            let mut builder = Request::builder()
                .method(http::Method::GET)
                .uri(&target.path_and_query)
                .header(header::HOST, &target.host_header)
                .header(header::ACCEPT, "application/json")
                .header(header::ACCEPT_ENCODING, "zstd, gzip")
                .header(HEADER_REVISION, current_revision.to_string());

            if let (Some(key), Some(secret)) = (&self.api_key, &self.api_secret) {
                builder = builder
                    .header(HEADER_API_KEY, key.as_str())
                    .header(HEADER_API_SECRET, secret.as_str());
            }

            if let Some(h) = current_hash
                && !h.is_empty()
            {
                builder = builder
                    .header(HEADER_CONFIG_HASH, h)
                    .header(header::IF_NONE_MATCH, format!("\"{h}\""));
            }

            builder.body(Empty::new()).map_err(|e| {
                SyncError::Manifest(format!("Failed to build Control Plane HTTP request: {e}"))
            })
        };

        let mut guard = self.conn.lock().await;
        if let Some(sender) = guard.as_mut()
            && sender.ready().await.is_ok()
        {
            let req = build_request()?;
            match tokio::time::timeout(self.timeout, sender.send_request(req)).await {
                Ok(Ok(resp)) => return Ok(resp),
                Ok(Err(_)) | Err(_) => {
                    *guard = None;
                }
            }
        } else {
            *guard = None;
        }

        let mut sender = self.open_sender(target).await?;
        let req = build_request()?;
        let resp = tokio::time::timeout(self.timeout, sender.send_request(req))
            .await
            .map_err(|_| {
                SyncError::Manifest(format!(
                    "Control Plane HTTP request timed out after {}ms",
                    self.timeout.as_millis()
                ))
            })?
            .map_err(|e| SyncError::Manifest(format!("Control Plane HTTP request failed: {e}")))?;
        *guard = Some(sender);
        Ok(resp)
    }

    pub async fn fetch_artifact(&self, sha256: &str) -> Result<Vec<u8>, SyncError> {
        let mut target = self.parse_target()?;
        let base_path = target.path_and_query.split('?').next().unwrap_or("");
        let artifact_path = if let Some(prefix) = base_path.strip_suffix("/snapshot") {
            format!("{prefix}/artifacts/{sha256}")
        } else {
            format!("/api/v1/sync/artifacts/{sha256}")
        };
        target.path_and_query = artifact_path;

        let mut builder = Request::builder()
            .method(http::Method::GET)
            .uri(&target.path_and_query)
            .header(header::HOST, &target.host_header)
            .header(header::ACCEPT, "application/zstd, application/wasm, */*")
            .header(header::ACCEPT_ENCODING, "zstd");

        if let (Some(key), Some(secret)) = (&self.api_key, &self.api_secret) {
            builder = builder
                .header(HEADER_API_KEY, key.as_str())
                .header(HEADER_API_SECRET, secret.as_str());
        }

        let req = builder.body(Empty::new()).map_err(|e| {
            SyncError::Manifest(format!("Failed to build artifact fetch request: {e}"))
        })?;

        let mut sender = self.open_sender(&target).await?;
        let resp = tokio::time::timeout(self.timeout, sender.send_request(req))
            .await
            .map_err(|_| {
                SyncError::Manifest(format!(
                    "Control Plane artifact fetch timed out for '{sha256}'"
                ))
            })?
            .map_err(|e| {
                SyncError::Manifest(format!(
                    "Control Plane artifact fetch failed for '{sha256}': {e}"
                ))
            })?;

        let status = resp.status();
        if status != StatusCode::OK {
            return Err(SyncError::Manifest(format!(
                "Control Plane artifact fetch '{sha256}' returned HTTP {status}"
            )));
        }

        let body_bytes = tokio::time::timeout(self.timeout, resp.into_body().collect())
            .await
            .map_err(|_| {
                SyncError::Manifest(format!("Timed out reading artifact body '{sha256}'"))
            })?
            .map_err(|e| {
                SyncError::Manifest(format!("Failed reading artifact body '{sha256}': {e}"))
            })?
            .to_bytes();

        decompress_payload(&body_bytes).map_err(|e| {
            SyncError::Manifest(format!("Failed decompressing artifact '{sha256}': {e}"))
        })
    }

    pub async fn fetch_snapshot(
        &self,
        current_revision: u64,
        current_hash: Option<&str>,
    ) -> Result<Option<FetchedSnapshot>, SyncError> {
        let target = self.parse_target()?;
        let resp = self
            .send_get(&target, current_revision, current_hash)
            .await?;

        let status = resp.status();
        if status == StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        if status != StatusCode::OK {
            return Err(SyncError::Manifest(format!(
                "Control Plane returned unexpected HTTP status {status}"
            )));
        }

        let header_hash = resp
            .headers()
            .get(HEADER_CONFIG_HASH)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_ascii_lowercase());

        let header_revision = resp
            .headers()
            .get(HEADER_REVISION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());

        let content_encoding = resp
            .headers()
            .get(header::CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_ascii_lowercase());

        if let Some(enc) = content_encoding.as_deref()
            && !matches!(enc, "" | "identity" | "gzip" | "zstd")
        {
            return Err(SyncError::Validation {
                domain: "manifest".into(),
                reason: format!("Unsupported Content-Encoding '{enc}' from Control Plane"),
            });
        }

        let raw_body = tokio::time::timeout(self.timeout, resp.into_body().collect())
            .await
            .map_err(|_| SyncError::Manifest("Timed out reading Control Plane body".into()))?
            .map_err(|e| {
                SyncError::Manifest(format!("Failed to read Control Plane response body: {e}"))
            })?
            .to_bytes();

        if raw_body.is_empty() {
            return Ok(None);
        }

        let expected_hex = header_hash.ok_or_else(|| SyncError::Validation {
            domain: "manifest".into(),
            reason: format!("Control Plane payload missing required '{HEADER_CONFIG_HASH}' header"),
        })?;
        let expected_sha =
            decode_hex_sha256(&expected_hex).ok_or_else(|| SyncError::Validation {
                domain: "manifest".into(),
                reason: format!("Invalid '{HEADER_CONFIG_HASH}' header (expected 64 hex chars)"),
            })?;

        let decompressed = decompress_payload(&raw_body).map_err(|e| SyncError::Validation {
            domain: "manifest".into(),
            reason: format!("Payload decompression failed: {e}"),
        })?;

        let actual_sha: [u8; 32] = Sha256::digest(&decompressed).into();
        if actual_sha != expected_sha {
            return Err(SyncError::Validation {
                domain: "manifest".into(),
                reason: "SHA-256 payload checksum mismatch against X-Velda-Config-Hash header"
                    .into(),
            });
        }

        if let Some(curr) = current_hash
            && curr.eq_ignore_ascii_case(&expected_hex)
        {
            return Ok(None);
        }

        let bundle: SyncBundle =
            serde_json::from_slice(&decompressed).map_err(|e| SyncError::InvalidJson {
                domain: "manifest".into(),
                reason: format!("Invalid Control Plane snapshot bundle: {e}"),
            })?;

        if bundle.schema_version != 1 {
            return Err(SyncError::Manifest(format!(
                "Unsupported bundle schema_version {}; expected 1",
                bundle.schema_version
            )));
        }

        if let Some(hdr_rev) = header_revision
            && hdr_rev != bundle.revision
        {
            return Err(SyncError::Validation {
                domain: "manifest".into(),
                reason: format!(
                    "Header X-Velda-Revision ({hdr_rev}) does not match bundle revision ({})",
                    bundle.revision
                ),
            });
        }

        let mut domains = HashMap::with_capacity(bundle.domains.len());
        for (name, raw) in bundle.domains {
            if !is_valid_domain(&name) {
                return Err(SyncError::Validation {
                    domain: name.clone(),
                    reason: format!("Unsupported domain '{name}' in Control Plane snapshot"),
                });
            }
            domains.insert(name, raw.get().as_bytes().to_vec());
        }

        Ok(Some(FetchedSnapshot {
            revision: bundle.revision,
            sha256: actual_sha,
            sha256_hex: expected_hex,
            domains,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use http_body_util::Full;
    use hyper::server::conn::http1 as server_http1;
    use hyper::service::service_fn;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    #[test]
    fn decompress_raw_gzip_zstd() {
        let raw = br#"{"schema_version":1,"revision":1,"domains":{}}"#;
        assert_eq!(decompress_payload(raw).unwrap(), raw);

        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(raw).unwrap();
        let gz_bytes = gz.finish().unwrap();
        assert_eq!(decompress_payload(&gz_bytes).unwrap(), raw);

        let zstd_bytes = zstd::stream::encode_all(&raw[..], 3).unwrap();
        assert_eq!(decompress_payload(&zstd_bytes).unwrap(), raw);
    }

    #[test]
    fn sha256_hex_roundtrip() {
        let digest: [u8; 32] = Sha256::digest(b"velda-sync").into();
        let hex = encode_hex_sha256(&digest);
        assert_eq!(hex.len(), 64);
        assert_eq!(decode_hex_sha256(&hex), Some(digest));
        assert_eq!(decode_hex_sha256("not-valid"), None);
    }

    #[tokio::test]
    async fn stateless_http_up_to_date_and_zstd_bundle() {
        let bundle = br#"{"schema_version":1,"revision":7,"domains":{"routes":{"schema_version":1,"routes":[]}}}"#;
        let digest: [u8; 32] = Sha256::digest(bundle).into();
        let expected_hash = encode_hex_sha256(&digest);
        let compressed = Bytes::from(zstd::stream::encode_all(&bundle[..], 3).unwrap());
        let calls = Arc::new(AtomicUsize::new(0));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let hash_srv = expected_hash.clone();
        let body_srv = compressed.clone();
        let calls_srv = Arc::clone(&calls);

        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let hash_c = hash_srv.clone();
                let body_c = body_srv.clone();
                let calls_c = Arc::clone(&calls_srv);
                tokio::spawn(async move {
                    let _ = server_http1::Builder::new()
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |req: Request<hyper::body::Incoming>| {
                                let hash_r = hash_c.clone();
                                let body_r = body_c.clone();
                                let calls_r = Arc::clone(&calls_c);
                                async move {
                                    calls_r.fetch_add(1, Ordering::Relaxed);
                                    let req_hash = req
                                        .headers()
                                        .get(HEADER_CONFIG_HASH)
                                        .and_then(|v| v.to_str().ok())
                                        .unwrap_or("");
                                    if req_hash == hash_r {
                                        return Ok::<_, hyper::Error>(
                                            http::Response::builder()
                                                .status(StatusCode::OK)
                                                .header(HEADER_CONFIG_HASH, hash_r)
                                                .body(Full::new(Bytes::new()))
                                                .unwrap(),
                                        );
                                    }
                                    Ok::<_, hyper::Error>(
                                        http::Response::builder()
                                            .status(StatusCode::OK)
                                            .header(HEADER_CONFIG_HASH, hash_r)
                                            .header(HEADER_REVISION, "7")
                                            .header(header::CONTENT_ENCODING, "zstd")
                                            .body(Full::new(body_r))
                                            .unwrap(),
                                    )
                                }
                            }),
                        )
                        .await;
                });
            }
        });

        let cp = ControlPlaneProvider::new(format!("http://{addr}"));
        let snap = cp.fetch_snapshot(0, None).await.unwrap().unwrap();
        assert_eq!(snap.revision, 7);
        assert_eq!(snap.sha256_hex, expected_hash);
        assert!(snap.domains.contains_key("routes"));

        let unchanged = cp.fetch_snapshot(7, Some(&snap.sha256_hex)).await.unwrap();
        assert!(unchanged.is_none());
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn mtls_https_fetch() {
        use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
        use tokio_rustls::TlsAcceptor;
        use velda_tls::ServerTlsConfig;

        let mut ca_params = CertificateParams::new(vec!["velda-ca".to_string()]).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca_key = KeyPair::generate().unwrap();
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();
        let ca_issuer = Issuer::new(ca_params, ca_key);

        let srv_params = CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        let srv_key = KeyPair::generate().unwrap();
        let srv_cert = srv_params.signed_by(&srv_key, &ca_issuer).unwrap();

        let cli_params = CertificateParams::new(vec!["velda-sync-node".to_string()]).unwrap();
        let cli_key = KeyPair::generate().unwrap();
        let cli_cert = cli_params.signed_by(&cli_key, &ca_issuer).unwrap();

        let tmp = tempfile::tempdir().unwrap();
        let ca_path = tmp.path().join("ca.pem");
        let cli_cert_path = tmp.path().join("client.pem");
        let cli_key_path = tmp.path().join("client.key");
        fs::write(&ca_path, ca_cert.pem()).unwrap();
        fs::write(&cli_cert_path, cli_cert.pem()).unwrap();
        fs::write(&cli_key_path, cli_key.serialize_pem()).unwrap();

        let server_cfg = ServerTlsConfig::build(&[ServerTlsConfig {
            sni: vec!["localhost".to_string()],
            versions: vec!["tls1.3".to_string()],
            alpn: vec!["http/1.1".to_string()],
            cert_pem: srv_cert.pem(),
            key_pem: srv_key.serialize_pem(),
            client_ca_pem: Some(ca_cert.pem()),
        }])
        .unwrap();
        let acceptor = TlsAcceptor::from(server_cfg);

        let bundle = br#"{"schema_version":1,"revision":3,"domains":{"tls":{"schema_version":1,"certificates":[]}}}"#;
        let digest: [u8; 32] = Sha256::digest(bundle).into();
        let expected_hash = encode_hex_sha256(&digest);
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(bundle).unwrap();
        let gz_bytes = Bytes::from(gz.finish().unwrap());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hash_srv = expected_hash.clone();

        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(stream).await.unwrap();
            let _ = server_http1::Builder::new()
                .serve_connection(
                    TokioIo::new(tls),
                    service_fn(move |_req| {
                        let h = hash_srv.clone();
                        let b = gz_bytes.clone();
                        async move {
                            Ok::<_, hyper::Error>(
                                http::Response::builder()
                                    .status(StatusCode::OK)
                                    .header(HEADER_CONFIG_HASH, h)
                                    .header(HEADER_REVISION, "3")
                                    .header(header::CONTENT_ENCODING, "gzip")
                                    .body(Full::new(b))
                                    .unwrap(),
                            )
                        }
                    }),
                )
                .await;
        });

        let cp = ControlPlaneProvider::new(format!("https://localhost:{port}")).with_mtls(
            &ca_path,
            &cli_cert_path,
            &cli_key_path,
        );
        let snap = cp.fetch_snapshot(0, None).await.unwrap().unwrap();
        assert_eq!(snap.revision, 3);
        assert_eq!(snap.sha256_hex, expected_hash);
        assert!(snap.domains.contains_key("tls"));
    }
}
