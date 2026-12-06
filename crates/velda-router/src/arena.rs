use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::collections::VecDeque;
use std::ptr::NonNull;

use crate::error::RouterError;
use crate::host::{HostPattern, HostTable};
use crate::path::{LEN_MASKS, common_prefix_len, read_chunk_u64};

const ARENA_PAGE_SIZE: usize = 4096;

pub(crate) const ARENA_NONE: u16 = 0xFFFF;

#[repr(C, align(64))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArenaMeta {
    pub(crate) listener_id: u32,
    pub(crate) node_count: u16,
    pub(crate) entry_count: u16,
    pub(crate) catch_all_start: u16,
    pub(crate) catch_all_count: u16,
    pub(crate) nodes_offset: u32,
    pub(crate) entries_offset: u32,
    pub(crate) _pad1: [u8; 44],
}

const _: () = assert!(std::mem::size_of::<ArenaMeta>() == 64);
const _: () = assert!(std::mem::align_of::<ArenaMeta>() == 64);

#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArenaNode {
    pub(crate) chunk: u64,
    pub(crate) children_start: u16,
    pub(crate) entry_start: u16,
    pub(crate) len: u8,
    pub(crate) children_count: u8,
    pub(crate) entry_count: u8,
    pub(crate) flags: u8,
}

const _: () = assert!(std::mem::size_of::<ArenaNode>() == 16);
const _: () = assert!(std::mem::align_of::<ArenaNode>() == 16);

#[repr(C, align(8))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RouteEntry {
    pub(crate) route_id: u16,
    pub(crate) method_mask: u16,
    pub(crate) host_id: u16,
    pub(crate) _pad: u16,
}

const _: () = assert!(std::mem::size_of::<RouteEntry>() == 8);
const _: () = assert!(std::mem::align_of::<RouteEntry>() == 8);

#[derive(Debug, Clone, Copy)]
pub(crate) struct ArenaRouteEntry<'a> {
    pub(crate) pattern: &'a str,
    pub(crate) route_id: u16,
    pub(crate) method_mask: u16,
    pub(crate) host: Option<HostPattern>,
    pub(crate) specificity: u8,
    pub(crate) is_prefix: bool,
    pub(crate) is_catch_all: bool,
}

#[derive(Debug, Clone, Default)]
struct BuilderNode {
    prefix: String,
    entry_start: u16,
    entry_count: u8,
    has_prefix: bool,
    children: Vec<BuilderNode>,
}

impl BuilderNode {
    fn insert(&mut self, path: &str, entry_start: u16, entry_count: u8, has_prefix: bool) {
        if path.is_empty() {
            self.entry_start = entry_start;
            self.entry_count = entry_count;
            self.has_prefix = self.has_prefix || has_prefix;
            return;
        }

        let target_byte = path.as_bytes()[0];
        let Some(child_idx) = self
            .children
            .iter()
            .position(|c| c.prefix.as_bytes().first().copied() == Some(target_byte))
        else {
            self.children.push(BuilderNode {
                prefix: path.to_string(),
                entry_start,
                entry_count,
                has_prefix,
                children: Vec::new(),
            });
            return;
        };

        let child = &mut self.children[child_idx];
        let common_len = common_prefix_len(&child.prefix, path);

        if common_len == child.prefix.len() {
            child.insert(&path[common_len..], entry_start, entry_count, has_prefix);
            return;
        }

        let common_prefix = child.prefix[..common_len].to_string();
        let child_suffix = child.prefix[common_len..].to_string();
        let path_suffix = path[common_len..].to_string();

        let split_node = BuilderNode {
            prefix: common_prefix,
            entry_start: if path_suffix.is_empty() {
                entry_start
            } else {
                ARENA_NONE
            },
            entry_count: if path_suffix.is_empty() {
                entry_count
            } else {
                0
            },
            has_prefix: path_suffix.is_empty() && has_prefix,
            children: Vec::new(),
        };

        child.prefix = child_suffix;
        let old_child = std::mem::replace(child, split_node);
        self.children[child_idx].children.push(old_child);

        if !path_suffix.is_empty() {
            self.children[child_idx].children.push(BuilderNode {
                prefix: path_suffix,
                entry_start,
                entry_count,
                has_prefix,
                children: Vec::new(),
            });
        }
    }

