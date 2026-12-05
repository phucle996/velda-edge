use std::sync::Arc;

use velda_core::Endpoint;

use crate::context::SelectionContext;

pub trait LoadBalancer: Send + Sync {
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize>;

    #[inline]
    fn select_addr(
        &self,
        endpoints: &[Endpoint],
        ctx: &SelectionContext<'_>,
    ) -> Option<(u128, u16)> {
        self.select_index(endpoints, ctx)
            .and_then(|idx| endpoints.get(idx).map(|ep| (ep.ip, ep.port_be)))
    }

    #[inline]
    fn select<'a>(
        &self,
        endpoints: &'a [Endpoint],
        ctx: &SelectionContext<'_>,
    ) -> Option<&'a Endpoint> {
        self.select_index(endpoints, ctx)
            .and_then(|idx| endpoints.get(idx))
    }
}

impl<T: LoadBalancer + ?Sized> LoadBalancer for Arc<T> {
    #[inline]
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize> {
        (**self).select_index(endpoints, ctx)
    }

    #[inline]
    fn select_addr(
        &self,
        endpoints: &[Endpoint],
        ctx: &SelectionContext<'_>,
    ) -> Option<(u128, u16)> {
        (**self).select_addr(endpoints, ctx)
    }

    #[inline]
    fn select<'a>(
        &self,
        endpoints: &'a [Endpoint],
        ctx: &SelectionContext<'_>,
    ) -> Option<&'a Endpoint> {
        (**self).select(endpoints, ctx)
    }
}

impl<T: LoadBalancer + ?Sized> LoadBalancer for Box<T> {
    #[inline]
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize> {
        (**self).select_index(endpoints, ctx)
    }

    #[inline]
    fn select_addr(
        &self,
        endpoints: &[Endpoint],
        ctx: &SelectionContext<'_>,
    ) -> Option<(u128, u16)> {
        (**self).select_addr(endpoints, ctx)
    }

    #[inline]
    fn select<'a>(
        &self,
        endpoints: &'a [Endpoint],
        ctx: &SelectionContext<'_>,
    ) -> Option<&'a Endpoint> {
        (**self).select(endpoints, ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::algorithm::RoundRobin;

    #[test]
    fn select_addr() {
        let ep1 = Endpoint::from_v4([10, 0, 0, 1], 8080, 1);
        let ep2 = Endpoint::from_v4([10, 0, 0, 2], 8080, 1);
        let endpoints = vec![ep1, ep2];

        let lb = RoundRobin::new();
        let ctx = SelectionContext::NONE;

        assert_eq!(
            lb.select_addr(&endpoints, &ctx),
            Some((ep1.ip, ep1.port_be))
        );
        assert_eq!(
            lb.select_addr(&endpoints, &ctx),
            Some((ep2.ip, ep2.port_be))
        );
    }
}
