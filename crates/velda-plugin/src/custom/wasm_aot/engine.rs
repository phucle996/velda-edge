use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use bytes::Bytes;
use http::StatusCode;
use http::header::{HeaderName, HeaderValue};
use rustc_hash::FxHashMap;
use velda_core::{Action, Body, HeaderWorkspace, HttpMethod, L7Response};
use wasmtime::{
    Caller, Config, Engine, Instance, Linker, Memory, Module, OptLevel, ResourceLimiter, Store,
    TypedFunc,
};

use super::config::CustomFailMode;
use super::meta::{BodyMode, HeaderMode, VELDA_META_SECTION, VeldaMeta, validate_wasm_binary};
use crate::error::PluginError;

pub const CWASM_MAGIC: [u8; 4] = *b"VLDC";
pub const CWASM_HEADER_LEN: usize = 4 + VeldaMeta::ENCODED_LEN;
pub const CTX_HEADER_LEN: usize = 64;
pub const META_SCRATCH_LEN: usize = 4096;
pub const MIN_MUT_LOG_LEN: usize = 4096;

pub const PHASE_PRE_ROUTE: u32 = 0;
pub const PHASE_PRE_UPSTREAM: u32 = 1;
pub const PHASE_POST_RESPONSE: u32 = 2;

pub const ACTION_CONTINUE: i32 = 0;
pub const ACTION_RESPOND: i32 = 1;
pub const ACTION_REJECT: i32 = 2;

pub const OP_HEADER_SET: u8 = 1;
pub const OP_HEADER_DEL: u8 = 2;
pub const OP_BODY_SET: u8 = 3;
pub const OP_RESPOND: u8 = 4;
pub const OP_REJECT: u8 = 5;
pub const OP_SET_STATUS: u8 = 6;

const MAX_SIM_LOGS: usize = 64;
const MAX_SIM_LOG_BYTES: usize = 512;

static NEXT_PLUGIN_UID: AtomicU64 = AtomicU64::new(1);
static AOT_ENGINE: OnceLock<Engine> = OnceLock::new();

#[inline]
pub fn next_plugin_uid() -> u64 {
    NEXT_PLUGIN_UID.fetch_add(1, Ordering::Relaxed)
}

pub fn aot_engine() -> &'static Engine {
    AOT_ENGINE.get_or_init(|| {
        let mut cfg = Config::new();
        cfg.consume_fuel(true);
        cfg.cranelift_opt_level(OptLevel::Speed);
        cfg.wasm_gc(false);
        cfg.wasm_multi_memory(false);
        cfg.wasm_memory64(false);
        Engine::new(&cfg).expect("wasmtime AOT engine initialization failed")
    })
}

pub fn precompile_wasm_to_vldc(wasm: &[u8]) -> Result<(VeldaMeta, Vec<u8>), PluginError> {
    let validated = validate_wasm_binary(wasm)?;
    let cwasm = aot_engine()
        .precompile_module(wasm)
        .map_err(|e| PluginError::Config(format!("Wasmtime AOT precompile failed: {e}")))?;

    let mut out = Vec::with_capacity(CWASM_HEADER_LEN + cwasm.len());
    out.extend_from_slice(&CWASM_MAGIC);
    out.extend_from_slice(&validated.meta.encode());
    out.extend_from_slice(&cwasm);
    Ok((validated.meta, out))
}

pub fn load_vldc_bytes(vldc: &[u8]) -> Result<(VeldaMeta, Module), PluginError> {
    if vldc.len() <= CWASM_HEADER_LEN || vldc[0..4] != CWASM_MAGIC {
        return Err(PluginError::Config(format!(
            "Invalid .cwasm artifact header (expected VLDC + {VELDA_META_SECTION})"
        )));
    }
    let meta = VeldaMeta::decode(&vldc[4..CWASM_HEADER_LEN])?;
    // SAFETY: `.cwasm` artifacts are precompiled exclusively by our trusted `velda-sync` /
    // `precompile_wasm_to_vldc` pipeline after SHA-256 verification and import allowlist checks.
    let module = unsafe { Module::deserialize(aot_engine(), &vldc[CWASM_HEADER_LEN..]) }
        .map_err(|e| PluginError::Config(format!("Failed to deserialize AOT .cwasm: {e}")))?;
    Ok((meta, module))
}