    fn normalize_chunk_lengths(&mut self) {
        for child in &mut self.children {
            child.normalize_chunk_lengths();
        }

        while self.prefix.len() > 8 {
            let tail_prefix = self.prefix[8..].to_string();
            self.prefix.truncate(8);

            let old_children = std::mem::take(&mut self.children);
            let old_entry_start = std::mem::replace(&mut self.entry_start, ARENA_NONE);
            let old_entry_count = std::mem::replace(&mut self.entry_count, 0);
            let old_has_prefix = std::mem::replace(&mut self.has_prefix, false);

            let mut intermediate_child = BuilderNode {
                prefix: tail_prefix,
                entry_start: old_entry_start,
                entry_count: old_entry_count,
                has_prefix: old_has_prefix,
                children: old_children,
            };

            intermediate_child.normalize_chunk_lengths();
            self.children.push(intermediate_child);
        }
    }
}

#[derive(Debug)]
pub(crate) struct RouteArena {
    ptr: NonNull<u8>,
    capacity: usize,
    host_table: HostTable,
}

// SAFETY: `RouteArena` owns its immutable page-aligned buffer and `HostTable`; no interior mutability exists.
unsafe impl Send for RouteArena {}
// SAFETY: Shared references only read immutable arena bytes within `[ptr, ptr + capacity)`.
unsafe impl Sync for RouteArena {}

impl Drop for RouteArena {
    fn drop(&mut self) {
        let layout = Layout::from_size_align(self.capacity, ARENA_PAGE_SIZE)
            .expect("RouteArena layout must be valid");
        // SAFETY: `self.ptr` was allocated via `alloc_zeroed(layout)` and has not been freed.
        unsafe {
            dealloc(self.ptr.as_ptr(), layout);
        }
    }
}

impl Clone for RouteArena {
    fn clone(&self) -> Self {
        let layout = Layout::from_size_align(self.capacity, ARENA_PAGE_SIZE)
            .expect("RouteArena layout must be valid");
        // SAFETY: `self.capacity` is a positive multiple of `ARENA_PAGE_SIZE`.
        let raw = unsafe { alloc_zeroed(layout) };
        let ptr = NonNull::new(raw).expect("RouteArena clone allocation failed");
        // SAFETY: `self.ptr` and `ptr` are non-overlapping allocations of `self.capacity` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(self.ptr.as_ptr(), ptr.as_ptr(), self.capacity);
        }
        Self {
            ptr,
            capacity: self.capacity,
            host_table: self.host_table.clone(),
        }
    }
}

impl Default for RouteArena {
    fn default() -> Self {
        Self::build(0, Vec::new()).expect("empty RouteArena build must succeed")
    }
}

