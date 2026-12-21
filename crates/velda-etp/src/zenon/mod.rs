pub mod config;
pub mod protocol;

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

pub use config::ZenonEtpConfig;

use crate::arena::{EtpPageArena, ReadyAcquire, define_arena_lease};
use crate::config::EtpEntryConfig;
use crate::connect::{ColdConnectBlueprint, EtpStream, build_tls_target_with_alpn};
use crate::error::EtpError;
use crate::zenon::protocol::{
    ALPN_ZENON_NATIVE, AUTH_REQUIRED_CERT_IDENTITY, AUTH_REQUIRED_NONE, AUTH_REQUIRED_PASSWORD,
    AUTH_REQUIRED_SCRAM, CLIENT_CAPABILITIES, CLIENT_VERSION, ErrorRespPayload, HelloAck, HelloReq,
    NativeFlags, NativeFrameHeader, NativeOp, OkAckPayload, PrepareAck, ScramClientState,
    TopologyHintPayload, WireColDesc, WireValue, ZNW1_HEADER_SIZE, ZNW1_MAGIC,
    ZNW1_MAX_FRAME_BYTES, decode_columnar_chunk, decode_row_chunk, decode_znw1_frame,
    decode_znw1_header, encode_params, encode_prepare_req, encode_znw1_frame, extract_scram_text,
};

const MAX_CACHED_STMTS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedStmtInfo {
    pub stmt_id: u32,
    pub param_count: u16,
    pub columns: Vec<WireColDesc>,
}

#[derive(Debug, Default)]
pub struct ZenonQueryResult {
    pub columns: Vec<WireColDesc>,
    pub rows: Vec<Vec<WireValue>>,
    pub rows_affected: u64,
    pub tag: String,
}

#[derive(Debug)]
pub enum ZenonExecError {
    Server(String),
    Transport(String),
}

pub struct ZenonSession {
    stream: EtpStream,
    pub session_id: u64,
    pub ns_id: u32,
    next_stream_id: u32,
    pub topology_epoch: u64,
    pub identity_epoch: u64,
    use_crc: bool,
    tx_buf: [u8; ZNW1_MAX_FRAME_BYTES],
    rx_buf: [u8; ZNW1_MAX_FRAME_BYTES],
    payload_scratch: Vec<u8>,
    stmt_cache: HashMap<String, PreparedStmtInfo>,
}

pub struct ZenonConn(Box<ZenonSession>);

const _: () = assert!(std::mem::size_of::<ZenonConn>() == 8);

