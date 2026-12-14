use std::collections::BTreeMap;

use http::StatusCode;
use http::header::{HeaderName, HeaderValue};
use velda_container::{
    ACTION_CONTINUE, BakedEnvTable, BakedEtpTable, BodyMode, ContainerFailMode, ContainerHostCtx,
    ContainerImage, ContainerLimits, ContainerPool, ContainerTrap, HeaderMode, OP_RESPOND,
    PHASE_PRE_UPSTREAM, RequestInput, SliceStart, SliceStep, VELDA_ABI_VERSION, VeldaMeta,
    WASM_PAGE_SIZE, embed_velda_meta_section, push_uleb128,
};
use velda_core::{Action, Body, HeaderWorkspace, HttpMethod, RequestState};

fn wasm_section(id: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![id];
    push_uleb128(&mut out, body.len());
    out.extend_from_slice(body);
    out
}

fn build_minimal_module(
    handle_body: &[u8],
    rodata_end: Option<u32>,
    extra_import: Option<(&str, &str)>,
) -> Vec<u8> {
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();

    let mut types = vec![3u8];
    types.extend_from_slice(&[0x60, 0, 1, 0x7F]);
    types.extend_from_slice(&[0x60, 1, 0x7F, 1, 0x7F]);
    types.extend_from_slice(&[0x60, 4, 0x7F, 0x7F, 0x7F, 0x7F, 1, 0x7F]);
    wasm.extend_from_slice(&wasm_section(1, &types));

    let mut func_offset = 0u32;
    if let Some((m, n)) = extra_import {
        let mut imp = vec![1u8];
        push_uleb128(&mut imp, m.len());
        imp.extend_from_slice(m.as_bytes());
        push_uleb128(&mut imp, n.len());
        imp.extend_from_slice(n.as_bytes());
        imp.push(0x00);
        imp.push(2);
        wasm.extend_from_slice(&wasm_section(2, &imp));
        func_offset = 1;
    }

    wasm.extend_from_slice(&wasm_section(3, &[3, 0, 0, 1]));
    wasm.extend_from_slice(&wasm_section(5, &[1, 0, 1]));

    if let Some(ro_end) = rodata_end {
        let mut g = vec![1u8, 0x7F, 0x00, 0x41];
        let mut v = ro_end as i32;
        loop {
            let mut byte = (v & 0x7F) as u8;
            v >>= 7;
            if (v == 0 && (byte & 0x40) == 0) || (v == -1 && (byte & 0x40) != 0) {
                g.push(byte);
                break;
            }
            byte |= 0x80;
            g.push(byte);
        }
        g.push(0x0B);
        wasm.extend_from_slice(&wasm_section(6, &g));
    }

    let mut exp_count = 4u8;
    if rodata_end.is_some() {
        exp_count += 1;
    }
    let mut exp = vec![exp_count];
    for (name, kind, idx) in [
        ("memory", 0x02u8, 0u32),
        ("velda_arena_ptr", 0x00, func_offset),
        ("velda_arena_len", 0x00, func_offset + 1),
        ("velda_handle", 0x00, func_offset + 2),
    ] {
        push_uleb128(&mut exp, name.len());
        exp.extend_from_slice(name.as_bytes());
        exp.push(kind);
        push_uleb128(&mut exp, idx as usize);
    }
    if rodata_end.is_some() {
        let name = "__velda_rodata_end";
        push_uleb128(&mut exp, name.len());
        exp.extend_from_slice(name.as_bytes());
        exp.push(0x03);
        exp.push(0);
    }
    wasm.extend_from_slice(&wasm_section(7, &exp));

    let f_ptr = [0u8, 0x41, 0x80, 0x20, 0x0B];
    let f_len = [0u8, 0x41, 0x80, 0x80, 0x01, 0x0B];
    let mut code = vec![3u8];
    for f in [f_ptr.as_slice(), f_len.as_slice(), handle_body] {
        push_uleb128(&mut code, f.len());
        code.extend_from_slice(f);
    }
    wasm.extend_from_slice(&wasm_section(10, &code));

    let mut data = vec![1u8, 0, 0x41, 16, 0x0B, 6];
    data.extend_from_slice(b"x-test");
    wasm.extend_from_slice(&wasm_section(11, &data));

    let meta = VeldaMeta {
        abi_version: VELDA_ABI_VERSION,
        header_mode: HeaderMode::RefMut,
        body_mode: BodyMode::None,
        header_max_bytes: 0,
        body_max_bytes: 0,
    };
    embed_velda_meta_section(&wasm, &meta).unwrap()
}

