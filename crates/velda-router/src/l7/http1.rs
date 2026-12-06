use crate::arena::{ARENA_NONE, ArenaRouteEntry, RouteArena};
use crate::error::RouterError;
use crate::host::{CompiledHost, HostBlocks, host_specificity};
use crate::method::MethodMask;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Http1Route {
    pub id: u16,
    pub listener_id: u32,
}

impl Http1Route {
    #[inline]
    #[allow(clippy::new_ret_no_self)]
    pub fn new(id: u16, listener_id: u32, path_prefix: impl Into<String>) -> Http1RouteRule {
        Http1RouteRule {
            id,
            listener_id,
            host: None,
            path_prefix: Some(path_prefix.into()),
            exact_path: None,
            method: None,
            method_mask: MethodMask::ANY,
            compiled_host: CompiledHost::Any,
        }
    }

    #[inline]
    #[allow(clippy::new_ret_no_self)]
    pub fn new_exact(id: u16, listener_id: u32, exact_path: impl Into<String>) -> Http1RouteRule {
        Http1RouteRule {
            id,
            listener_id,
            host: None,
            path_prefix: None,
            exact_path: Some(exact_path.into()),
            method: None,
            method_mask: MethodMask::ANY,
            compiled_host: CompiledHost::Any,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Http1RouteRule {
    pub id: u16,
    pub listener_id: u32,
    pub host: Option<String>,
    pub path_prefix: Option<String>,
    pub exact_path: Option<String>,
    pub method: Option<String>,
    pub(crate) method_mask: MethodMask,
    pub(crate) compiled_host: CompiledHost,
}

impl Http1RouteRule {
    pub fn with_host(mut self, host: impl Into<String>) -> Self {
        let h = host.into();
        self.compiled_host = CompiledHost::compile(Some(&h));
        self.host = Some(h);
        self
    }

    pub fn with_method(mut self, method: impl Into<String>) -> Self {
        let m = method.into();
        self.method_mask = MethodMask::from_str_case_insensitive(&m);
        self.method = Some(m);
        self
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Http1RouteRequest<'a> {
    pub path: &'a str,
    pub host: Option<&'a str>,
    pub method: Option<&'a str>,
    pub(crate) method_mask: MethodMask,
    pub(crate) parsed_host: HostBlocks,
}

impl<'a> Http1RouteRequest<'a> {
    #[inline]
    pub fn new(path: &'a str) -> Self {
        Self {
            path,
            host: None,
            method: None,
            method_mask: MethodMask::ANY,
            parsed_host: HostBlocks::default(),
        }
    }

    #[inline]
    pub fn with_host(mut self, host: &'a str) -> Self {
        self.host = Some(host);
        self.parsed_host = HostBlocks::parse(host);
        self
    }

    #[inline]
    pub fn with_method(mut self, method: &'a str) -> Self {
        self.method = Some(method);
        self.method_mask = MethodMask::from_str_case_insensitive(method);
        self
    }
}

#[repr(C, align(64))]
#[derive(Debug, Clone, Default)]
pub struct ListenerHttp1Router {
    arena: RouteArena,
}

impl ListenerHttp1Router {
    pub fn new(rules: Vec<Http1RouteRule>) -> Result<Self, RouterError> {
        let listener_id = rules.first().map_or(0, |r| r.listener_id);
        let mut entries = Vec::with_capacity(rules.len());
        let mut patterns: Vec<String> = Vec::with_capacity(rules.len());

        for r in &rules {
            let pat = if let Some(ref exact) = r.exact_path {
                exact.clone()
            } else if let Some(ref prefix) = r.path_prefix {
                if prefix.is_empty() {
                    "/".to_string()
                } else {
                    prefix.clone()
                }
            } else {
                "/".to_string()
            };
            patterns.push(pat);
        }

        for (r, pat) in rules.iter().zip(patterns.iter()) {
            entries.push(ArenaRouteEntry {
                pattern: pat.as_str(),
                route_id: r.id,
                method_mask: r.method_mask.0,
                host: r.compiled_host.as_pattern(),
                specificity: host_specificity(r.host.as_deref()),
                is_prefix: r.exact_path.is_none(),
                is_catch_all: false,
            });
        }

        Ok(Self {
            arena: RouteArena::build(listener_id, entries)?,
        })
    }

    #[inline(always)]
    pub fn route(&self, req: &Http1RouteRequest<'_>) -> Option<Http1Route> {
        let mut matches = [(0u16, 0u8, false); 32];
        let count = self.arena.match_path(req.path, &mut matches);
        if count == 0 {
            return None;
        }

        let host_table = self.arena.host_table();
        let listener_id = self.arena.header().listener_id;
        let mut parsed_fallback: Option<HostBlocks> = None;

        for &(entry_start, entry_count, is_exact) in matches[..count].iter().rev() {
            for c in self.arena.node_entries(entry_start, entry_count) {
                if !is_exact && (c._pad & 0x01) == 0 {
                    continue;
                }
                if !MethodMask(c.method_mask).matches(req.method_mask) {
                    continue;
                }
                if c.host_id == ARENA_NONE {
                    return Some(Http1Route {
                        id: c.route_id,
                        listener_id,
                    });
                }
                let actual_host = if !req.parsed_host.is_empty() {
                    &req.parsed_host
                } else if let Some(h) = req.host {
                    parsed_fallback.get_or_insert_with(|| HostBlocks::parse(h))
                } else {
                    continue;
                };
                if host_table.matches(c.host_id, actual_host) {
                    return Some(Http1Route {
                        id: c.route_id,
                        listener_id,
                    });
                }
            }
        }

        None
    }
}

#[derive(Debug, Default, Clone)]
pub struct Http1Router {
    listeners: Vec<(u32, ListenerHttp1Router)>,
}

impl Http1Router {
    pub fn new(routes: impl IntoIterator<Item = Http1RouteRule>) -> Result<Self, RouterError> {
        let mut all_rules: Vec<Http1RouteRule> = routes.into_iter().collect();
        all_rules.sort_by_key(|r| r.listener_id);

        let mut listeners = Vec::new();
        let mut iter = all_rules.into_iter().peekable();
        while let Some(first) = iter.next() {
            let lid = first.listener_id;
            let mut group = vec![first];
            while iter.peek().is_some_and(|next| next.listener_id == lid) {
                group.push(iter.next().unwrap());
            }
            listeners.push((lid, ListenerHttp1Router::new(group)?));
        }

        Ok(Self { listeners })
    }

    #[inline]
    pub fn route(&self, listener_id: u32, req: &Http1RouteRequest<'_>) -> Option<Http1Route> {
        self.listener(listener_id)?.route(req)
    }

    #[inline]
    pub fn listener(&self, listener_id: u32) -> Option<&ListenerHttp1Router> {
        if self.listeners.len() <= 16 {
            self.listeners
                .iter()
                .find(|(id, _)| *id == listener_id)
                .map(|(_, r)| r)
        } else {
            self.listeners
                .binary_search_by_key(&listener_id, |(id, _)| *id)
                .ok()
                .map(|idx| &self.listeners[idx].1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::fnv1a_hash_32;

    #[test]
    fn exact_and_prefix() {
        let lid = fnv1a_hash_32("listener-1");
        let router = Http1Router::new([
            Http1Route::new_exact(1, lid, "/healthz"),
            Http1Route::new(2, lid, "/api/v1"),
            Http1Route::new(3, lid, "/api/v2"),
            Http1Route::new(4, lid, "/static"),
            Http1Route::new(5, lid, "/auth"),
        ])
        .unwrap();

        assert_eq!(
            router
                .route(lid, &Http1RouteRequest::new("/healthz"))
                .unwrap()
                .id,
            1
        );
        assert_eq!(
            router
                .route(lid, &Http1RouteRequest::new("/api/v1/users/42"))
                .unwrap()
                .id,
            2
        );
        assert_eq!(
            router
                .route(lid, &Http1RouteRequest::new("/api/v2/items"))
                .unwrap()
                .id,
            3
        );
        assert_eq!(
            router
                .route(lid, &Http1RouteRequest::new("/static/logo.png"))
                .unwrap()
                .id,
            4
        );
        assert!(
            router
                .route(lid, &Http1RouteRequest::new("/unknown"))
                .is_none()
        );
    }

    #[test]
    fn prefix_fallback_and_host_precedence() {
        let lid = fnv1a_hash_32("listener-1");
        let router = Http1Router::new([
            Http1Route::new(1, lid, "/api/v1/internal").with_host("internal.velda.io"),
            Http1Route::new(2, lid, "/api/v1"),
            Http1Route::new(3, lid, "/host").with_host("*.velda.io"),
            Http1Route::new(4, lid, "/host").with_host("api.velda.io"),
        ])
        .unwrap();

        let r1 = router
            .route(
                lid,
                &Http1RouteRequest::new("/api/v1/internal/secrets").with_host("internal.velda.io"),
            )
            .unwrap();
        assert_eq!(r1.id, 1);

        let r2 = router
            .route(
                lid,
                &Http1RouteRequest::new("/api/v1/internal/data").with_host("public.velda.io"),
            )
            .unwrap();
        assert_eq!(r2.id, 2);

        let r3 = router
            .route(
                lid,
                &Http1RouteRequest::new("/host/data").with_host("api.velda.io"),
            )
            .unwrap();
        assert_eq!(r3.id, 4);

        let r4 = router
            .route(
                lid,
                &Http1RouteRequest::new("/host/data").with_host("billing.velda.io"),
            )
            .unwrap();
        assert_eq!(r4.id, 3);
    }
}