impl std::ops::Deref for ZenonConn {
    type Target = ZenonSession;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ZenonConn {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl ZenonSession {
    fn new(stream: EtpStream) -> Self {
        let use_crc = !stream.is_tls();
        Self {
            stream,
            session_id: 0,
            ns_id: 0,
            next_stream_id: 1,
            topology_epoch: 0,
            identity_epoch: 0,
            use_crc,
            tx_buf: [0u8; ZNW1_MAX_FRAME_BYTES],
            rx_buf: [0u8; ZNW1_MAX_FRAME_BYTES],
            payload_scratch: Vec::with_capacity(4096),
            stmt_cache: HashMap::new(),
        }
    }

    #[inline]
    fn base_flags(&self, extra: u8) -> u8 {
        if self.use_crc {
            extra | NativeFlags::CRC32C
        } else {
            extra
        }
    }

    #[inline]
    fn alloc_stream_id(&mut self) -> u32 {
        let id = self.next_stream_id;
        self.next_stream_id = if id == u32::MAX { 1 } else { id + 1 };
        id
    }

    async fn send_frame(
        &mut self,
        stream_id: u32,
        ns_id: u32,
        op: NativeOp,
        flags: u8,
        payload: &[u8],
    ) -> Result<(), ZenonExecError> {
        let hdr = NativeFrameHeader {
            magic: ZNW1_MAGIC,
            stream_id,
            ns_id,
            op: op as u8,
            flags: self.base_flags(flags),
            bucket_id: 0,
            tx_id: 0,
            payload_len: payload.len() as u32,
            crc32c: 0,
        };
        let n = encode_znw1_frame(&hdr, payload, &mut self.tx_buf)
            .map_err(ZenonExecError::Transport)?;
        self.stream
            .write_all(&self.tx_buf[..n])
            .await
            .map_err(|e| ZenonExecError::Transport(e.to_string()))?;
        self.stream
            .flush()
            .await
            .map_err(|e| ZenonExecError::Transport(e.to_string()))
    }

    async fn send_scratch(
        &mut self,
        stream_id: u32,
        ns_id: u32,
        op: NativeOp,
        flags: u8,
    ) -> Result<(), ZenonExecError> {
        let hdr = NativeFrameHeader {
            magic: ZNW1_MAGIC,
            stream_id,
            ns_id,
            op: op as u8,
            flags: self.base_flags(flags),
            bucket_id: 0,
            tx_id: 0,
            payload_len: self.payload_scratch.len() as u32,
            crc32c: 0,
        };
        let n = encode_znw1_frame(&hdr, &self.payload_scratch, &mut self.tx_buf)
            .map_err(ZenonExecError::Transport)?;
        self.stream
            .write_all(&self.tx_buf[..n])
            .await
            .map_err(|e| ZenonExecError::Transport(e.to_string()))?;
        self.stream
            .flush()
            .await
            .map_err(|e| ZenonExecError::Transport(e.to_string()))
    }

    async fn recv_frame(&mut self) -> Result<(NativeFrameHeader, usize), ZenonExecError> {
        loop {
            self.stream
                .read_exact(&mut self.rx_buf[..ZNW1_HEADER_SIZE])
                .await
                .map_err(|e| ZenonExecError::Transport(e.to_string()))?;
            let hdr_bytes: &[u8; ZNW1_HEADER_SIZE] = (&self.rx_buf[..ZNW1_HEADER_SIZE])
                .try_into()
                .map_err(|_| ZenonExecError::Transport("header slice mismatch".into()))?;
            let hdr = decode_znw1_header(hdr_bytes)
                .ok_or_else(|| ZenonExecError::Transport("invalid ZNW1 response header".into()))?;
            let frame_len = ZNW1_HEADER_SIZE + (hdr.payload_len as usize);
            if hdr.payload_len > 0 {
                self.stream
                    .read_exact(&mut self.rx_buf[ZNW1_HEADER_SIZE..frame_len])
                    .await
                    .map_err(|e| ZenonExecError::Transport(e.to_string()))?;
            }
            let (validated, _) =
                decode_znw1_frame(&self.rx_buf[..frame_len]).map_err(ZenonExecError::Transport)?;
            if validated.op == NativeOp::TopologyHint as u8 && validated.stream_id == 0 {
                let hint = TopologyHintPayload::decode(&self.rx_buf[ZNW1_HEADER_SIZE..frame_len])
                    .map_err(ZenonExecError::Transport)?;
                if hint.topology_epoch >= self.topology_epoch {
                    self.topology_epoch = hint.topology_epoch;
                }
                if hint.identity_epoch >= self.identity_epoch {
                    self.identity_epoch = hint.identity_epoch;
                }
                continue;
            }
            return Ok((validated, frame_len));
        }
    }

    fn format_server_error(payload: &[u8]) -> String {
        match ErrorRespPayload::decode(payload) {
            Ok(err) => {
                let sqlstate = std::str::from_utf8(&err.sqlstate).unwrap_or("XX000");
                if err.message.is_empty() {
                    format!("zenon error [{sqlstate}/{}]", err.code)
                } else {
                    format!("[{sqlstate}] {}", err.message)
                }
            }
            Err(_) => "zenon server error".to_string(),
        }
    }

    async fn handshake(&mut self, cfg: &ZenonEtpConfig) -> Result<(), EtpError> {
        let id = &cfg.id;
        let hello = HelloReq {
            client_version: CLIENT_VERSION,
            capabilities: CLIENT_CAPABILITIES,
            user: cfg.username.clone(),
            ns_name: cfg.namespace.clone(),
        };
        self.payload_scratch.clear();
        hello
            .encode(&mut self.payload_scratch)
            .map_err(|e| EtpError::Config(format!("Zenon '{id}' Hello encode failed: {e}")))?;
        self.send_scratch(0, 0, NativeOp::Hello, NativeFlags::EOS)
            .await
            .map_err(|e| match e {
                ZenonExecError::Transport(m) | ZenonExecError::Server(m) => {
                    EtpError::Io(std::io::Error::other(m))
                }
            })?;

        let (hdr, frame_len) = self.recv_frame().await.map_err(|e| match e {
            ZenonExecError::Transport(m) | ZenonExecError::Server(m) => {
                EtpError::Io(std::io::Error::other(m))
            }
        })?;
        let payload = &self.rx_buf[ZNW1_HEADER_SIZE..frame_len];
        if hdr.op == NativeOp::ErrorResp as u8 {
            return Err(EtpError::Config(format!(
                "Zenon '{id}' handshake error: {}",
                Self::format_server_error(payload)
            )));
        }
        if hdr.op != NativeOp::Hello as u8 && hdr.op != NativeOp::OkAck as u8 {
            return Err(EtpError::Config(format!(
                "Zenon '{id}' expected HelloAck, got op {}",
                hdr.op
            )));
        }
        let ack = HelloAck::decode(payload)
            .map_err(|e| EtpError::Config(format!("Zenon '{id}' invalid HelloAck: {e}")))?;
        self.session_id = ack.session_id;
        self.ns_id = ack.ns_id;
        self.topology_epoch = ack.topology_epoch;
        self.identity_epoch = ack.identity_epoch;

        match ack.auth_required {
            AUTH_REQUIRED_NONE | AUTH_REQUIRED_CERT_IDENTITY => Ok(()),
            AUTH_REQUIRED_PASSWORD => self.auth_password(cfg).await,
            AUTH_REQUIRED_SCRAM => self.auth_scram(cfg).await,
            other => Err(EtpError::Config(format!(
                "Zenon '{id}' unsupported auth_required value {other}"
            ))),
        }
    }

    async fn auth_password(&mut self, cfg: &ZenonEtpConfig) -> Result<(), EtpError> {
        let id = &cfg.id;
        let pw = cfg.password.as_deref().ok_or_else(|| {
            EtpError::Config(format!("Zenon '{id}' requires password authentication"))
        })?;
        self.send_frame(
            0,
            self.ns_id,
            NativeOp::AuthPassword,
            NativeFlags::EOS,
            pw.as_bytes(),
        )
        .await
        .map_err(|e| match e {
            ZenonExecError::Transport(m) | ZenonExecError::Server(m) => {
                EtpError::Io(std::io::Error::other(m))
            }
        })?;

        let (hdr, frame_len) = self.recv_frame().await.map_err(|e| match e {
            ZenonExecError::Transport(m) | ZenonExecError::Server(m) => {
                EtpError::Io(std::io::Error::other(m))
            }
        })?;
        let payload = &self.rx_buf[ZNW1_HEADER_SIZE..frame_len];
        if hdr.op == NativeOp::ErrorResp as u8 {
            return Err(EtpError::Config(format!(
                "Zenon '{id}' auth error: {}",
                Self::format_server_error(payload)
            )));
        }
        if hdr.op != NativeOp::OkAck as u8 {
            return Err(EtpError::Config(format!(
                "Zenon '{id}' expected OkAck after AuthPassword, got op {}",
                hdr.op
            )));
        }
        if hdr.ns_id != 0 {
            self.ns_id = hdr.ns_id;
        }
        Ok(())
    }

    async fn auth_scram(&mut self, cfg: &ZenonEtpConfig) -> Result<(), EtpError> {
        let id = &cfg.id;
        let pw = cfg.password.as_deref().ok_or_else(|| {
            EtpError::Config(format!(
                "Zenon '{id}' requires SCRAM-SHA-256 authentication"
            ))
        })?;
        let (mut scram, client_first) = ScramClientState::start(pw)
            .map_err(|e| EtpError::Config(format!("Zenon '{id}' {e}")))?;

        self.send_frame(
            0,
            self.ns_id,
            NativeOp::AuthScramStart,
            NativeFlags::EOS,
            client_first.as_bytes(),
        )
        .await
        .map_err(|e| match e {
            ZenonExecError::Transport(m) | ZenonExecError::Server(m) => {
                EtpError::Io(std::io::Error::other(m))
            }
        })?;

        let (hdr1, frame_len1) = self.recv_frame().await.map_err(|e| match e {
            ZenonExecError::Transport(m) | ZenonExecError::Server(m) => {
                EtpError::Io(std::io::Error::other(m))
            }
        })?;
        let payload1 = &self.rx_buf[ZNW1_HEADER_SIZE..frame_len1];
        if hdr1.op == NativeOp::ErrorResp as u8 {
            return Err(EtpError::Config(format!(
                "Zenon '{id}' SCRAM start error: {}",
                Self::format_server_error(payload1)
            )));
        }
        if hdr1.op != NativeOp::AuthScramContinue as u8 && hdr1.op != NativeOp::AuthScramStart as u8
        {
            return Err(EtpError::Config(format!(
                "Zenon '{id}' expected AuthScramContinue, got op {}",
                hdr1.op
            )));
        }
        let server_first = extract_scram_text(payload1)
            .map_err(|e| EtpError::Config(format!("Zenon '{id}' {e}")))?
            .to_owned();
        let client_final = scram
            .handle_server_first(&server_first)
            .map_err(|e| EtpError::Config(format!("Zenon '{id}' {e}")))?;

        self.send_frame(
            0,
            self.ns_id,
            NativeOp::AuthScramContinue,
            NativeFlags::EOS,
            client_final.as_bytes(),
        )
        .await
        .map_err(|e| match e {
            ZenonExecError::Transport(m) | ZenonExecError::Server(m) => {
                EtpError::Io(std::io::Error::other(m))
            }
        })?;

        let (hdr2, frame_len2) = self.recv_frame().await.map_err(|e| match e {
            ZenonExecError::Transport(m) | ZenonExecError::Server(m) => {
                EtpError::Io(std::io::Error::other(m))
            }
        })?;
        let payload2 = &self.rx_buf[ZNW1_HEADER_SIZE..frame_len2];
        if hdr2.op == NativeOp::ErrorResp as u8 {
            return Err(EtpError::Config(format!(
                "Zenon '{id}' SCRAM final error: {}",
                Self::format_server_error(payload2)
            )));
        }
        if hdr2.op == NativeOp::AuthScramContinue as u8 {
            let server_final = extract_scram_text(payload2)
                .map_err(|e| EtpError::Config(format!("Zenon '{id}' {e}")))?;
            scram
                .verify_server_final(server_final)
                .map_err(|e| EtpError::Config(format!("Zenon '{id}' {e}")))?;
            if hdr2.ns_id != 0 {
                self.ns_id = hdr2.ns_id;
            }
            if (hdr2.flags & NativeFlags::EOS) == 0 {
                let (hdr3, frame_len3) = self.recv_frame().await.map_err(|e| match e {
                    ZenonExecError::Transport(m) | ZenonExecError::Server(m) => {
                        EtpError::Io(std::io::Error::other(m))
                    }
                })?;
                let payload3 = &self.rx_buf[ZNW1_HEADER_SIZE..frame_len3];
                if hdr3.op == NativeOp::ErrorResp as u8 {
                    return Err(EtpError::Config(format!(
                        "Zenon '{id}' SCRAM confirm error: {}",
                        Self::format_server_error(payload3)
                    )));
                }
                if hdr3.op != NativeOp::OkAck as u8 {
                    return Err(EtpError::Config(format!(
                        "Zenon '{id}' expected OkAck after SCRAM final, got op {}",
                        hdr3.op
                    )));
                }
                if hdr3.ns_id != 0 {
                    self.ns_id = hdr3.ns_id;
                }
            }
            return Ok(());
        }
        if hdr2.op == NativeOp::OkAck as u8 {
            if let Ok(ack) = OkAckPayload::decode(payload2) {
                if ack.tag.starts_with("v=") {
                    scram
                        .verify_server_final(&ack.tag)
                        .map_err(|e| EtpError::Config(format!("Zenon '{id}' {e}")))?;
                }
            } else if let Ok(text) = extract_scram_text(payload2)
                && text.starts_with("v=")
            {
                scram
                    .verify_server_final(text)
                    .map_err(|e| EtpError::Config(format!("Zenon '{id}' {e}")))?;
            }
            if hdr2.ns_id != 0 {
                self.ns_id = hdr2.ns_id;
            }
            return Ok(());
        }
        Err(EtpError::Config(format!(
            "Zenon '{id}' unexpected op {} during SCRAM final",
            hdr2.op
        )))
    }

    async fn read_query_result(
        &mut self,
        initial_schema: Option<&[WireColDesc]>,
    ) -> Result<ZenonQueryResult, ZenonExecError> {
        let mut res = ZenonQueryResult::default();
        if let Some(cols) = initial_schema {
            res.columns = cols.to_vec();
        }
        loop {
            let (hdr, frame_len) = self.recv_frame().await?;
            let payload = &self.rx_buf[ZNW1_HEADER_SIZE..frame_len];
            if hdr.op == NativeOp::ErrorResp as u8 {
                return Err(ZenonExecError::Server(Self::format_server_error(payload)));
            }
            if hdr.op == NativeOp::OkAck as u8 {
                if !payload.is_empty() {
                    let ack = OkAckPayload::decode(payload).map_err(ZenonExecError::Transport)?;
                    res.rows_affected = ack.rows_affected;
                    res.tag = ack.tag;
                }
                break;
            }
            if hdr.op == NativeOp::ChunkData as u8 {
                let is_columnar = (hdr.flags & NativeFlags::COLUMNAR) != 0;
                let hint = if res.columns.is_empty() {
                    None
                } else {
                    Some(res.columns.as_slice())
                };
                let (cols, mut chunk_rows) = if is_columnar {
                    decode_columnar_chunk(payload, hint).map_err(ZenonExecError::Transport)?
                } else {
                    decode_row_chunk(payload, hint).map_err(ZenonExecError::Transport)?
                };
                if !cols.is_empty() {
                    res.columns = cols;
                }
                res.rows.append(&mut chunk_rows);
                if (hdr.flags & NativeFlags::EOS) != 0 {
                    break;
                }
                continue;
            }
            return Err(ZenonExecError::Transport(format!(
                "unexpected ZNW1 op {} in query response",
                hdr.op
            )));
        }
        Ok(res)
    }

    pub async fn query(&mut self, sql: &str) -> Result<ZenonQueryResult, ZenonExecError> {
        let stream_id = self.alloc_stream_id();
        self.send_frame(
            stream_id,
            self.ns_id,
            NativeOp::Query,
            NativeFlags::EOS,
            sql.as_bytes(),
        )
        .await?;
        self.read_query_result(None).await
    }

    pub async fn query_prepared(
        &mut self,
        sql: &str,
        params: &[WireValue],
    ) -> Result<ZenonQueryResult, ZenonExecError> {
        let stmt = if let Some(cached) = self.stmt_cache.get(sql) {
            cached.clone()
        } else {
            self.payload_scratch.clear();
            encode_prepare_req(sql, &mut self.payload_scratch)
                .map_err(ZenonExecError::Transport)?;
            let stream_id = self.alloc_stream_id();
            self.send_scratch(stream_id, self.ns_id, NativeOp::Prepare, NativeFlags::EOS)
                .await?;

            let (hdr, frame_len) = self.recv_frame().await?;
            let payload = &self.rx_buf[ZNW1_HEADER_SIZE..frame_len];
            if hdr.op == NativeOp::ErrorResp as u8 {
                return Err(ZenonExecError::Server(Self::format_server_error(payload)));
            }
            if hdr.op != NativeOp::Prepare as u8 && hdr.op != NativeOp::OkAck as u8 {
                return Err(ZenonExecError::Transport(format!(
                    "expected PrepareAck, got op {}",
                    hdr.op
                )));
            }
            let ack = PrepareAck::decode(payload).map_err(ZenonExecError::Transport)?;
            let info = PreparedStmtInfo {
                stmt_id: ack.stmt_id,
                param_count: ack.param_count,
                columns: ack.columns,
            };
            if self.stmt_cache.len() >= MAX_CACHED_STMTS {
                self.stmt_cache.clear();
            }
            self.stmt_cache.insert(sql.to_owned(), info.clone());
            info
        };

        self.payload_scratch.clear();
        self.payload_scratch
            .extend_from_slice(&stmt.stmt_id.to_le_bytes());
        encode_params(params, &mut self.payload_scratch).map_err(ZenonExecError::Transport)?;
        let stream_id = self.alloc_stream_id();
        self.send_scratch(
            stream_id,
            self.ns_id,
            NativeOp::ExecPrepared,
            NativeFlags::EOS,
        )
        .await?;

        let schema_hint = if stmt.columns.is_empty() {
            None
        } else {
            Some(stmt.columns.as_slice())
        };
        self.read_query_result(schema_hint).await
    }
}

pub struct ZenonEtp {
    pub config: ZenonEtpConfig,
    blueprint: ColdConnectBlueprint,
    pub(crate) arena: EtpPageArena<ZenonConn>,
    connect_timeout: Duration,
    idle_timeout_secs: u64,
}

impl fmt::Debug for ZenonEtp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZenonEtp")
            .field("id", &self.config.id)
            .field("host", &self.config.host)
            .field("port", &self.config.port)
            .field("namespace", &self.config.namespace)
            .field("idle_len", &self.arena.ready_count())
            .finish()
    }
}