#[test]
fn vm_vs_native_loop() {
    let body: &[u8] = &[
        0x01, 0x01, 0x7F, // local 1 = sum
        0x03, 0x40, // loop
        0x20, 1, 0x20, 0, 0x6A, 0x21, 1, // sum += n
        0x20, 0, 0x41, 0x01, 0x6B, 0x22, 0, // n -= 1
        0x0D, 0x00, // br_if 0
        0x0B, 0x20, 1, 0x0B,
    ];
    let wasm = build_minimal_module(body, Some(4096), None);
    let img = ContainerImage::from_wasm(&wasm, ContainerLimits::default()).unwrap();
    let mut inst = img.instantiate().unwrap();
    let mut host = ContainerHostCtx::new(img.meta(), std::ptr::null_mut());

    let mut f_native = 50_000;
    let r_native = img
        .exec_raw(
            &mut inst.arena,
            &mut host,
            img.module.export_handle,
            &[100],
            &mut f_native,
        )
        .unwrap();
    let mut f_vm = 50_000;
    let r_vm = img
        .exec_raw_vm(
            &mut inst.arena,
            &mut host,
            img.module.export_handle,
            &[100],
            &mut f_vm,
        )
        .unwrap();
    assert_eq!(r_native, Some(5050));
    assert_eq!(r_vm, Some(5050));
    assert_eq!(f_native, f_vm);
}

#[test]
fn traps_rodata_and_fuel() {
    let ro_body: &[u8] = &[
        0x00, 0x41, 0xE4, 0x00, 0x41, 42, 0x36, 0x02, 0x00, 0x41, 0, 0x0B,
    ];
    let wasm_ro = build_minimal_module(ro_body, Some(4096), None);
    let img_ro = ContainerImage::from_wasm(&wasm_ro, ContainerLimits::default()).unwrap();
    let mut inst_ro = img_ro.instantiate().unwrap();
    let mut host = ContainerHostCtx::new(img_ro.meta(), std::ptr::null_mut());
    let mut fuel = 10_000;
    let err = img_ro
        .exec_raw(
            &mut inst_ro.arena,
            &mut host,
            img_ro.module.export_handle,
            &[0],
            &mut fuel,
        )
        .unwrap_err();
    assert!(matches!(err, ContainerTrap::ReadOnlyMemoryWrite { .. }));

    let inf_body: &[u8] = &[0x00, 0x03, 0x40, 0x0C, 0x00, 0x0B, 0x41, 0, 0x0B];
    let wasm_inf = build_minimal_module(inf_body, Some(4096), None);
    let img_inf = ContainerImage::from_wasm(&wasm_inf, ContainerLimits::default()).unwrap();
    let mut inst_inf = img_inf.instantiate().unwrap();
    let mut fuel = 500;
    let err_inf = img_inf
        .exec_raw(
            &mut inst_inf.arena,
            &mut host,
            img_inf.module.export_handle,
            &[0],
            &mut fuel,
        )
        .unwrap_err();
    assert!(matches!(err_inf, ContainerTrap::OutOfFuel { .. }));

    let wasi = build_minimal_module(
        &[0x00, 0x41, 0, 0x0B],
        Some(4096),
        Some(("wasi_snapshot_preview1", "fd_write")),
    );
    assert!(ContainerImage::from_wasm(&wasi, ContainerLimits::default()).is_err());
}