pub fn load_vldc_file(path: &Path) -> Result<(VeldaMeta, Module), PluginError> {
    let bytes = std::fs::read(path).map_err(|e| {
        PluginError::Config(format!(
            "Failed to read precompiled AOT artifact '{}': {e}",
            path.display()
        ))
    })?;
    load_vldc_bytes(&bytes)
}

#[inline]
pub fn current_arch_tag() -> &'static str {
    std::env::consts::ARCH
}

struct FixedMemoryLimiter {
    initialized: bool,
}

impl ResourceLimiter for FixedMemoryLimiter {
    fn memory_growing(
        &mut self,
        current: usize,
        _desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if !self.initialized && current == 0 {
            self.initialized = true;
            return Ok(true);
        }
        Ok(false)
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(current == 0 && desired <= 1024)
    }
}

pub struct HostState {
    meta: VeldaMeta,
    params: Arc<BTreeMap<String, String>>,
    headers_ptr: *mut HeaderWorkspace,
    capture_logs: bool,
    logs: Vec<String>,
    limiter: FixedMemoryLimiter,
}

struct HeadersPtrGuard<'a> {
    store: &'a mut Store<HostState>,
}

impl Drop for HeadersPtrGuard<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        self.store.data_mut().headers_ptr = std::ptr::null_mut();
    }
}