impl RouteArena {
    pub(crate) fn build(
        listener_id: u32,
        entries: Vec<ArenaRouteEntry<'_>>,
    ) -> Result<Self, RouterError> {
        let mut pattern_entries = Vec::with_capacity(entries.len());
        let mut catch_all_entries = Vec::new();
        for e in entries {
            if e.is_catch_all {
                catch_all_entries.push(e);
            } else {
                pattern_entries.push(e);
            }
        }

        pattern_entries.sort_by(|a, b| {
            a.pattern
                .cmp(b.pattern)
                .then_with(|| a.is_prefix.cmp(&b.is_prefix))
                .then_with(|| b.specificity.cmp(&a.specificity))
        });

        catch_all_entries.sort_by_key(|a| std::cmp::Reverse(a.specificity));

        let mut route_entries: Vec<RouteEntry> =
            Vec::with_capacity(pattern_entries.len() + catch_all_entries.len());
        let mut hosts: Vec<HostPattern> = Vec::new();

        let intern_host =
            |host: Option<HostPattern>, hosts: &mut Vec<HostPattern>| -> Result<u16, RouterError> {
                let Some(pat) = host else {
                    return Ok(ARENA_NONE);
                };
                if let Some(pos) = hosts.iter().position(|h| *h == pat) {
                    return Ok(pos as u16);
                }
                if hosts.len() >= ARENA_NONE as usize {
                    return Err(RouterError::InvalidRoute {
                        detail: format!(
                            "listener {listener_id} exceeds maximum {} unique host patterns",
                            ARENA_NONE
                        ),
                    });
                }
                let idx = hosts.len() as u16;
                hosts.push(pat);
                Ok(idx)
            };

        let mut root_builder = BuilderNode {
            prefix: String::new(),
            entry_start: ARENA_NONE,
            entry_count: 0,
            has_prefix: false,
            children: Vec::new(),
        };

        let mut i = 0;
        while i < pattern_entries.len() {
            let pat = pattern_entries[i].pattern;
            let mut j = i + 1;
            while j < pattern_entries.len() && pattern_entries[j].pattern == pat {
                j += 1;
            }

            let count = j - i;
            if count > u8::MAX as usize {
                return Err(RouterError::InvalidRoute {
                    detail: format!(
                        "pattern '{pat}' on listener {listener_id} has {count} candidates (max {})",
                        u8::MAX
                    ),
                });
            }
            if route_entries.len() + count > ARENA_NONE as usize {
                return Err(RouterError::InvalidRoute {
                    detail: format!(
                        "listener {listener_id} exceeds maximum {} route entries",
                        ARENA_NONE
                    ),
                });
            }

            let entry_start = route_entries.len() as u16;
            let mut has_prefix = false;

            for e in &pattern_entries[i..j] {
                if e.is_prefix {
                    has_prefix = true;
                }
                let host_id = intern_host(e.host, &mut hosts)?;
                route_entries.push(RouteEntry {
                    route_id: e.route_id,
                    method_mask: e.method_mask,
                    host_id,
                    _pad: u16::from(e.is_prefix),
                });
            }

            root_builder.insert(pat, entry_start, count as u8, has_prefix);
            i = j;
        }

        let catch_all_start = if catch_all_entries.is_empty() {
            ARENA_NONE
        } else {
            if route_entries.len() + catch_all_entries.len() > ARENA_NONE as usize {
                return Err(RouterError::InvalidRoute {
                    detail: format!(
                        "listener {listener_id} exceeds maximum {} route entries",
                        ARENA_NONE
                    ),
                });
            }
            route_entries.len() as u16
        };
        let catch_all_count = catch_all_entries.len() as u16;
        for e in &catch_all_entries {
            let host_id = intern_host(e.host, &mut hosts)?;
            route_entries.push(RouteEntry {
                route_id: e.route_id,
                method_mask: e.method_mask,
                host_id,
                _pad: u16::from(e.is_prefix),
            });
        }

        root_builder.normalize_chunk_lengths();
        let mut nodes = Vec::new();
        let mut queue = VecDeque::new();

        nodes.push(ArenaNode {
            chunk: 0,
            children_start: 0,
            entry_start: root_builder.entry_start,
            len: 0,
            children_count: 0,
            entry_count: root_builder.entry_count,
            flags: u8::from(root_builder.has_prefix),
        });
        queue.push_back((root_builder, 0usize));

        while let Some((parent_b, parent_idx)) = queue.pop_front() {
            if parent_b.children.is_empty() {
                continue;
            }

            let count = parent_b.children.len();
            if count > u8::MAX as usize {
                return Err(RouterError::InvalidRoute {
                    detail: format!(
                        "radix node on listener {listener_id} has {count} children (max {})",
                        u8::MAX
                    ),
                });
            }
            let start = nodes.len();
            if start + count > u16::MAX as usize {
                return Err(RouterError::InvalidRoute {
                    detail: format!(
                        "listener {listener_id} exceeds maximum {} radix nodes",
                        u16::MAX
                    ),
                });
            }
            nodes[parent_idx].children_start = start as u16;
            nodes[parent_idx].children_count = count as u8;

            for child_b in &parent_b.children {
                let mut buf = [0u8; 8];
                let b = child_b.prefix.as_bytes();
                let copy_len = b.len().min(8);
                buf[..copy_len].copy_from_slice(&b[..copy_len]);

                nodes.push(ArenaNode {
                    chunk: u64::from_le_bytes(buf),
                    children_start: 0,
                    entry_start: child_b.entry_start,
                    len: copy_len as u8,
                    children_count: 0,
                    entry_count: child_b.entry_count,
                    flags: u8::from(child_b.has_prefix),
                });
            }

            for (idx_offset, child_b) in parent_b.children.into_iter().enumerate() {
                queue.push_back((child_b, start + idx_offset));
            }
        }

        let nodes_offset = std::mem::size_of::<ArenaMeta>();
        let entries_offset = nodes_offset + nodes.len() * std::mem::size_of::<ArenaNode>();
        let total_required =
            entries_offset + route_entries.len() * std::mem::size_of::<RouteEntry>();

        let pages = total_required.div_ceil(ARENA_PAGE_SIZE).max(1);
        let capacity = pages * ARENA_PAGE_SIZE;

        let layout = Layout::from_size_align(capacity, ARENA_PAGE_SIZE)
            .expect("RouteArena page layout must succeed");
        // SAFETY: `capacity >= ARENA_PAGE_SIZE > 0` and `ARENA_PAGE_SIZE` is a power of two.
        let raw_ptr = unsafe { alloc_zeroed(layout) };
        let ptr = NonNull::new(raw_ptr).expect("RouteArena allocation failed");

        let header = ArenaMeta {
            listener_id,
            node_count: nodes.len() as u16,
            entry_count: route_entries.len() as u16,
            catch_all_start,
            catch_all_count,
            nodes_offset: nodes_offset as u32,
            entries_offset: entries_offset as u32,
            _pad1: [0; 44],
        };

        // SAFETY: `base` is 4096-byte aligned with `capacity >= total_required`; offsets 0,
        // `nodes_offset` (64B, 16B-aligned), and `entries_offset` (8B-aligned) are non-overlapping.
        unsafe {
            let base = ptr.as_ptr();
            std::ptr::write(base as *mut ArenaMeta, header);
            if !nodes.is_empty() {
                std::ptr::copy_nonoverlapping(
                    nodes.as_ptr(),
                    base.add(nodes_offset) as *mut ArenaNode,
                    nodes.len(),
                );
            }
            if !route_entries.is_empty() {
                std::ptr::copy_nonoverlapping(
                    route_entries.as_ptr(),
                    base.add(entries_offset) as *mut RouteEntry,
                    route_entries.len(),
                );
            }
        }

        let host_table = HostTable::from_patterns(&hosts);

        Ok(Self {
            ptr,
            capacity,
            host_table,
        })
    }

