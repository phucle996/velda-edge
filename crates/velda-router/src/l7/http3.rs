use crate::arena::{ARENA_NONE, ArenaRouteEntry, RouteArena};
use crate::error::RouterError;
use crate::host::{CompiledHost, HostBlocks, host_specificity};
use crate::method::MethodMask;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Http3Route {
    pub id: u16,
    pub listener_id: u32,
}

impl Http3Route {
    #[inline]
    #[allow(clippy::new_ret_no_self)]
    pub fn new(id: u16, listener_id: u32, path_prefix: impl Into<String>) -> Http3RouteRule {
        Http3RouteRule {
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
    pub fn new_exact(id: u16, listener_id: u32, exact_path: impl Into<String>) -> Http3RouteRule {
        Http3RouteRule {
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
pub struct Http3RouteRule {
    pub id: u16,
    pub listener_id: u32,
    pub host: Option<String>,
    pub path_prefix: Option<String>,
    pub exact_path: Option<String>,
    pub method: Option<String>,
    pub(crate) method_mask: MethodMask,
    pub(crate) compiled_host: CompiledHost,
}

impl Http3RouteRule {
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
pub struct Http3RouteRequest<'a> {
    pub path: &'a str,
    pub host: Option<&'a str>,
    pub method: Option<&'a str>,
    pub(crate) method_mask: MethodMask,
    pub(crate) parsed_host: HostBlocks,
}

impl<'a> Http3RouteRequest<'a> {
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
pub struct ListenerHttp3Router {
    arena: RouteArena,
}

impl ListenerHttp3Router {
    pub fn new(rules: Vec<Http3RouteRule>) -> Result<Self, RouterError> {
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
    pub fn route(&self, req: &Http3RouteRequest<'_>) -> Option<Http3Route> {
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
                    return Some(Http3Route {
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
                    return Some(Http3Route {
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
pub struct Http3Router {
    listeners: Vec<(u32, ListenerHttp3Router)>,
}

impl Http3Router {
    pub fn new(routes: impl IntoIterator<Item = Http3RouteRule>) -> Result<Self, RouterError> {
        let mut all_rules: Vec<Http3RouteRule> = routes.into_iter().collect();
        all_rules.sort_by_key(|r| r.listener_id);

        let mut listeners = Vec::new();
        let mut iter = all_rules.into_iter().peekable();
        while let Some(first) = iter.next() {
            let lid = first.listener_id;
            let mut group = vec![first];
            while iter.peek().is_some_and(|next| next.listener_id == lid) {
                group.push(iter.next().unwrap());
            }
            listeners.push((lid, ListenerHttp3Router::new(group)?));
        }

        Ok(Self { listeners })
    }

    #[inline]
    pub fn route(&self, listener_id: u32, req: &Http3RouteRequest<'_>) -> Option<Http3Route> {
        self.listener(listener_id)?.route(req)
    }

    #[inline]
    pub fn listener(&self, listener_id: u32) -> Option<&ListenerHttp3Router> {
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
    fn exact_prefix_and_fallback() {
        let lid = fnv1a_hash_32("quic-listener");
        let router = Http3Router::new([
            Http3Route::new_exact(1, lid, "/healthz"),
            Http3Route::new(2, lid, "/api/v3"),
            Http3Route::new(3, lid, "/api/v3/internal").with_host("internal.velda.io"),
        ])
        .unwrap();

        assert_eq!(
            router
                .route(lid, &Http3RouteRequest::new("/healthz"))
                .unwrap()
                .id,
            1
        );
        assert_eq!(
            router
                .route(lid, &Http3RouteRequest::new("/api/v3/orders/42"))
                .unwrap()
                .id,
            2
        );
        assert_eq!(
            router
                .route(
                    lid,
                    &Http3RouteRequest::new("/api/v3/internal/secrets")
                        .with_host("internal.velda.io"),
                )
                .unwrap()
                .id,
            3
        );
        assert_eq!(
            router
                .route(
                    lid,
                    &Http3RouteRequest::new("/api/v3/internal/data").with_host("public.velda.io"),
                )
                .unwrap()
                .id,
            2
        );
        assert!(
            router
                .route(lid, &Http3RouteRequest::new("/unknown"))
                .is_none()
        );
    }
}