#[test]
fn hostcall_header_get() {
    let body: &[u8] = &[
        0x00,
        0x41,
        16,
        0x41,
        6,
        0x41,
        0x80,
        0xC0,
        0x01,
        0x41,
        0xC0,
        0x00,
        0x10,
        0,
        0x1A,
        0x41,
        ACTION_CONTINUE as u8,
        0x0B,
    ];
    let wasm = build_minimal_module(body, Some(4096), Some(("velda", "header_get")));
    let img = ContainerImage::from_wasm(&wasm, ContainerLimits::default()).unwrap();
    let mut inst = img.instantiate().unwrap();

    let state = RequestState::new(1);
    let mut headers = HeaderWorkspace::default();
    headers.insert(
        HeaderName::from_static("x-test"),
        HeaderValue::from_static("velda-ok"),
    );
    let mut req_body = Body::Empty;
    let input = RequestInput {
        state: &state,
        phase: PHASE_PRE_UPSTREAM,
        method: HttpMethod::Get,
        status: 0,
        path: b"/api/v1/users",
        query: b"a=1",
        client_ip: b"10.0.0.1",
        fail_mode: ContainerFailMode::FailClosed,
        fuel_limit: 50_000,
        need_start_ns: false,
        emit_log_store: false,
        capture_logs: false,
    };

    let out = inst.execute_http(&img, &input, &mut headers, &mut req_body, None);
    assert!(matches!(out.action, Action::Continue));
    assert_eq!(out.telemetry.header_reads, 1);
    assert_eq!(&inst.arena.linear_mem()[24576..24584], b"velda-ok");
}

#[test]
fn fuel_slice_yield_and_oom() {
    let body: &[u8] = &[
        0x01, 0x02, 0x7F, 0x41, 0x90, 0x03, 0x21, 1, 0x03, 0x40, 0x20, 2, 0x20, 1, 0x6A, 0x21, 2,
        0x20, 1, 0x41, 0x01, 0x6B, 0x22, 1, 0x0D, 0x00, 0x0B, 0x41, 0x00, 0x0B,
    ];
    let wasm = build_minimal_module(body, Some(4096), None);
    let limits = ContainerLimits {
        max_fuel: 50_000,
        ..ContainerLimits::default()
    };
    let img = ContainerImage::from_wasm(&wasm, limits).unwrap();
    let mut inst = img.instantiate().unwrap();
    let state = RequestState::new(42);
    let mut headers = HeaderWorkspace::default();
    let mut req_body = Body::Empty;
    let input = RequestInput {
        state: &state,
        phase: PHASE_PRE_UPSTREAM,
        method: HttpMethod::Get,
        status: 0,
        path: b"/slice",
        query: b"",
        client_ip: b"127.0.0.1",
        fail_mode: ContainerFailMode::FailClosed,
        fuel_limit: 50_000,
        need_start_ns: false,
        emit_log_store: false,
        capture_logs: false,
    };

    let ref_out = inst.execute_http(&img, &input, &mut headers, &mut req_body, None);
    assert!(ref_out.telemetry.trap.is_none());

    let mut run = match inst.start_http_slice(&img, &input, 500, &mut headers, &mut req_body, None)
    {
        SliceStart::Yielded(r) => r,
        _ => panic!("expected first slice to yield"),
    };
    let mut total_yields = 1u32;
    let sliced_out = loop {
        match inst.resume_http_slice(&img, &input, &mut run, &mut headers, &mut req_body, None) {
            SliceStep::Yielded { yields } => total_yields = yields,
            SliceStep::PendingEtp(_) => panic!("unexpected etp yield"),
            SliceStep::Done(out) => break out,
        }
    };
    assert!(total_yields >= 4);
    assert_eq!(sliced_out.telemetry.fuel_used, ref_out.telemetry.fuel_used);
}