    #[inline(always)]
    pub(crate) fn header(&self) -> &ArenaMeta {
        // SAFETY: Offset 0 is 4096-byte aligned (>= 64) and initialized with `ArenaMeta` in `build`.
        unsafe { &*(self.ptr.as_ptr() as *const ArenaMeta) }
    }

    #[inline(always)]
    pub(crate) fn host_table(&self) -> &HostTable {
        &self.host_table
    }

    #[inline(always)]
    pub(crate) fn nodes(&self) -> &[ArenaNode] {
        let h = self.header();
        if h.node_count == 0 {
            return &[];
        }
        // SAFETY: `nodes_offset` (64) is 16-byte aligned and holds `node_count` initialized `ArenaNode`s.
        unsafe {
            std::slice::from_raw_parts(
                self.ptr.as_ptr().add(h.nodes_offset as usize) as *const ArenaNode,
                h.node_count as usize,
            )
        }
    }

    #[inline(always)]
    pub(crate) fn entries(&self) -> &[RouteEntry] {
        let h = self.header();
        if h.entry_count == 0 {
            return &[];
        }
        // SAFETY: `entries_offset` is 8-byte aligned and holds `entry_count` initialized `RouteEntry` items.
        unsafe {
            std::slice::from_raw_parts(
                self.ptr.as_ptr().add(h.entries_offset as usize) as *const RouteEntry,
                h.entry_count as usize,
            )
        }
    }

