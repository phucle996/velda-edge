use std::cell::Cell;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use velda_core::{L4Request, TransportProtocol};

use crate::connect::socket_addr_to_raw;
use crate::error::{Result, SockError};

static NEXT_CONNECTION_ID: AtomicU64 = AtomicU64::new(1);
const ID_BATCH_SIZE: u64 = 512;

thread_local! {
    static LOCAL_ID_RANGE: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

#[inline]
pub fn next_connection_id() -> u64 {
    LOCAL_ID_RANGE.with(|range| {
        let (curr, max) = range.get();
        if curr < max {
            range.set((curr + 1, max));
            return curr;
        }
        // Relaxed: uniqueness only, no happens-before ordering required.
        let base = NEXT_CONNECTION_ID.fetch_add(ID_BATCH_SIZE, Ordering::Relaxed);
        range.set((base + 1, base + ID_BATCH_SIZE));
        base
    })
}

#[derive(Debug)]
pub struct Connection {
    pub id: u64,
    pub stream: TcpStream,
    pub peer_ip: u128,
    pub peer_port_be: u16,
    pub local_ip: u128,
    pub local_port_be: u16,
    pub bytes_read: u64,
    pub bytes_written: u64,
    pub listener_id: Option<Arc<str>>,
}

impl Connection {
    #[inline]
    pub fn new(
        id: u64,
        stream: TcpStream,
        peer_ip: u128,
        peer_port_be: u16,
        local_ip: u128,
        local_port_be: u16,
    ) -> Self {
        Self {
            id,
            stream,
            peer_ip,
            peer_port_be,
            local_ip,
            local_port_be,
            bytes_read: 0,
            bytes_written: 0,
            listener_id: None,
        }
    }

    pub fn from_stream(stream: TcpStream) -> Result<Self> {
        let (peer_ip, peer_port_be) =
            socket_addr_to_raw(stream.peer_addr().map_err(SockError::Io)?);
        let (local_ip, local_port_be) =
            socket_addr_to_raw(stream.local_addr().map_err(SockError::Io)?);
        Ok(Self::new(
            next_connection_id(),
            stream,
            peer_ip,
            peer_port_be,
            local_ip,
            local_port_be,
        ))
    }

    #[inline]
    pub const fn id(&self) -> u64 {
        self.id
    }

    #[inline]
    pub fn with_listener_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.listener_id = Some(id.into());
        self
    }

    #[inline]
    pub fn listener_id(&self) -> Option<&str> {
        self.listener_id.as_deref()
    }

    #[inline]
    pub const fn bytes_read(&self) -> u64 {
        self.bytes_read
    }

    #[inline]
    pub const fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    #[inline]
    pub fn add_bytes_transferred(&mut self, read: u64, written: u64) {
        self.bytes_read += read;
        self.bytes_written += written;
    }

    #[inline]
    pub fn stream(&self) -> &TcpStream {
        &self.stream
    }

    #[inline]
    pub fn stream_mut(&mut self) -> &mut TcpStream {
        &mut self.stream
    }

    #[inline]
    pub fn set_nodelay(&self, nodelay: bool) -> Result<()> {
        self.stream.set_nodelay(nodelay).map_err(SockError::Io)
    }

    pub fn to_l4_request(&self) -> L4Request {
        L4Request::new(
            self.id,
            TransportProtocol::Tcp,
            self.peer_ip,
            self.peer_port_be,
            self.local_ip,
            self.local_port_be,
        )
    }

    pub async fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        let n = self.stream.read(buf).await.map_err(SockError::Io)?;
        self.bytes_read += n as u64;
        Ok(n)
    }

    pub async fn write(&mut self, buf: &[u8]) -> Result<usize> {
        let n = self.stream.write(buf).await.map_err(SockError::Io)?;
        self.bytes_written += n as u64;
        Ok(n)
    }

    pub async fn write_all(&mut self, buf: &[u8]) -> Result<()> {
        self.stream.write_all(buf).await.map_err(SockError::Io)?;
        self.bytes_written += buf.len() as u64;
        Ok(())
    }

    pub async fn flush(&mut self) -> Result<()> {
        self.stream.flush().await.map_err(SockError::Io)
    }

    pub async fn shutdown(&mut self) -> Result<()> {
        self.stream.shutdown().await.map_err(SockError::Io)
    }

    pub fn into_inner(self) -> (u64, TcpStream, u128, u16, u128, u16) {
        (
            self.id,
            self.stream,
            self.peer_ip,
            self.peer_port_be,
            self.local_ip,
            self.local_port_be,
        )
    }

    pub fn into_stream(self) -> TcpStream {
        self.stream
    }

    pub fn split(self) -> (ConnectionReader, ConnectionWriter) {
        let (read_half, write_half) = self.stream.into_split();
        let reader = ConnectionReader {
            id: self.id,
            read_half,
            bytes_read: self.bytes_read,
        };
        let writer = ConnectionWriter {
            id: self.id,
            write_half,
            bytes_written: self.bytes_written,
        };
        (reader, writer)
    }
}