#[test]
fn etp_call_fiber_yield() {
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    let mut types = vec![3u8];
    types.extend_from_slice(&[0x60, 0, 1, 0x7F]);
    types.extend_from_slice(&[0x60, 1, 0x7F, 1, 0x7F]);
    types.extend_from_slice(&[0x60, 5, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 1, 0x7F]);
    wasm.extend_from_slice(&wasm_section(1, &types));

    let mut imp = vec![1u8];
    for s in ["velda", "etp_call"] {
        push_uleb128(&mut imp, s.len());
        imp.extend_from_slice(s.as_bytes());
    }
    imp.extend_from_slice(&[0x00, 0x02]);
    wasm.extend_from_slice(&wasm_section(2, &imp));
    wasm.extend_from_slice(&wasm_section(3, &[3, 0, 0, 1]));
    wasm.extend_from_slice(&wasm_section(5, &[1, 0, 1]));

    let mut exp = vec![4u8];
    for (name, kind, idx) in [
        ("memory", 0x02u8, 0u32),
        ("velda_arena_ptr", 0x00, 1),
        ("velda_arena_len", 0x00, 2),
        ("velda_handle", 0x00, 3),
    ] {
        push_uleb128(&mut exp, name.len());
        exp.extend_from_slice(name.as_bytes());
        exp.push(kind);
        push_uleb128(&mut exp, idx as usize);
    }
    wasm.extend_from_slice(&wasm_section(7, &exp));

    // Verify BakedEtpTable count == 1 and kind_len == 5 ("redis"), then perform 2 consecutive etp_call yields.
    let handle_body: Vec<u8> = vec![
        0x01, 0x04, 0x7F, // local 1=rv1, 2=rv2, 3=mut_ptr, 4=etp_off
        0x20, 0, 0x28, 0x02, 88, 0x22, 4, // etp_off = mem[ctx + 88]
        0x28, 0x02, 0, 0x41, 1, 0x47, 0x04, 0x40, 0x00, 0x0B, // count != 1 -> trap
        0x20, 4, 0x2F, 0x01, 10, 0x41, 5, 0x47, 0x04, 0x40, 0x00,
        0x0B, // kind_len != 5 -> trap
        0x41, 0, 0x41, 16, 0x41, 4, 0x41, 0x80, 0xC0, 0x01, 0x41, 0xC0, 0x00, 0x10, 0, 0x21, 1,
        0x41, 0, 0x41, 0x80, 0xC0, 0x01, 0x20, 1, 0x41, 0x80, 0xC1, 0x01, 0x41, 0xC0, 0x00, 0x10,
        0, 0x21, 2, 0x20, 0, 0x28, 0x02, 52, 0x21, 3, 0x20, 3, 0x41, OP_RESPOND, 0x3A, 0x00, 0,
        0x20, 3, 0x41, 0xC8, 0x01, 0x3B, 0x00, 1, 0x20, 3, 0x20, 2, 0x36, 0x00, 3, 0x20, 3, 0x41,
        7, 0x6A, 0x41, 0x80, 0xC1, 0x01, 0x20, 2, 0xFC, 0x0A, 0x00, 0x00, 0x20, 0, 0x20, 2, 0x41,
        7, 0x6A, 0x36, 0x02, 60, 0x41, 1, 0x0B,
    ];
    let f_ptr = [0u8, 0x41, 0x80, 0x20, 0x0B];
    let f_len = [0u8, 0x41, 0x80, 0x80, 0x01, 0x0B];
    let mut code = vec![3u8];
    for f in [f_ptr.as_slice(), f_len.as_slice(), handle_body.as_slice()] {
        push_uleb128(&mut code, f.len());
        code.extend_from_slice(f);
    }
    wasm.extend_from_slice(&wasm_section(10, &code));

    let mut data = vec![1u8, 0, 0x41, 16, 0x0B, 4];
    data.extend_from_slice(b"ping");
    wasm.extend_from_slice(&wasm_section(11, &data));

    let img = ContainerImage::from_wasm_serverless(&wasm, ContainerLimits::default(), 0).unwrap();
    let etp_table = BakedEtpTable::build(&[("redis-edge", "redis")]).unwrap();
    let mut inst = img.instantiate_with_env_and_etp(&[], &etp_table).unwrap();

    let state = RequestState::new(99);
    let mut headers = HeaderWorkspace::default();
    let mut req_body = Body::Empty;
    let input = RequestInput {
        state: &state,
        phase: PHASE_PRE_UPSTREAM,
        method: HttpMethod::Get,
        status: 0,
        path: b"/etp",
        query: b"",
        client_ip: b"127.0.0.1",
        fail_mode: ContainerFailMode::FailClosed,
        fuel_limit: 50_000,
        need_start_ns: false,
        emit_log_store: false,
        capture_logs: false,
    };

    let (mut run, mut step) =
        match inst.start_http_slice(&img, &input, 50_000, &mut headers, &mut req_body, None) {
            SliceStart::PendingEtp(r, call) => (r, SliceStep::PendingEtp(call)),
            _ => panic!("expected first ETP yield"),
        };
    let mut seen = Vec::new();
    let out = loop {
        match step {
            SliceStep::Done(o) => break o,
            SliceStep::Yielded { .. } => {
                step = inst.resume_http_slice(
                    &img,
                    &input,
                    &mut run,
                    &mut headers,
                    &mut req_body,
                    None,
                );
            }
            SliceStep::PendingEtp(call) => {
                assert_eq!(call.binding_idx, 0);
                let reply = if call.request == b"ping" {
                    b"pong1".as_slice()
                } else {
                    b"pong2".as_slice()
                };
                seen.push(call.request);
                step = inst.resume_http_slice_etp(
                    &img,
                    &input,
                    &mut run,
                    Ok(reply),
                    &mut headers,
                    &mut req_body,
                    None,
                );
            }
        }
    };
    assert_eq!(seen, vec![b"ping".to_vec(), b"pong1".to_vec()]);
    assert_eq!(out.telemetry.etp_calls, 2);
    assert!(out.telemetry.trap.is_none());
    match out.action {
        Action::Respond(resp) => {
            assert_eq!(resp.status, StatusCode::OK);
            assert_eq!(resp.body.as_slice(), b"pong2");
        }
        other => panic!("expected Respond, got {other:?}"),
    }
}