    #[inline(always)]
    pub(crate) fn catch_all_entries(&self) -> &[RouteEntry] {
        let h = self.header();
        if h.catch_all_count == 0 || h.catch_all_start == ARENA_NONE {
            return &[];
        }
        let all = self.entries();
        let start = h.catch_all_start as usize;
        let end = (start + h.catch_all_count as usize).min(all.len());
        &all[start..end]
    }

    #[inline(always)]
    pub(crate) fn node_entries(&self, entry_start: u16, entry_count: u8) -> &[RouteEntry] {
        if entry_start == ARENA_NONE || entry_count == 0 {
            return &[];
        }
        let all = self.entries();
        let start = entry_start as usize;
        let end = (start + entry_count as usize).min(all.len());
        &all[start..end]
    }

    #[inline]
    pub(crate) fn match_path(&self, path: &str, out: &mut [(u16, u8, bool); 32]) -> usize {
        let nodes = self.nodes();
        if nodes.is_empty() {
            return 0;
        }
        crate::path::prefetch_l1_keep(nodes.as_ptr() as *const u8);

        let mut count = 0;
        let mut current_idx = 0;
        let mut remaining = path.as_bytes();

        if nodes[0].entry_start != ARENA_NONE && nodes[0].entry_count > 0 {
            let is_exact = remaining.is_empty();
            if is_exact || (nodes[0].flags & 0x01) != 0 {
                out[count] = (nodes[0].entry_start, nodes[0].entry_count, is_exact);
                count += 1;
            }
        }

        while !remaining.is_empty() {
            let node = &nodes[current_idx];
            let start = node.children_start as usize;
            let c_count = node.children_count as usize;
            if c_count == 0 {
                break;
            }

            let chunk = read_chunk_u64(remaining);
            let rem_len = remaining.len();
            let mut matched_child = None;

            for (offset, child) in nodes[start..start + c_count].iter().enumerate() {
                let clen = child.len as usize;
                if rem_len >= clen && ((chunk ^ child.chunk) & LEN_MASKS[clen]) == 0 {
                    matched_child = Some(start + offset);
                    break;
                }
            }

            let Some(child_idx) = matched_child else {
                break;
            };

            let child = &nodes[child_idx];
            remaining = &remaining[child.len as usize..];
            current_idx = child_idx;

            if child.entry_start != ARENA_NONE && child.entry_count > 0 && count < out.len() {
                let is_exact = remaining.is_empty();
                if is_exact || (child.flags & 0x01) != 0 {
                    out[count] = (child.entry_start, child.entry_count, is_exact);
                    count += 1;
                }
            }
        }

        count
    }

    #[inline]
    #[allow(clippy::type_complexity)]
    pub(crate) fn match_grpc(
        &self,
        service: &str,
        method: Option<&str>,
    ) -> (Option<(u16, u8)>, Option<(u16, u8)>) {
        let nodes = self.nodes();
        if nodes.is_empty() {
            return (None, None);
        }
        crate::path::prefetch_l1_keep(nodes.as_ptr() as *const u8);

        let svc_cands = walk_exact_segments(nodes, &[service.as_bytes()]).and_then(|idx| {
            let n = &nodes[idx];
            (n.entry_start != ARENA_NONE && n.entry_count > 0)
                .then_some((n.entry_start, n.entry_count))
        });

        let method_cands = method.and_then(|m| {
            walk_exact_segments(nodes, &[service.as_bytes(), b"/", m.as_bytes()]).and_then(|idx| {
                let n = &nodes[idx];
                (n.entry_start != ARENA_NONE && n.entry_count > 0)
                    .then_some((n.entry_start, n.entry_count))
            })
        });

        (method_cands, svc_cands)
    }
}