define_arena_lease!(
    ZenonLease,
    ZenonEtp,
    ZenonConn,
    connect_authenticated,
    |s| s.pool.config.id
);

impl ZenonEtp {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        let config = ZenonEtpConfig::from_entry(entry)?;
        Self::new(config)
    }

    pub fn new(config: ZenonEtpConfig) -> Result<Self, EtpError> {
        let tls_target = build_tls_target_with_alpn(
            &config.id,
            &config.host,
            config.tls.as_ref(),
            &[ALPN_ZENON_NATIVE],
        )?;
        let connect_timeout = Duration::from_millis(config.pool.connect_timeout_ms.max(1));
        let idle_timeout_secs = config.pool.idle_timeout_ms.div_ceil(1000);

        let blueprint = ColdConnectBlueprint::new(
            &config.id,
            &config.host,
            config.port,
            tls_target,
            connect_timeout,
        );
        let arena = EtpPageArena::new(config.pool.prewarm);

        Ok(Self {
            config,
            blueprint,
            arena,
            connect_timeout,
            idle_timeout_secs,
        })
    }

    pub(crate) async fn connect_authenticated(&self) -> Result<ZenonConn, EtpError> {
        let stream = self.blueprint.connect_stream().await?;
        let mut session = Box::new(ZenonSession::new(stream));
        let timeout_ms = u64::try_from(self.connect_timeout.as_millis()).unwrap_or(u64::MAX);
        tokio::time::timeout(self.connect_timeout, session.handshake(&self.config))
            .await
            .map_err(|_| EtpError::Timeout {
                id: self.config.id.clone(),
                timeout_ms,
            })??;
        Ok(ZenonConn(session))
    }

    pub async fn warm_lane(&self, lane_idx: usize) -> Result<(), EtpError> {
        let needed = self.arena.prewarm_deficit_lane(lane_idx);
        if needed == 0 {
            return Ok(());
        }
        let lane = self.arena.lane(lane_idx);
        let mut first_err: Option<EtpError> = None;
        for _ in 0..needed {
            let Ok(permit) = lane.semaphore.try_acquire() else {
                break;
            };
            let Some(guard) = lane.claim_empty_slot() else {
                drop(permit);
                break;
            };
            match self.connect_authenticated().await {
                Ok(conn) => guard.commit_warm(conn),
                Err(err) => {
                    drop(guard);
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
            drop(permit);
        }
        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(())
    }

    #[inline]
    pub fn reclaim_lane(&self, lane_idx: usize) -> usize {
        self.arena.reclaim_lane(lane_idx, self.idle_timeout_secs)
    }

    pub fn try_acquire(self: &Arc<Self>) -> Option<ZenonLease> {
        let (lane_idx, lane) = self.arena.current_lane();
        let permit = lane.semaphore.try_acquire().ok()?;
        match lane.try_acquire_ready_slot(self.idle_timeout_secs) {
            ReadyAcquire::Hit(slot_idx) => {
                permit.forget();
                Some(ZenonLease::new(Arc::clone(self), lane_idx, slot_idx))
            }
            ReadyAcquire::Empty => {
                drop(permit);
                None
            }
        }
    }

    pub async fn acquire(self: &Arc<Self>) -> Result<ZenonLease, EtpError> {
        let (lane_idx, lane) = self.arena.current_lane();
        let permit =
            match tokio::time::timeout(self.connect_timeout, lane.semaphore.acquire()).await {
                Ok(Ok(permit)) => permit,
                _ => {
                    return Err(EtpError::PoolExhausted {
                        id: self.config.id.clone(),
                    });
                }
            };

        if let ReadyAcquire::Hit(slot_idx) = lane.try_acquire_ready_slot(self.idle_timeout_secs) {
            permit.forget();
            return Ok(ZenonLease::new(Arc::clone(self), lane_idx, slot_idx));
        }

        let Some(guard) = lane.claim_empty_slot() else {
            return Err(EtpError::PoolExhausted {
                id: self.config.id.clone(),
            });
        };

        let conn = self.connect_authenticated().await?;
        let slot_idx = guard.commit_leased(conn);
        permit.forget();
        Ok(ZenonLease::new(Arc::clone(self), lane_idx, slot_idx))
    }
}

#[cfg(test)]
mod tests {
    use super::protocol::*;
    use super::*;
    use crate::config::EtpKind;
    use crate::connect::EtpTransportSecurity;

    #[test]
    fn zenon_etp_config_and_znw1_roundtrip() {
        let entry: EtpEntryConfig = serde_json::from_value(serde_json::json!({
            "id": "pulse-zenon-db",
            "kind": "zenon",
            "security": "plain",
            "settings": {
                "host": "127.0.0.1",
                "port": 5432,
                "namespace": "pulse",
                "user": "pulse_app",
                "password": "secret"
            }
        }))
        .unwrap();
        assert_eq!(entry.kind, EtpKind::Zenon);
        assert_eq!(EtpKind::from_str("zenon"), Some(EtpKind::Zenon));
        assert_eq!(EtpKind::Zenon.default_port(false), 5432);

        let cfg = ZenonEtpConfig::from_entry(&entry).unwrap();
        assert_eq!(cfg.host, "127.0.0.1");
        assert_eq!(cfg.port, 5432);
        assert_eq!(cfg.namespace, "pulse");
        assert_eq!(cfg.username, "pulse_app");
        assert_eq!(cfg.password.as_deref(), Some("secret"));
        assert_eq!(cfg.security, EtpTransportSecurity::Plain);

        let mut bad = entry.clone();
        bad.security = EtpTransportSecurity::StartTls;
        assert!(ZenonEtpConfig::from_entry(&bad).is_err());

        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
        assert_eq!(crc32c_software(0, b"123456789"), 0xE306_9283);

        let cols = vec![
            WireColDesc {
                name: "id".into(),
                col_type: WireColType::Int64,
            },
            WireColDesc {
                name: "username".into(),
                col_type: WireColType::Text,
            },
            WireColDesc {
                name: "verified".into(),
                col_type: WireColType::Bool,
            },
        ];
        let rows = vec![
            vec![
                WireValue::Int64(1),
                WireValue::Text("alice".into()),
                WireValue::Bool(true),
            ],
            vec![WireValue::Int64(2), WireValue::Null, WireValue::Bool(false)],
        ];

        let mut row_payload = Vec::new();
        encode_row_chunk(&cols, &rows, true, &mut row_payload).unwrap();
        let hdr = NativeFrameHeader {
            magic: ZNW1_MAGIC,
            stream_id: 7,
            ns_id: 1,
            op: NativeOp::ChunkData as u8,
            flags: NativeFlags::EOS | NativeFlags::CRC32C,
            bucket_id: 0,
            tx_id: 0,
            payload_len: row_payload.len() as u32,
            crc32c: 0,
        };
        let mut frame = vec![0u8; ZNW1_MAX_FRAME_BYTES];
        let flen = encode_znw1_frame(&hdr, &row_payload, &mut frame).unwrap();
        let (dec_hdr, dec_pay) = decode_znw1_frame(&frame[..flen]).unwrap();
        assert_eq!(dec_hdr.op, NativeOp::ChunkData as u8);
        assert_eq!(dec_hdr.stream_id, 7);
        let (dec_cols, dec_rows) = decode_row_chunk(dec_pay, None).unwrap();
        assert_eq!(dec_cols, cols);
        assert_eq!(dec_rows, rows);

        let mut col_payload = Vec::new();
        encode_columnar_chunk(&cols, &rows, true, &mut col_payload).unwrap();
        let col_hdr = NativeFrameHeader {
            flags: NativeFlags::EOS | NativeFlags::COLUMNAR | NativeFlags::CRC32C,
            payload_len: col_payload.len() as u32,
            ..hdr
        };
        let clen = encode_znw1_frame(&col_hdr, &col_payload, &mut frame).unwrap();
        let (dec_col_hdr, dec_col_pay) = decode_znw1_frame(&frame[..clen]).unwrap();
        assert_ne!(dec_col_hdr.flags & NativeFlags::COLUMNAR, 0);
        let (dec_cols2, dec_rows2) = decode_columnar_chunk(dec_col_pay, None).unwrap();
        assert_eq!(dec_cols2, cols);
        assert_eq!(dec_rows2, rows);
    }
}