fn build_linker() -> Result<Linker<HostState>, PluginError> {
    let mut linker = Linker::new(aot_engine());

    linker
        .func_wrap(
            "velda",
            "header_get",
            |mut caller: Caller<'_, HostState>,
             name_ptr: u32,
             name_len: u32,
             out_ptr: u32,
             out_cap: u32|
             -> i32 {
                let mode = caller.data().meta.header_mode;
                if mode == HeaderMode::None {
                    return -2;
                }
                let hdrs_ptr = caller.data().headers_ptr;
                if hdrs_ptr.is_null() {
                    return -2;
                }
                let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return -3;
                };
                let data = mem.data(&caller);
                let n_start = name_ptr as usize;
                let n_end = n_start.saturating_add(name_len as usize);
                let Some(name_slice) = data.get(n_start..n_end) else {
                    return -3;
                };
                let Ok(name_str) = std::str::from_utf8(name_slice) else {
                    return -1;
                };
                let mut name_buf = [0u8; 128];
                if name_str.len() > name_buf.len() {
                    return -1;
                }
                for (i, b) in name_str.bytes().enumerate() {
                    name_buf[i] = b.to_ascii_lowercase();
                }
                let Ok(lower_str) = std::str::from_utf8(&name_buf[..name_str.len()]) else {
                    return -1;
                };
                // SAFETY: `headers_ptr` points to the active request/response `HeaderWorkspace`
                // for the duration of this synchronous `velda_handle` invocation and is cleared on exit.
                let val_bytes = unsafe { &*hdrs_ptr }
                    .get(lower_str)
                    .map(|v| v.as_bytes().to_vec());
                let Some(val) = val_bytes else {
                    return -1;
                };
                let copy_len = val.len().min(out_cap as usize);
                let o_start = out_ptr as usize;
                let o_end = o_start.saturating_add(copy_len);
                let Some(dst) = mem.data_mut(&mut caller).get_mut(o_start..o_end) else {
                    return -3;
                };
                dst.copy_from_slice(&val[..copy_len]);
                copy_len as i32
            },
        )
        .map_err(|e| PluginError::Config(format!("Failed to bind velda::header_get: {e}")))?;

    linker
        .func_wrap(
            "velda",
            "header_set",
            |mut caller: Caller<'_, HostState>,
             name_ptr: u32,
             name_len: u32,
             val_ptr: u32,
             val_len: u32|
             -> i32 {
                if caller.data().meta.header_mode != HeaderMode::RefMut {
                    return -2;
                }
                let hdrs_ptr = caller.data().headers_ptr;
                if hdrs_ptr.is_null() {
                    return -2;
                }
                let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return -3;
                };
                let data = mem.data(&caller);
                let Some(name_slice) = data
                    .get(name_ptr as usize..(name_ptr as usize).saturating_add(name_len as usize))
                else {
                    return -3;
                };
                let Some(val_slice) =
                    data.get(val_ptr as usize..(val_ptr as usize).saturating_add(val_len as usize))
                else {
                    return -3;
                };
                let Ok(name) = HeaderName::from_bytes(name_slice) else {
                    return -4;
                };
                let Ok(val) = HeaderValue::from_bytes(val_slice) else {
                    return -4;
                };
                // SAFETY: `headers_ptr` uniquely borrows the active `HeaderWorkspace` during this synchronous call.
                unsafe { &mut *hdrs_ptr }.insert(name, val);
                0
            },
        )
        .map_err(|e| PluginError::Config(format!("Failed to bind velda::header_set: {e}")))?;

    linker
        .func_wrap(
            "velda",
            "header_del",
            |mut caller: Caller<'_, HostState>, name_ptr: u32, name_len: u32| -> i32 {
                if caller.data().meta.header_mode != HeaderMode::RefMut {
                    return -2;
                }
                let hdrs_ptr = caller.data().headers_ptr;
                if hdrs_ptr.is_null() {
                    return -2;
                }
                let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return -3;
                };
                let data = mem.data(&caller);
                let Some(name_slice) = data
                    .get(name_ptr as usize..(name_ptr as usize).saturating_add(name_len as usize))
                else {
                    return -3;
                };
                let Ok(name) = HeaderName::from_bytes(name_slice) else {
                    return -4;
                };
                // SAFETY: `headers_ptr` uniquely borrows the active `HeaderWorkspace` during this synchronous call.
                unsafe { &mut *hdrs_ptr }.remove(&name);
                0
            },
        )
        .map_err(|e| PluginError::Config(format!("Failed to bind velda::header_del: {e}")))?;

    linker
        .func_wrap(
            "velda",
            "param_get",
            |mut caller: Caller<'_, HostState>,
             key_ptr: u32,
             key_len: u32,
             out_ptr: u32,
             out_cap: u32|
             -> i32 {
                let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return -3;
                };
                let key = {
                    let data = mem.data(&caller);
                    let Some(k_slice) = data
                        .get(key_ptr as usize..(key_ptr as usize).saturating_add(key_len as usize))
                    else {
                        return -3;
                    };
                    let Ok(k_str) = std::str::from_utf8(k_slice) else {
                        return -1;
                    };
                    caller.data().params.get(k_str).cloned()
                };
                let Some(val) = key else {
                    return -1;
                };
                let bytes = val.as_bytes();
                let copy_len = bytes.len().min(out_cap as usize);
                let Some(dst) = mem
                    .data_mut(&mut caller)
                    .get_mut(out_ptr as usize..(out_ptr as usize).saturating_add(copy_len))
                else {
                    return -3;
                };
                dst.copy_from_slice(&bytes[..copy_len]);
                copy_len as i32
            },
        )
        .map_err(|e| PluginError::Config(format!("Failed to bind velda::param_get: {e}")))?;

    linker
        .func_wrap(
            "velda",
            "log",
            |mut caller: Caller<'_, HostState>, level: u32, msg_ptr: u32, msg_len: u32| {
                if !caller.data().capture_logs || caller.data().logs.len() >= MAX_SIM_LOGS {
                    return;
                }
                let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return;
                };
                let msg = {
                    let data = mem.data(&caller);
                    let len = (msg_len as usize).min(MAX_SIM_LOG_BYTES);
                    let Some(slice) =
                        data.get(msg_ptr as usize..(msg_ptr as usize).saturating_add(len))
                    else {
                        return;
                    };
                    let lvl = match level {
                        0 => "DEBUG",
                        1 => "INFO",
                        2 => "WARN",
                        _ => "ERROR",
                    };
                    format!("[{lvl}] {}", String::from_utf8_lossy(slice))
                };
                caller.data_mut().logs.push(msg);
            },
        )
        .map_err(|e| PluginError::Config(format!("Failed to bind velda::log: {e}")))?;

    Ok(linker)
}

pub struct WarmSlot {
    store: Store<HostState>,
    memory: Memory,
    handle_fn: TypedFunc<u32, i32>,
    arena_ptr: usize,
    arena_len: usize,
    header_off: usize,
    body_off: usize,
    mut_log_off: usize,
    mut_log_cap: usize,
    prev_meta_len: usize,
    prev_header_len: usize,
    prev_body_len: usize,
    prev_mut_len: usize,
}