#[inline(always)]
fn read_chunk_from_segments(
    segs: &[&[u8]],
    mut seg_idx: usize,
    mut seg_off: usize,
) -> (u64, usize) {
    let mut buf = [0u8; 8];
    let mut filled = 0;
    while filled < 8 && seg_idx < segs.len() {
        let seg = segs[seg_idx];
        let avail = seg.len().saturating_sub(seg_off);
        if avail == 0 {
            seg_idx += 1;
            seg_off = 0;
            continue;
        }
        let take = avail.min(8 - filled);
        buf[filled..filled + take].copy_from_slice(&seg[seg_off..seg_off + take]);
        filled += take;
        seg_off += take;
    }
    (u64::from_le_bytes(buf), filled)
}

#[inline(always)]
fn walk_exact_segments(nodes: &[ArenaNode], segs: &[&[u8]]) -> Option<usize> {
    let total_len: usize = segs.iter().map(|s| s.len()).sum();
    let mut current_idx = 0;
    let mut consumed = 0usize;
    let mut seg_idx = 0usize;
    let mut seg_off = 0usize;

    while consumed < total_len {
        let node = &nodes[current_idx];
        let start = node.children_start as usize;
        let c_count = node.children_count as usize;
        if c_count == 0 {
            return None;
        }

        let (chunk, rem_avail) = read_chunk_from_segments(segs, seg_idx, seg_off);
        let avail = rem_avail.min(total_len - consumed);
        let mut matched_child = None;

        for (offset, child) in nodes[start..start + c_count].iter().enumerate() {
            let clen = child.len as usize;
            if avail >= clen && ((chunk ^ child.chunk) & LEN_MASKS[clen]) == 0 {
                matched_child = Some(start + offset);
                break;
            }
        }

        let child_idx = matched_child?;
        let step = nodes[child_idx].len as usize;
        consumed += step;
        let mut left = step;
        while left > 0 && seg_idx < segs.len() {
            let avail_in_seg = segs[seg_idx].len() - seg_off;
            if left < avail_in_seg {
                seg_off += left;
                left = 0;
            } else {
                left -= avail_in_seg;
                seg_idx += 1;
                seg_off = 0;
            }
        }
        current_idx = child_idx;
    }
    Some(current_idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::HostBlocks;

    #[test]
    fn build_and_match() {
        let entries = vec![
            ArenaRouteEntry {
                pattern: "/healthz",
                route_id: 1,
                method_mask: 0xFFFF,
                host: HostPattern::compile(None),
                specificity: 0,
                is_prefix: false,
                is_catch_all: false,
            },
            ArenaRouteEntry {
                pattern: "/api/v1",
                route_id: 2,
                method_mask: 0xFFFF,
                host: HostPattern::compile(Some("api.velda.io")),
                specificity: 2,
                is_prefix: true,
                is_catch_all: false,
            },
        ];

        let arena = RouteArena::build(42, entries).unwrap();
        assert_eq!((arena.ptr.as_ptr() as usize) % ARENA_PAGE_SIZE, 0);
        assert_eq!(arena.capacity % ARENA_PAGE_SIZE, 0);
        assert_eq!(arena.header().listener_id, 42);
        assert_eq!(arena.host_table().patterns().len(), 1);

        let mut buf = [(0u16, 0u8, false); 32];
        let n = arena.match_path("/api/v1/users", &mut buf);
        assert_eq!(n, 1);
        let cands = arena.node_entries(buf[0].0, buf[0].1);
        assert_eq!(cands[0].route_id, 2);
        assert!(
            arena
                .host_table()
                .matches(cands[0].host_id, &HostBlocks::parse("api.velda.io"))
        );

        let cloned = arena.clone();
        assert_eq!(cloned.header().listener_id, 42);
        assert_eq!(cloned.entries(), arena.entries());
    }

    #[test]
    fn candidate_overflow() {
        let entries: Vec<ArenaRouteEntry<'_>> = (0..256)
            .map(|i| ArenaRouteEntry {
                pattern: "/api",
                route_id: i as u16,
                method_mask: 0xFFFF,
                host: None,
                specificity: 0,
                is_prefix: true,
                is_catch_all: false,
            })
            .collect();

        let err = RouteArena::build(7, entries).unwrap_err();
        assert!(matches!(err, RouterError::InvalidRoute { .. }));
    }
}
