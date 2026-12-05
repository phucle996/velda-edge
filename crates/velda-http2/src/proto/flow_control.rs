use crate::proto::frame::{DEFAULT_INITIAL_WINDOW_SIZE, H2ErrorCode, MAX_WINDOW_SIZE};

#[derive(Debug, Clone)]
pub struct ConnFlowControl {
    pub recv_window: i64,
    pub recv_consumed_unacked: u32,
    pub send_window: i64,
    initial_conn_recv_window: u32,
}

impl ConnFlowControl {
    #[inline]
    pub fn new(initial_conn_recv_window: u32) -> Self {
        Self {
            recv_window: initial_conn_recv_window as i64,
            recv_consumed_unacked: 0,
            send_window: DEFAULT_INITIAL_WINDOW_SIZE as i64,
            initial_conn_recv_window,
        }
    }

    #[inline]
    pub fn consume_recv(&mut self, wire_len: i64) -> Result<(), H2ErrorCode> {
        if self.recv_window < wire_len {
            return Err(H2ErrorCode::FLOW_CONTROL_ERROR);
        }
        self.recv_window -= wire_len;
        Ok(())
    }

    #[inline]
    pub fn release_recv(&mut self, bytes: u32) -> Option<u32> {
        if bytes == 0 {
            return None;
        }
        self.recv_consumed_unacked = self.recv_consumed_unacked.saturating_add(bytes);
        let threshold = (self.initial_conn_recv_window / 2).max(1);
        if self.recv_consumed_unacked >= threshold {
            let inc = self.recv_consumed_unacked;
            self.recv_consumed_unacked = 0;
            self.recv_window += inc as i64;
            Some(inc)
        } else {
            None
        }
    }

    #[inline]
    pub fn apply_peer_window_update(&mut self, increment: u32) -> Result<(), H2ErrorCode> {
        let next = self.send_window + increment as i64;
        if next > MAX_WINDOW_SIZE as i64 {
            return Err(H2ErrorCode::FLOW_CONTROL_ERROR);
        }
        self.send_window = next;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct StreamFlowControl {
    pub recv_window: i64,
    pub recv_consumed_unacked: u32,
    pub send_window: i64,
    initial_stream_recv_window: u32,
}

impl StreamFlowControl {
    #[inline]
    pub fn new(initial_stream_recv_window: u32, peer_initial_send_window: u32) -> Self {
        Self {
            recv_window: initial_stream_recv_window as i64,
            recv_consumed_unacked: 0,
            send_window: peer_initial_send_window as i64,
            initial_stream_recv_window,
        }
    }

    #[inline]
    pub fn consume_recv(&mut self, wire_len: i64) -> Result<(), H2ErrorCode> {
        if self.recv_window < wire_len {
            return Err(H2ErrorCode::FLOW_CONTROL_ERROR);
        }
        self.recv_window -= wire_len;
        Ok(())
    }

    #[inline]
    pub fn release_recv(&mut self, bytes: u32) -> Option<u32> {
        if bytes == 0 {
            return None;
        }
        self.recv_consumed_unacked = self.recv_consumed_unacked.saturating_add(bytes);
        let threshold = (self.initial_stream_recv_window / 2).max(1);
        if self.recv_consumed_unacked >= threshold {
            let inc = self.recv_consumed_unacked;
            self.recv_consumed_unacked = 0;
            self.recv_window += inc as i64;
            Some(inc)
        } else {
            None
        }
    }

    #[inline]
    pub fn apply_peer_window_update(&mut self, increment: u32) -> Result<(), H2ErrorCode> {
        let next = self.send_window + increment as i64;
        if next > MAX_WINDOW_SIZE as i64 {
            return Err(H2ErrorCode::FLOW_CONTROL_ERROR);
        }
        self.send_window = next;
        Ok(())
    }

    #[inline]
    pub fn apply_initial_window_delta(&mut self, delta: i64) -> Result<(), H2ErrorCode> {
        let next = self.send_window + delta;
        if next > MAX_WINDOW_SIZE as i64 {
            return Err(H2ErrorCode::FLOW_CONTROL_ERROR);
        }
        self.send_window = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_conn_and_stream_window_overflow_and_batched_updates() {
        let mut conn = ConnFlowControl::new(128 * 1024);
        assert!(conn.consume_recv(64 * 1024).is_ok());
        assert!(conn.release_recv(32 * 1024).is_none());
        assert_eq!(conn.release_recv(32 * 1024), Some(64 * 1024));

        assert_eq!(
            conn.apply_peer_window_update(MAX_WINDOW_SIZE),
            Err(H2ErrorCode::FLOW_CONTROL_ERROR)
        );

        let mut st = StreamFlowControl::new(64 * 1024, DEFAULT_INITIAL_WINDOW_SIZE);
        assert!(
            st.apply_initial_window_delta(-(DEFAULT_INITIAL_WINDOW_SIZE as i64))
                .is_ok()
        );
        assert_eq!(st.send_window, 0);

        st.send_window = MAX_WINDOW_SIZE as i64 - 10;
        assert_eq!(
            st.apply_initial_window_delta(100),
            Err(H2ErrorCode::FLOW_CONTROL_ERROR)
        );
    }
}