impl WarmSlot {
    pub fn new(
        module: &Module,
        meta: VeldaMeta,
        params: Arc<BTreeMap<String, String>>,
        capture_logs: bool,
    ) -> Result<Self, PluginError> {
        let linker = build_linker()?;
        let state = HostState {
            meta,
            params,
            headers_ptr: std::ptr::null_mut(),
            capture_logs,
            logs: Vec::new(),
            limiter: FixedMemoryLimiter { initialized: false },
        };
        let mut store = Store::new(aot_engine(), state);
        store.limiter(|s| &mut s.limiter);
        store
            .set_fuel(1_000_000)
            .map_err(|e| PluginError::Config(format!("Failed to initialize fuel: {e}")))?;

        let instance: Instance = linker
            .instantiate(&mut store, module)
            .map_err(|e| PluginError::Config(format!("Wasm instantiation failed: {e}")))?;

        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or_else(|| PluginError::Config("Wasm module missing 'memory' export".into()))?;
        let arena_ptr_fn = instance
            .get_typed_func::<(), u32>(&mut store, "velda_arena_ptr")
            .map_err(|e| PluginError::Config(format!("Invalid velda_arena_ptr export: {e}")))?;
        let arena_len_fn = instance
            .get_typed_func::<(), u32>(&mut store, "velda_arena_len")
            .map_err(|e| PluginError::Config(format!("Invalid velda_arena_len export: {e}")))?;
        let handle_fn = instance
            .get_typed_func::<u32, i32>(&mut store, "velda_handle")
            .map_err(|e| PluginError::Config(format!("Invalid velda_handle export: {e}")))?;

        let arena_ptr = arena_ptr_fn
            .call(&mut store, ())
            .map_err(|e| PluginError::Config(format!("velda_arena_ptr trap: {e}")))?
            as usize;
        let arena_len = arena_len_fn
            .call(&mut store, ())
            .map_err(|e| PluginError::Config(format!("velda_arena_len trap: {e}")))?
            as usize;

        let min_needed = meta.min_arena_bytes();
        let mem_bytes = memory.data_size(&store);
        if arena_len < min_needed || arena_ptr.saturating_add(arena_len) > mem_bytes {
            return Err(PluginError::Config(format!(
                "Wasm arena bounds invalid: ptr={arena_ptr} len={arena_len} min_needed={min_needed} mem_bytes={mem_bytes}"
            )));
        }

        // Pre-commit & first-touch every 4 KiB page on the owning core at warm time so
        // the hot path incurs zero minor page faults regardless of payload size.
        let mem_data = memory.data_mut(&mut store);
        let mut page = 0usize;
        while page < mem_data.len() {
            // SAFETY: `page < mem_data.len()`, reading and writing back the exact byte forces
            // physical page commitment without mutating initialized static data.
            unsafe {
                let p = mem_data.as_mut_ptr().add(page);
                let b = std::ptr::read_volatile(p);
                std::ptr::write_volatile(p, b);
            }
            page += 4096;
        }

        let header_off = CTX_HEADER_LEN + META_SCRATCH_LEN;
        let body_off = header_off + meta.header_max_bytes as usize;
        let mut_log_off = body_off + meta.body_max_bytes as usize;
        let mut_log_cap = arena_len - mut_log_off;

        Ok(Self {
            store,
            memory,
            handle_fn,
            arena_ptr,
            arena_len,
            header_off,
            body_off,
            mut_log_off,
            mut_log_cap,
            prev_meta_len: 0,
            prev_header_len: 0,
            prev_body_len: 0,
            prev_mut_len: 0,
        })
    }

    pub fn memory_bytes(&self) -> usize {
        self.memory.data_size(&self.store)
    }
}

struct CoreSlotSet {
    slots: Vec<WarmSlot>,
    max_slots: usize,
}

thread_local! {
    static LOCAL_SLOT_POOL: RefCell<FxHashMap<u64, CoreSlotSet>> = RefCell::new(FxHashMap::default());
}

