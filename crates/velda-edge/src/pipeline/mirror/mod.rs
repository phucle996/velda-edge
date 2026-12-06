mod grpc;
mod http;

use std::time::Duration;

use bytes::Bytes;
use tokio::sync::mpsc;
use velda_core::HeaderWorkspace;
use velda_http1::server::connection::Http1BodyTeeEvent;
use velda_http2::server::request::StreamTeeEvent;

pub(in crate::pipeline) use grpc::{attach_grpc_tcp_mirror, dispatch_grpc_mirror};
pub(in crate::pipeline) use http::{attach_h1_mirror, attach_h2_mirror, dispatch_http_mirror};

const MIRROR_TIMEOUT: Duration = Duration::from_millis(1000);
const MIRROR_STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const MIRROR_STREAM_QUEUE_CAP: usize = 65;

enum TeeMsg {
    Data(Bytes),
    Trailers(HeaderWorkspace),
    End,
}

enum TeeRx {
    Http1(mpsc::Receiver<Http1BodyTeeEvent>),
    Http2(mpsc::Receiver<StreamTeeEvent>),
}

impl TeeRx {
    async fn recv(&mut self) -> Option<TeeMsg> {
        match self {
            Self::Http1(rx) => tokio::time::timeout(MIRROR_STREAM_IDLE_TIMEOUT, rx.recv())
                .await
                .ok()?
                .map(|ev| match ev {
                    Http1BodyTeeEvent::Data(b) => TeeMsg::Data(b),
                    Http1BodyTeeEvent::End => TeeMsg::End,
                }),
            Self::Http2(rx) => tokio::time::timeout(MIRROR_STREAM_IDLE_TIMEOUT, rx.recv())
                .await
                .ok()?
                .map(|ev| match ev {
                    StreamTeeEvent::Data(b) => TeeMsg::Data(b),
                    StreamTeeEvent::Trailers(t) => TeeMsg::Trailers(t),
                    StreamTeeEvent::End => TeeMsg::End,
                }),
        }
    }
}