impl AsyncRead for Connection {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        match Pin::new(&mut this.stream).poll_read(cx, buf) {
            Poll::Ready(Ok(())) => {
                let n = buf.filled().len() - before;
                this.bytes_read += n as u64;
                Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}

impl AsyncWrite for Connection {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        match Pin::new(&mut this.stream).poll_write(cx, buf) {
            Poll::Ready(Ok(n)) => {
                this.bytes_written += n as u64;
                Poll::Ready(Ok(n))
            }
            other => other,
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        match Pin::new(&mut this.stream).poll_write_vectored(cx, bufs) {
            Poll::Ready(Ok(n)) => {
                this.bytes_written += n as u64;
                Poll::Ready(Ok(n))
            }
            other => other,
        }
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_shutdown(cx)
    }
}

#[derive(Debug)]
pub struct ConnectionReader {
    id: u64,
    read_half: OwnedReadHalf,
    bytes_read: u64,
}

impl ConnectionReader {
    #[inline]
    pub const fn id(&self) -> u64 {
        self.id
    }

    #[inline]
    pub const fn bytes_read(&self) -> u64 {
        self.bytes_read
    }

    #[inline]
    pub fn read_half(&self) -> &OwnedReadHalf {
        &self.read_half
    }

    pub fn into_inner(self) -> OwnedReadHalf {
        self.read_half
    }
}

impl AsyncRead for ConnectionReader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        match Pin::new(&mut this.read_half).poll_read(cx, buf) {
            Poll::Ready(Ok(())) => {
                let n = buf.filled().len() - before;
                this.bytes_read += n as u64;
                Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}

#[derive(Debug)]
pub struct ConnectionWriter {
    id: u64,
    write_half: OwnedWriteHalf,
    bytes_written: u64,
}

impl ConnectionWriter {
    #[inline]
    pub const fn id(&self) -> u64 {
        self.id
    }

    #[inline]
    pub const fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    #[inline]
    pub fn write_half(&self) -> &OwnedWriteHalf {
        &self.write_half
    }

    pub fn into_inner(self) -> OwnedWriteHalf {
        self.write_half
    }
}

impl AsyncWrite for ConnectionWriter {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        match Pin::new(&mut this.write_half).poll_write(cx, buf) {
            Poll::Ready(Ok(n)) => {
                this.bytes_written += n as u64;
                Poll::Ready(Ok(n))
            }
            other => other,
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        match Pin::new(&mut this.write_half).poll_write_vectored(cx, bufs) {
            Poll::Ready(Ok(n)) => {
                this.bytes_written += n as u64;
                Poll::Ready(Ok(n))
            }
            other => other,
        }
    }

    fn is_write_vectored(&self) -> bool {
        self.write_half.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().write_half).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().write_half).poll_shutdown(cx)
    }
}
