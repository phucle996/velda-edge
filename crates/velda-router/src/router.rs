use crate::error::RouterError;
use crate::l4::tcp::{TcpRoute, TcpRouter};
use crate::l4::udp::{UdpRoute, UdpRouter};
use crate::l7::grpc::{GrpcRoute, GrpcRouteRequest, GrpcRouteRule, GrpcRouter};
use crate::l7::http1::{Http1Route, Http1RouteRequest, Http1RouteRule, Http1Router};
use crate::l7::http2::{Http2Route, Http2RouteRequest, Http2RouteRule, Http2Router};
use crate::l7::http3::{Http3Route, Http3RouteRequest, Http3RouteRule, Http3Router};

#[derive(Debug, Default, Clone)]
pub struct Router {
    tcp: TcpRouter,
    udp: UdpRouter,
    http1: Http1Router,
    http2: Http2Router,
    http3: Http3Router,
    grpc: GrpcRouter,
}

impl Router {
    pub fn new(
        tcp: TcpRouter,
        udp: UdpRouter,
        http1: Http1Router,
        http2: Http2Router,
        http3: Http3Router,
        grpc: GrpcRouter,
    ) -> Self {
        Self {
            tcp,
            udp,
            http1,
            http2,
            http3,
            grpc,
        }
    }

    #[inline]
    pub fn route_tcp(&self, listener_id: u32) -> Option<&TcpRoute> {
        self.tcp.route(listener_id)
    }

    #[inline]
    pub fn route_udp(&self, listener_id: u32) -> Option<&UdpRoute> {
        self.udp.route(listener_id)
    }

    #[inline]
    pub fn route_http1(&self, listener_id: u32, req: &Http1RouteRequest<'_>) -> Option<Http1Route> {
        self.http1.route(listener_id, req)
    }

    #[inline]
    pub fn http1_listener(
        &self,
        listener_id: u32,
    ) -> Option<&crate::l7::http1::ListenerHttp1Router> {
        self.http1.listener(listener_id)
    }

    #[inline]
    pub fn route_http2(&self, listener_id: u32, req: &Http2RouteRequest<'_>) -> Option<Http2Route> {
        self.http2.route(listener_id, req)
    }

    #[inline]
    pub fn route_http3(&self, listener_id: u32, req: &Http3RouteRequest<'_>) -> Option<Http3Route> {
        self.http3.route(listener_id, req)
    }

    #[inline]
    pub fn route_grpc(&self, listener_id: u32, req: &GrpcRouteRequest<'_>) -> Option<GrpcRoute> {
        self.grpc.route(listener_id, req)
    }
}

#[derive(Debug, Default)]
pub struct RouterBuilder {
    tcp_routes: Vec<TcpRoute>,
    udp_routes: Vec<UdpRoute>,
    http1_routes: Vec<Http1RouteRule>,
    http2_routes: Vec<Http2RouteRule>,
    http3_routes: Vec<Http3RouteRule>,
    grpc_routes: Vec<GrpcRouteRule>,
}

impl RouterBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_tcp_route(mut self, route: TcpRoute) -> Self {
        self.tcp_routes.push(route);
        self
    }

    pub fn add_udp_route(mut self, route: UdpRoute) -> Self {
        self.udp_routes.push(route);
        self
    }

    pub fn add_http1_route(mut self, route: Http1RouteRule) -> Self {
        self.http1_routes.push(route);
        self
    }

    pub fn add_http2_route(mut self, route: Http2RouteRule) -> Self {
        self.http2_routes.push(route);
        self
    }

    pub fn add_http3_route(mut self, route: Http3RouteRule) -> Self {
        self.http3_routes.push(route);
        self
    }

    pub fn add_grpc_route(mut self, route: GrpcRouteRule) -> Self {
        self.grpc_routes.push(route);
        self
    }

    pub fn build(self) -> Result<Router, RouterError> {
        let tcp = TcpRouter::new(self.tcp_routes)?;
        let udp = UdpRouter::new(self.udp_routes)?;
        let http1 = Http1Router::new(self.http1_routes)?;
        let http2 = Http2Router::new(self.http2_routes)?;
        let http3 = Http3Router::new(self.http3_routes)?;
        let grpc = GrpcRouter::new(self.grpc_routes)?;
        Ok(Router::new(tcp, udp, http1, http2, http3, grpc))
    }
}