pub fn prewarm_slots_on_current_core(
    plugin_uid: u64,
    module: &Module,
    meta: VeldaMeta,
    params: &Arc<BTreeMap<String, String>>,
    count: usize,
) -> Result<(), PluginError> {
    let target = count.clamp(1, 8);
    let mut built = Vec::with_capacity(target);
    for _ in 0..target {
        built.push(WarmSlot::new(module, meta, Arc::clone(params), false)?);
    }
    LOCAL_SLOT_POOL.with(|cell| {
        let mut map = cell.borrow_mut();
        map.insert(
            plugin_uid,
            CoreSlotSet {
                slots: built,
                max_slots: target.max(2),
            },
        );
    });
    Ok(())
}

fn acquire_slot(
    plugin_uid: u64,
    module: &Module,
    meta: VeldaMeta,
    params: &Arc<BTreeMap<String, String>>,
    max_slots: usize,
    capture_logs: bool,
) -> Result<WarmSlot, PluginError> {
    if !capture_logs {
        let cached = LOCAL_SLOT_POOL.with(|cell| {
            let mut map = cell.borrow_mut();
            map.get_mut(&plugin_uid).and_then(|set| set.slots.pop())
        });
        if let Some(slot) = cached {
            return Ok(slot);
        }
    }
    let _ = max_slots;
    WarmSlot::new(module, meta, Arc::clone(params), capture_logs)
}

fn release_slot(plugin_uid: u64, slot: WarmSlot, max_slots: usize) {
    LOCAL_SLOT_POOL.with(|cell| {
        let mut map = cell.borrow_mut();
        let entry = map.entry(plugin_uid).or_insert_with(|| CoreSlotSet {
            slots: Vec::with_capacity(max_slots),
            max_slots,
        });
        if entry.slots.len() < entry.max_slots {
            entry.slots.push(slot);
        }
    });
}

#[derive(Debug)]
pub struct ExecutionOutcome {
    pub action: Action,
    pub fuel_used: u64,
    pub trapped: Option<String>,
    pub logs: Vec<String>,
    pub memory_bytes: usize,
}

#[inline(always)]
fn put_u32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

#[inline(always)]
fn get_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline(always)]
fn get_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn encode_flat_header_table(headers: &HeaderWorkspace, dst: &mut [u8]) -> Option<usize> {
    let count = headers.len();
    let tags = headers.tags_raw();
    let tags_aligned = (count + 3) & !3;
    let entries_off = 8 + tags_aligned;
    let pool_off = entries_off + count * 12;
    if pool_off > dst.len() {
        return None;
    }

    put_u32(dst, 0, count as u32);
    put_u32(dst, 4, pool_off as u32);
    dst[8..8 + count].copy_from_slice(&tags[..count]);
    if tags_aligned > count {
        dst[8 + count..8 + tags_aligned].fill(0);
    }

    let mut cursor = pool_off;
    for (idx, (name, value)) in headers.iter().enumerate() {
        let nb = name.as_str().as_bytes();
        let vb = value.as_bytes();
        let needed = nb.len() + vb.len();
        if cursor + needed > dst.len()
            || nb.len() > u16::MAX as usize
            || vb.len() > u16::MAX as usize
        {
            return None;
        }
        let n_off = cursor as u32;
        dst[cursor..cursor + nb.len()].copy_from_slice(nb);
        cursor += nb.len();
        let v_off = cursor as u32;
        dst[cursor..cursor + vb.len()].copy_from_slice(vb);
        cursor += vb.len();

        let e_off = entries_off + idx * 12;
        put_u32(dst, e_off, n_off);
        put_u32(dst, e_off + 4, v_off);
        dst[e_off + 8..e_off + 10].copy_from_slice(&(nb.len() as u16).to_le_bytes());
        dst[e_off + 10..e_off + 12].copy_from_slice(&(vb.len() as u16).to_le_bytes());
    }
    Some(cursor)
}