#[test]
fn memory_grow_and_oom_kill() {
    let grow_body: &[u8] = &[0x00, 0x20, 0, 0x40, 0x00, 0x1A, 0x3F, 0x00, 0x0B];
    let wasm = build_minimal_module(grow_body, Some(4096), None);
    let limits = ContainerLimits {
        max_memory_bytes: (2 * WASM_PAGE_SIZE) as u32,
        ..ContainerLimits::default()
    };
    let img = ContainerImage::from_wasm(&wasm, limits).unwrap();
    let mut host = ContainerHostCtx::new(img.meta(), std::ptr::null_mut());

    for use_vm in [false, true] {
        let mut inst = img.instantiate().unwrap();
        let mut fuel = 10_000;
        let call = |inst: &mut velda_container::ContainerInstance,
                    host: &mut ContainerHostCtx,
                    delta: u64,
                    fuel: &mut u64| {
            if use_vm {
                img.exec_raw_vm(
                    &mut inst.arena,
                    host,
                    img.module.export_handle,
                    &[delta],
                    fuel,
                )
            } else {
                img.exec_raw(
                    &mut inst.arena,
                    host,
                    img.module.export_handle,
                    &[delta],
                    fuel,
                )
            }
        };

        assert_eq!(call(&mut inst, &mut host, 0, &mut fuel).unwrap(), Some(1));
        assert_eq!(call(&mut inst, &mut host, 1, &mut fuel).unwrap(), Some(2));
        assert_eq!(inst.arena.current_memory_pages, 2);
        assert_eq!(inst.arena.current_linear_len, 2 * WASM_PAGE_SIZE);
        assert_eq!(inst.arena.linear_mem()[WASM_PAGE_SIZE], 0);

        let err = call(&mut inst, &mut host, 1, &mut fuel).unwrap_err();
        assert!(matches!(
            err,
            ContainerTrap::OutOfMemory {
                current_bytes: 131_072,
                requested_bytes: 196_608,
                limit_bytes: 131_072,
                ..
            }
        ));
    }

    let oom_log_body: &[u8] = &[
        0x01, 0x01, 0x7F, 0x20, 0, 0x28, 0x02, 64, 0x22, 1, 0x41, 16, 0x41, 6, 0xFC, 0x0A, 0x00,
        0x00, 0x20, 0, 0x41, 6, 0x36, 0x02, 72, 0x41, 2, 0x40, 0x00, 0x1A, 0x41, 0, 0x0B,
    ];
    let wasm_log = build_minimal_module(oom_log_body, Some(4096), None);
    let img_log = ContainerImage::from_wasm(&wasm_log, limits).unwrap();
    let mut inst_log = img_log.instantiate().unwrap();
    let state = RequestState::new(77);
    let mut headers = HeaderWorkspace::default();
    let mut req_body = Body::Empty;
    let input = RequestInput {
        state: &state,
        phase: PHASE_PRE_UPSTREAM,
        method: HttpMethod::Get,
        status: 0,
        path: b"/oom",
        query: b"",
        client_ip: b"127.0.0.1",
        fail_mode: ContainerFailMode::FailClosed,
        fuel_limit: 50_000,
        need_start_ns: false,
        emit_log_store: false,
        capture_logs: true,
    };

    let out = inst_log.execute_http(&img_log, &input, &mut headers, &mut req_body, None);
    assert!(matches!(
        out.telemetry.trap,
        Some(ContainerTrap::OutOfMemory {
            current_bytes: 65_536,
            requested_bytes: 196_608,
            limit_bytes: 131_072,
            ..
        })
    ));
    assert_eq!(out.logs.len(), 1);
    assert!(out.logs[0].contains("x-test"));
    assert_eq!(inst_log.arena.current_memory_pages, 1);
}

