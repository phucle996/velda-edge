use std::future::Future;
use std::time::Duration;

use crate::{context::RequestContext, l7::response::L7Response, lut::InternalStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    Accept,
    Decode,
    PreRoute,
    Route,
    PreUpstream,
    Upstream,
    PostResponse,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Action {
    Continue,
    Respond(L7Response),
    Status(InternalStatus),
    Delay {
        duration: Duration,
        and_then: Box<Action>,
    },
}

impl Action {
    #[inline]
    pub fn delay(duration: Duration, and_then: Action) -> Self {
        Self::Delay {
            duration,
            and_then: Box::new(and_then),
        }
    }

    #[inline]
    pub const fn is_continue(&self) -> bool {
        matches!(self, Self::Continue)
    }
}

pub trait Hook: Send + Sync {
    fn name(&self) -> &'static str;
    fn handle(&self, ctx: &mut RequestContext) -> impl Future<Output = Action> + Send;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HookPhase {
    PreRoute,
    PreUpstream,
    PostResponse,
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::StatusCode;

    #[test]
    fn action_variants() {
        assert!(Action::Continue.is_continue());
        assert!(!Action::Respond(L7Response::empty(StatusCode::OK)).is_continue());
        assert!(!Action::Status(InternalStatus::Forbidden).is_continue());
        let d = Action::delay(Duration::from_millis(100), Action::Continue);
        assert!(!d.is_continue());
    }
}
