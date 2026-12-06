use std::sync::Arc;

use velda_connection_pool::MultiplexedPool;
use velda_core::StreamingMode;
use velda_grpc::config::GrpcConfig;
use velda_grpc::tcp::client::connector::GrpcUpstreamConnector;
use velda_grpc::tcp::strategy::GrpcPipeStrategy;
use velda_rdma::{RdmaConfig, RdmaConnector};

use super::super::lb::EdgeUpstream;
use super::tcp::GrpcTcpClientResource;
use crate::error::EdgeError;

pub struct GrpcRdmaUpstream {
    inner: EdgeUpstream,
    pub rdma_config: RdmaConfig,
    pub streaming: StreamingMode,
    pub strategy: GrpcPipeStrategy,
    pool: Arc<MultiplexedPool<(u128, u16), GrpcTcpClientResource>>,
    pub max_concurrent_streams: u32,
}

impl std::fmt::Debug for GrpcRdmaUpstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcRdmaUpstream")
            .field("id", &self.inner.id())
            .field("streaming", &self.streaming)
            .field("strategy", &self.strategy)
            .field("max_concurrent_streams", &self.max_concurrent_streams)
            .finish()
    }
}

impl GrpcRdmaUpstream {
    pub fn new(
        inner: EdgeUpstream,
        rdma_config: RdmaConfig,
        streaming: StreamingMode,
        shard_count: usize,
        max_concurrent_streams: u32,
    ) -> Self {
        let strategy = GrpcPipeStrategy::from_streaming(streaming);
        Self {
            inner,
            rdma_config,
            streaming,
            strategy,
            pool: Arc::new(MultiplexedPool::with_shards_and_owner(
                shard_count,
                velda_core::memory::register_global_owner("conn_pool:grpc_rdma"),
            )),
            max_concurrent_streams,
        }
    }

    #[inline]
    pub fn id(&self) -> &str {
        self.inner.id()
    }

    #[inline(always)]
    pub fn connection_count_for_lane(&self, endpoint: &(u128, u16), lane: usize) -> usize {
        self.pool.connection_count_for_lane(endpoint, lane)
    }

    pub async fn acquire(&self, config: &GrpcConfig) -> Result<GrpcUpstreamConnector, EdgeError> {
        let max_streams = self.max_concurrent_streams;
        let connect_timeout = self.inner.timeouts().connect;
        let safe_idle_ms = self.inner.safe_idle_ms();
        let rdma_config = self.rdma_config.clone();
        let pool = Arc::clone(&self.pool);
        let grpc_config = *config;

        let (connector, _endpoint) =
            self.inner
                .execute(move |endpoint| {
                    let pool = Arc::clone(&pool);
                    let rdma_config = rdma_config.clone();
                    async move {
                        if let Some(lease) = pool.acquire_stream_ms(&endpoint, safe_idle_ms) {
                            let mut connector = lease.client.clone();
                            match connector.ready().await {
                                Ok(()) => return Ok::<_, String>((connector, endpoint)),
                                Err(_) => {
                                    lease.mark_goaway();
                                }
                            }
                        }

                        let stream =
                            RdmaConnector::connect_stream(endpoint.0, endpoint.1, &rdma_config)
                                .await
                                .map_err(|e| e.to_string())?;

                        let mut fresh = GrpcUpstreamConnector::handshake_stream(
                            stream,
                            &grpc_config,
                            Some(connect_timeout),
                            None,
                        )
                        .await
                        .map_err(|e| e.to_string())?
                        .with_target(endpoint.0, endpoint.1);

                        fresh.ready().await.map_err(|err| {
                            format!("Reconnected gRPC RDMA client not ready: {err}")
                        })?;

                        let _ = pool.register(
                            endpoint,
                            GrpcTcpClientResource {
                                client: fresh.clone(),
                            },
                            max_streams,
                        );

                        Ok::<_, String>((fresh, endpoint))
                    }
                })
                .await
                .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok(connector)
    }

    pub async fn acquire_fresh(
        &self,
        config: &GrpcConfig,
    ) -> Result<GrpcUpstreamConnector, EdgeError> {
        let connect_timeout = self.inner.timeouts().connect;
        let rdma_config = self.rdma_config.clone();
        let grpc_config = *config;

        let (connector, _) = self
            .inner
            .execute(move |endpoint| {
                let rdma_config = rdma_config.clone();
                async move {
                    let stream =
                        RdmaConnector::connect_stream(endpoint.0, endpoint.1, &rdma_config)
                            .await
                            .map_err(|e| e.to_string())?;

                    let mut fresh = GrpcUpstreamConnector::handshake_stream(
                        stream,
                        &grpc_config,
                        Some(connect_timeout),
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?
                    .with_target(endpoint.0, endpoint.1);

                    fresh
                        .ready()
                        .await
                        .map_err(|err| format!("Fresh gRPC RDMA client not ready: {err}"))?;

                    Ok::<_, String>((fresh, endpoint))
                }
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok(connector)
    }

    pub async fn prewarm_lane(
        &self,
        lane: usize,
        config: &GrpcConfig,
        driver_runtime: Option<&tokio::runtime::Handle>,
    ) {
        let Ok(endpoint) = self.inner.select_endpoint() else {
            return;
        };
        let Ok(stream) =
            RdmaConnector::connect_stream(endpoint.0, endpoint.1, &self.rdma_config).await
        else {
            return;
        };
        let Ok(connector) = GrpcUpstreamConnector::handshake_stream(
            stream,
            config,
            Some(self.inner.timeouts().connect),
            driver_runtime,
        )
        .await
        else {
            return;
        };
        let mut connector = connector.with_target(endpoint.0, endpoint.1);
        if connector.ready().await.is_ok() {
            self.pool.register_warmed_to_lane(
                endpoint,
                lane,
                GrpcTcpClientResource { client: connector },
                self.max_concurrent_streams,
            );
        }
    }

    pub fn reclaim_lane(&self, lane: usize) {
        let _ = self.pool.evict_idle_lane(lane, self.inner.timeouts().idle);
    }
}