#[test]
fn memory_region_containment() {
    let load_body: &[u8] = &[0x00, 0x20, 0, 0x2D, 0x00, 0x00, 0x0B];
    let store_body: &[u8] = &[0x00, 0x20, 0, 0x41, 0x2A, 0x3A, 0x00, 0x00, 0x41, 0, 0x0B];
    let limits = ContainerLimits {
        max_memory_bytes: (4 * WASM_PAGE_SIZE) as u32,
        max_log_bytes: 4096,
        ..ContainerLimits::default()
    };
    let mut env = BTreeMap::new();
    env.insert("JWT_SECRET".to_string(), "s3cr3t-only-here".to_string());
    let baked_env = BakedEnvTable::build(&env, None, b"").unwrap();

    let img_load =
        ContainerImage::from_wasm(&build_minimal_module(load_body, Some(4096), None), limits)
            .unwrap();
    let img_store =
        ContainerImage::from_wasm(&build_minimal_module(store_body, Some(4096), None), limits)
            .unwrap();
    let mut host = ContainerHostCtx::new(img_load.meta(), std::ptr::null_mut());

    for use_vm in [false, true] {
        let mut il = img_load.instantiate_with_env(baked_env.as_bytes()).unwrap();
        let mut is = img_store
            .instantiate_with_env(baked_env.as_bytes())
            .unwrap();
        let cur_end = il.arena.current_linear_len as u64;
        let log_off = il.arena.log_buf_off as u64;
        let log_end = il.arena.log_buf_end as u64;
        let env_off = il.arena.env_buf_off as u64;
        let ro_end = il.arena.ro_tail_end as u64;
        let vstack_off = il.arena.value_stack_off as u64;

        let run = |img: &ContainerImage,
                   inst: &mut velda_container::ContainerInstance,
                   host: &mut ContainerHostCtx,
                   addr: u64| {
            let mut fuel = 10_000;
            if use_vm {
                img.exec_raw_vm(
                    &mut inst.arena,
                    host,
                    img.module.export_handle,
                    &[addr],
                    &mut fuel,
                )
            } else {
                img.exec_raw(
                    &mut inst.arena,
                    host,
                    img.module.export_handle,
                    &[addr],
                    &mut fuel,
                )
            }
        };

        assert!(matches!(
            run(&img_load, &mut il, &mut host, cur_end),
            Err(ContainerTrap::OutOfBoundsMemory { .. })
        ));
        assert!(matches!(
            run(&img_load, &mut il, &mut host, log_off - 1),
            Err(ContainerTrap::OutOfBoundsMemory { .. })
        ));
        assert!(matches!(
            run(&img_store, &mut is, &mut host, cur_end),
            Err(ContainerTrap::OutOfBoundsMemory { .. })
        ));
        assert!(matches!(
            run(&img_store, &mut is, &mut host, log_off - 1),
            Err(ContainerTrap::OutOfBoundsMemory { .. })
        ));

        assert!(run(&img_store, &mut is, &mut host, log_off).is_ok());
        assert!(run(&img_store, &mut is, &mut host, log_end - 1).is_ok());
        assert!(matches!(
            run(&img_store, &mut is, &mut host, log_end),
            Err(ContainerTrap::OutOfBoundsMemory { .. })
        ));

        assert_eq!(
            run(&img_load, &mut il, &mut host, env_off).unwrap(),
            Some(1)
        );
        assert!(matches!(
            run(&img_store, &mut is, &mut host, env_off),
            Err(ContainerTrap::OutOfBoundsMemory { .. })
        ));
        assert!(matches!(
            run(&img_load, &mut il, &mut host, ro_end),
            Err(ContainerTrap::OutOfBoundsMemory { .. })
        ));
        assert!(matches!(
            run(&img_load, &mut il, &mut host, vstack_off),
            Err(ContainerTrap::OutOfBoundsMemory { .. })
        ));
    }
}

