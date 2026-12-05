use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

#[repr(align(64))]
pub struct GlobalMetrics {
    pub connections_total: AtomicU64,
    pub connections_active: AtomicI64,
    pub connections_rejected: AtomicU64,

    pub tls_handshakes_total: AtomicU64,
    pub tls_handshake_errors: AtomicU64,

    pub h2_rst_stream_total: AtomicU64,

    pub config_reloads_total: AtomicU64,
    pub config_reload_errors: AtomicU64,
}

impl Default for GlobalMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalMetrics {
    pub const fn new() -> Self {
        Self {
            connections_total: AtomicU64::new(0),
            connections_active: AtomicI64::new(0),
            connections_rejected: AtomicU64::new(0),
            tls_handshakes_total: AtomicU64::new(0),
            tls_handshake_errors: AtomicU64::new(0),
            h2_rst_stream_total: AtomicU64::new(0),
            config_reloads_total: AtomicU64::new(0),
            config_reload_errors: AtomicU64::new(0),
        }
    }

    #[inline(always)]
    pub fn connection_opened(&self) {
        self.connections_total.fetch_add(1, Ordering::Relaxed);
        self.connections_active.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn connection_closed(&self) {
        self.connections_active.fetch_sub(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn connection_rejected(&self) {
        self.connections_rejected.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn tls_handshake_success(&self) {
        self.tls_handshakes_total.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn tls_handshake_error(&self) {
        self.tls_handshake_errors.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn h2_rst_stream(&self) {
        self.h2_rst_stream_total.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn record_config_reload(&self, success: bool) {
        self.config_reloads_total.fetch_add(1, Ordering::Relaxed);
        if !success {
            self.config_reload_errors.fetch_add(1, Ordering::Relaxed);
        }
    }
}