#[allow(clippy::too_many_arguments)]
pub fn execute_custom_wasm(
    plugin_uid: u64,
    module: &Module,
    meta: VeldaMeta,
    params: &Arc<BTreeMap<String, String>>,
    fuel_limit: u64,
    fail_mode: CustomFailMode,
    max_slots: usize,
    phase: u32,
    method: HttpMethod,
    status: u16,
    path: &[u8],
    query: &[u8],
    client_ip: &[u8],
    headers: &mut HeaderWorkspace,
    body: &mut Body,
    mut out_status: Option<&mut StatusCode>,
    capture_logs: bool,
) -> ExecutionOutcome {
    if meta.body_mode.is_clone() && body.len() > meta.body_max_bytes as usize {
        return ExecutionOutcome {
            action: if phase == PHASE_POST_RESPONSE {
                Action::Continue
            } else {
                Action::Respond(L7Response::from_bytes(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    Bytes::from_static(b"Payload Too Large"),
                ))
            },
            fuel_used: 0,
            trapped: Some(format!(
                "Body size {} exceeds #velda.body.clone* limit {}",
                body.len(),
                meta.body_max_bytes
            )),
            logs: Vec::new(),
            memory_bytes: 0,
        };
    }

    let mut slot = match acquire_slot(plugin_uid, module, meta, params, max_slots, capture_logs) {
        Ok(s) => s,
        Err(e) => {
            return ExecutionOutcome {
                action: fail_action(fail_mode, phase),
                fuel_used: 0,
                trapped: Some(e.to_string()),
                logs: Vec::new(),
                memory_bytes: 0,
            };
        }
    };

    let memory_bytes = slot.memory_bytes();
    let arena_ptr = slot.arena_ptr;
    let arena_len = slot.arena_len;
    let header_off = slot.header_off;
    let body_off = slot.body_off;
    let mut_log_off = slot.mut_log_off;
    let mut_log_cap = slot.mut_log_cap;

    let mut hdr_overflow = false;
    {
        let arena = &mut slot.memory.data_mut(&mut slot.store)[arena_ptr..arena_ptr + arena_len];

        // 1. Write meta scratch (path, query, client_ip) + Differential Overwrite
        let mut m_cur = CTX_HEADER_LEN;
        let m_limit = CTX_HEADER_LEN + META_SCRATCH_LEN;
        let path_len = path.len().min(m_limit - m_cur);
        let path_off = m_cur;
        arena[path_off..path_off + path_len].copy_from_slice(&path[..path_len]);
        m_cur += path_len;

        let query_len = query.len().min(m_limit - m_cur);
        let query_off = m_cur;
        arena[query_off..query_off + query_len].copy_from_slice(&query[..query_len]);
        m_cur += query_len;

        let ip_len = client_ip.len().min(m_limit - m_cur);
        let ip_off = m_cur;
        arena[ip_off..ip_off + ip_len].copy_from_slice(&client_ip[..ip_len]);
        m_cur += ip_len;

        let curr_meta_len = m_cur - CTX_HEADER_LEN;
        if curr_meta_len < slot.prev_meta_len {
            arena[CTX_HEADER_LEN + curr_meta_len..CTX_HEADER_LEN + slot.prev_meta_len].fill(0);
        }
        slot.prev_meta_len = curr_meta_len;

        // 2. Write Flat 32-bit Header Table (if clone/clone_mut) + Differential Overwrite
        let curr_header_len = if meta.header_mode.is_clone() {
            let hdr_slice = &mut arena[header_off..header_off + meta.header_max_bytes as usize];
            match encode_flat_header_table(headers, hdr_slice) {
                Some(written) => {
                    if written < slot.prev_header_len {
                        hdr_slice[written..slot.prev_header_len].fill(0);
                    }
                    slot.prev_header_len = written;
                    written
                }
                None => {
                    hdr_overflow = true;
                    0
                }
            }
        } else {
            0
        };

        // 3. Write Body slice (if clone/clone_mut) + Differential Overwrite
        let curr_body_len = if !hdr_overflow && meta.body_mode.is_clone() {
            let b_slice = body.as_slice();
            let dst = &mut arena[body_off..body_off + meta.body_max_bytes as usize];
            dst[..b_slice.len()].copy_from_slice(b_slice);
            if b_slice.len() < slot.prev_body_len {
                dst[b_slice.len()..slot.prev_body_len].fill(0);
            }
            slot.prev_body_len = b_slice.len();
            b_slice.len()
        } else {
            0
        };

        // 4. Wipe previous mutation log tail
        if slot.prev_mut_len > 0 {
            let clear_len = slot.prev_mut_len.min(mut_log_cap);
            arena[mut_log_off..mut_log_off + clear_len].fill(0);
            slot.prev_mut_len = 0;
        }

        // 5. Populate 64-byte CTX_HEADER (1 cache line)
        put_u32(arena, 0, phase);
        put_u32(arena, 4, method as u32);
        put_u32(arena, 8, status as u32);
        put_u32(arena, 12, (arena_ptr + path_off) as u32);
        put_u32(arena, 16, path_len as u32);
        put_u32(arena, 20, (arena_ptr + query_off) as u32);
        put_u32(arena, 24, query_len as u32);
        put_u32(arena, 28, (arena_ptr + ip_off) as u32);
        put_u32(arena, 32, ip_len as u32);
        put_u32(
            arena,
            36,
            if meta.header_mode.is_clone() {
                (arena_ptr + header_off) as u32
            } else {
                0
            },
        );
        put_u32(arena, 40, curr_header_len as u32);
        put_u32(
            arena,
            44,
            if meta.body_mode.is_clone() {
                (arena_ptr + body_off) as u32
            } else {
                0
            },
        );
        put_u32(arena, 48, curr_body_len as u32);
        put_u32(arena, 52, (arena_ptr + mut_log_off) as u32);
        put_u32(arena, 56, mut_log_cap as u32);
        put_u32(arena, 60, 0);
    }

    if hdr_overflow {
        if !capture_logs {
            release_slot(plugin_uid, slot, max_slots);
        }
        return ExecutionOutcome {
            action: if phase == PHASE_POST_RESPONSE {
                Action::Continue
            } else {
                Action::Respond(L7Response::from_bytes(
                    StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                    Bytes::from_static(b"Request Header Fields Too Large"),
                ))
            },
            fuel_used: 0,
            trapped: Some(format!(
                "Headers exceed #velda.header.clone* limit {} bytes",
                meta.header_max_bytes
            )),
            logs: Vec::new(),
            memory_bytes,
        };
    }

    let _ = slot.store.set_fuel(fuel_limit);
    slot.store.data_mut().logs.clear();
    slot.store.data_mut().headers_ptr = headers as *mut HeaderWorkspace;

    let call_res = {
        let guard = HeadersPtrGuard {
            store: &mut slot.store,
        };
        slot.handle_fn.call(&mut *guard.store, arena_ptr as u32)
    };

    let fuel_remaining = slot.store.get_fuel().unwrap_or(0);
    let fuel_used = fuel_limit.saturating_sub(fuel_remaining);
    let logs = if capture_logs {
        std::mem::take(&mut slot.store.data_mut().logs)
    } else {
        Vec::new()
    };

    let action_code = match call_res {
        Ok(code) => code,
        Err(trap) => {
            // Trap discards this slot permanently (never returned to LIFO pool).
            return ExecutionOutcome {
                action: fail_action(fail_mode, phase),
                fuel_used,
                trapped: Some(trap.to_string()),
                logs,
                memory_bytes,
            };
        }
    };

    let mut respond_status: Option<StatusCode> = None;
    let mut respond_body: Option<Bytes> = None;
    let mut respond_headers = HeaderWorkspace::detached();
    let mut reject_status: Option<StatusCode> = None;
    let mut reject_msg: Option<Bytes> = None;

    {
        let arena = &slot.memory.data(&slot.store)[arena_ptr..arena_ptr + arena_len];
        let mut_len = (get_u32(arena, 60) as usize).min(mut_log_cap);
        slot.prev_mut_len = mut_len;
        if mut_len > 0 {
            let log = &arena[mut_log_off..mut_log_off + mut_len];
            let mut cur = 0usize;
            while cur < log.len() {
                let op = log[cur];
                cur += 1;
                match op {
                    OP_HEADER_SET => {
                        if cur + 4 > log.len() {
                            break;
                        }
                        let nlen = get_u16(log, cur) as usize;
                        let vlen = get_u16(log, cur + 2) as usize;
                        cur += 4;
                        if cur + nlen + vlen > log.len() {
                            break;
                        }
                        let nb = &log[cur..cur + nlen];
                        let vb = &log[cur + nlen..cur + nlen + vlen];
                        cur += nlen + vlen;
                        if let (Ok(name), Ok(val)) =
                            (HeaderName::from_bytes(nb), HeaderValue::from_bytes(vb))
                        {
                            if action_code == ACTION_RESPOND {
                                respond_headers.insert(name, val);
                            } else if meta.header_mode == HeaderMode::CloneMut {
                                headers.insert(name, val);
                            }
                        }
                    }
                    OP_HEADER_DEL => {
                        if cur + 2 > log.len() {
                            break;
                        }
                        let nlen = get_u16(log, cur) as usize;
                        cur += 2;
                        if cur + nlen > log.len() {
                            break;
                        }
                        let nb = &log[cur..cur + nlen];
                        cur += nlen;
                        if meta.header_mode == HeaderMode::CloneMut
                            && let Ok(name) = HeaderName::from_bytes(nb)
                        {
                            headers.remove(&name);
                        }
                    }
                    OP_BODY_SET => {
                        if cur + 4 > log.len() {
                            break;
                        }
                        let blen = get_u32(log, cur) as usize;
                        cur += 4;
                        if cur + blen > log.len() {
                            break;
                        }
                        if meta.body_mode == BodyMode::CloneMut {
                            *body = Body::Bytes(Bytes::copy_from_slice(&log[cur..cur + blen]));
                        }
                        cur += blen;
                    }
                    OP_RESPOND => {
                        if cur + 6 > log.len() {
                            break;
                        }
                        let sc = get_u16(log, cur);
                        let blen = get_u32(log, cur + 2) as usize;
                        cur += 6;
                        if cur + blen > log.len() {
                            break;
                        }
                        respond_status = StatusCode::from_u16(sc).ok();
                        respond_body = Some(Bytes::copy_from_slice(&log[cur..cur + blen]));
                        cur += blen;
                    }
                    OP_REJECT => {
                        if cur + 4 > log.len() {
                            break;
                        }
                        let sc = get_u16(log, cur);
                        let mlen = get_u16(log, cur + 2) as usize;
                        cur += 4;
                        if cur + mlen > log.len() {
                            break;
                        }
                        reject_status = StatusCode::from_u16(sc).ok();
                        reject_msg = Some(Bytes::copy_from_slice(&log[cur..cur + mlen]));
                        cur += mlen;
                    }
                    OP_SET_STATUS => {
                        if cur + 2 > log.len() {
                            break;
                        }
                        let sc = get_u16(log, cur);
                        cur += 2;
                        if phase == PHASE_POST_RESPONSE
                            && let Some(st) = out_status.as_deref_mut()
                            && let Ok(code) = StatusCode::from_u16(sc)
                        {
                            *st = code;
                        }
                    }
                    _ => break,
                }
            }
        }
    }

    if !capture_logs {
        release_slot(plugin_uid, slot, max_slots);
    }

    let action = match action_code {
        ACTION_CONTINUE => Action::Continue,
        ACTION_RESPOND if phase != PHASE_POST_RESPONSE => {
            let st = respond_status.unwrap_or(StatusCode::OK);
            let mut resp = L7Response::from_bytes(st, respond_body.unwrap_or_default());
            if !respond_headers.is_empty() {
                resp.headers = respond_headers;
            }
            Action::Respond(resp)
        }
        ACTION_REJECT if phase != PHASE_POST_RESPONSE => {
            let st = reject_status.unwrap_or(StatusCode::FORBIDDEN);
            let msg = reject_msg.unwrap_or_else(|| Bytes::from_static(b"Forbidden"));
            Action::Respond(L7Response::from_bytes(st, msg))
        }
        _ => Action::Continue,
    };

    ExecutionOutcome {
        action,
        fuel_used,
        trapped: None,
        logs,
        memory_bytes,
    }
}

#[inline]
fn fail_action(mode: CustomFailMode, phase: u32) -> Action {
    if phase == PHASE_POST_RESPONSE || mode == CustomFailMode::FailOpen {
        Action::Continue
    } else {
        Action::Respond(L7Response::from_bytes(
            StatusCode::INTERNAL_SERVER_ERROR,
            Bytes::from_static(b"Custom plugin execution failed"),
        ))
    }
}