#[test]
fn pool_evicts_uncompleted_lease() {
    let wasm = build_minimal_module(&[0x00, 0x41, 0, 0x0B], Some(4096), None);
    let img = ContainerImage::from_wasm(&wasm, ContainerLimits::default()).unwrap();
    let pool = ContainerPool::new_with_lanes(1, 2, 60_000).unwrap();
    let mut creates = 0usize;

    {
        let _trapped_lease = pool
            .acquire(|| {
                creates += 1;
                img.instantiate()
            })
            .unwrap();
    }
    {
        let mut fresh = pool
            .acquire(|| {
                creates += 1;
                img.instantiate()
            })
            .unwrap();
        fresh.mark_completed();
    }
    assert_eq!(creates, 2);
}

#[test]
fn reset_wipes_prior_request_pages() {
    // arg0 == 0: memory.grow(1), store 0x1357_9BDF at 65536, return 0 (succeeds)
    // arg0 == 1: OOB load at 0xFFFF_FFF0 -> traps
    // arg0 == 2: memory.grow(1), load i32 at 65536 (must be 0 after reset)
    let body: &[u8] = &[
        0x00, 0x20, 0, 0x45, 0x04, 0x7F, // if arg0 == 0
        0x41, 1, 0x40, 0x00, 0x1A, // drop(memory.grow(1))
        0x41, 0x80, 0x80, 0x04, // i32.const 65536
        0x41, 0xDF, 0xB7, 0xDC, 0x9A, 0x01, // i32.const 0x1357_9BDF
        0x36, 0x00, 0x00, // i32.store
        0x41, 0, 0x05, // return 0; else
        0x20, 0, 0x41, 1, 0x46, 0x04, 0x7F, // if arg0 == 1
        0x41, 0x70, 0x28, 0x00, 0x00, // load [-16] -> OOB trap
        0x05, // else (arg0 == 2)
        0x41, 1, 0x40, 0x00, 0x1A, // drop(memory.grow(1))
        0x41, 0x80, 0x80, 0x04, // i32.const 65536
        0x28, 0x00, 0x00, // i32.load
        0x0B, 0x0B, 0x0B,
    ];
    let wasm = build_minimal_module(body, Some(4096), None);
    let limits = ContainerLimits {
        max_memory_bytes: (2 * WASM_PAGE_SIZE) as u32,
        ..ContainerLimits::default()
    };
    let img = ContainerImage::from_wasm(&wasm, limits).unwrap();
    let mut inst = img.instantiate().unwrap();
    let mut headers = HeaderWorkspace::new(8);
    let mut host = ContainerHostCtx::new(img.module.meta, &mut headers as *mut HeaderWorkspace);
    let mut fuel = 1_000_000u64;

    // Req 1: grows + writes page 16, succeeds.
    assert_eq!(
        img.exec_raw(
            &mut inst.arena,
            &mut host,
            img.module.export_handle,
            &[0],
            &mut fuel
        )
        .unwrap(),
        Some(0)
    );
    // Req 2 starts (clears per-request dirty bitmap), then traps without touching page 16.
    inst.arena.clear_dirty_tracking();
    assert!(matches!(
        img.exec_raw(
            &mut inst.arena,
            &mut host,
            img.module.export_handle,
            &[1],
            &mut fuel
        ),
        Err(ContainerTrap::OutOfBoundsMemory { .. })
    ));
    inst.abort_http_slice();
    // Req 3: grows again; page 16 must be 0 (ever_dirty_bitmap caught Req 1's write).
    assert_eq!(
        img.exec_raw(
            &mut inst.arena,
            &mut host,
            img.module.export_handle,
            &[2],
            &mut fuel
        )
        .unwrap(),
        Some(0)
    );
}
