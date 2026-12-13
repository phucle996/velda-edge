use bytes::Bytes;
use http::StatusCode;
use velda_core::{Action, Body, HeaderWorkspace, L7Response};

use crate::abi::etp::{ETP_ERR_INTERNAL, ETP_ERR_OUTPUT_TOO_SMALL};
use crate::abi::host::{ContainerHostCtx, ContainerTelemetry};
use crate::engine::vm::{VmSliceResult, resume_vm_slice, start_vm_slice};
#[cfg(target_arch = "x86_64")]
use crate::engine::x86_64::SliceExecResult;
use crate::error::ContainerTrap;
use crate::runtime::exchange::{
    ACTION_CONTINUE, PHASE_POST_RESPONSE, apply_mutation_log, fail_action, flush_container_logs,
    get_u32, prepare_request_arena,
};
use crate::runtime::{
    ContainerImage, ContainerInstance, ContainerOutcome, ContainerSliceRun, RequestInput,
    SliceEngineState, SliceStart, SliceStep,
};

impl ContainerInstance {
    pub fn execute_http(
        &mut self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        headers: &mut HeaderWorkspace,
        body: &mut Body,
        out_status: Option<&mut StatusCode>,
    ) -> ContainerOutcome {
        let meta = image.module.meta;
        let fuel_limit = input.fuel_limit.min(image.module.limits.max_fuel);

        if meta.body_mode.is_clone() && body.len() > meta.body_max_bytes as usize {
            return self.limit_error_outcome(
                image,
                input,
                fuel_limit,
                StatusCode::PAYLOAD_TOO_LARGE,
                b"Payload Too Large",
                413,
            );
        }

        if prepare_request_arena(self, meta, input, headers, body).is_err() {
            return self.limit_error_outcome(
                image,
                input,
                fuel_limit,
                StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                b"Request Header Fields Too Large",
                431,
            );
        }

        let mut fuel_rem = fuel_limit;
        let mut host = ContainerHostCtx::new(meta, headers as *mut HeaderWorkspace);

        let t0 = velda_core::clock::fast_now();
        let call_res = image.exec_raw(
            &mut self.arena,
            &mut host,
            image.module.export_handle,
            &[self.arena_ptr as u64],
            &mut fuel_rem,
        );

        self.finish_http(
            image,
            input,
            t0,
            fuel_limit,
            fuel_rem,
            host.host_calls,
            host.header_reads,
            host.header_writes,
            host.etp_calls,
            call_res,
            headers,
            body,
            out_status,
        )
    }

    pub fn start_http_slice(
        &mut self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        slice_fuel: u64,
        headers: &mut HeaderWorkspace,
        body: &mut Body,
        out_status: Option<&mut StatusCode>,
    ) -> SliceStart {
        let meta = image.module.meta;
        let fuel_limit = input.fuel_limit.min(image.module.limits.max_fuel);

        if meta.body_mode.is_clone() && body.len() > meta.body_max_bytes as usize {
            return SliceStart::Done(Box::new(self.limit_error_outcome(
                image,
                input,
                fuel_limit,
                StatusCode::PAYLOAD_TOO_LARGE,
                b"Payload Too Large",
                413,
            )));
        }

        if prepare_request_arena(self, meta, input, headers, body).is_err() {
            return SliceStart::Done(Box::new(self.limit_error_outcome(
                image,
                input,
                fuel_limit,
                StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                b"Request Header Fields Too Large",
                431,
            )));
        }

        let t0 = velda_core::clock::fast_now();
        let mut host = ContainerHostCtx::with_etp(
            meta,
            headers as *mut HeaderWorkspace,
            0,
            self.etp_binding_count,
        );

        #[cfg(target_arch = "x86_64")]
        if let Some(ref nm) = image.native {
            return match nm.start_slice(
                &image.module,
                &mut self.arena,
                &mut host,
                image.module.export_handle,
                &[self.arena_ptr as u64],
                fuel_limit,
                slice_fuel,
            ) {
                Ok((st, SliceExecResult::Yielded)) => SliceStart::Yielded(ContainerSliceRun {
                    engine: SliceEngineState::Native(Box::new(st)),
                    t0,
                    fuel_limit,
                    yields: 1,
                    host_calls: host.host_calls,
                    header_reads: host.header_reads,
                    header_writes: host.header_writes,
                    etp_calls: host.etp_calls,
                    pending_out: None,
                }),
                Ok((st, SliceExecResult::PendingEtp)) => {
                    let call = host.pending_etp.take().expect("pending_etp populated");
                    let pending_out = Some((call.out_ptr, call.out_cap));
                    SliceStart::PendingEtp(
                        ContainerSliceRun {
                            engine: SliceEngineState::Native(Box::new(st)),
                            t0,
                            fuel_limit,
                            yields: 1,
                            host_calls: host.host_calls,
                            header_reads: host.header_reads,
                            header_writes: host.header_writes,
                            etp_calls: host.etp_calls,
                            pending_out,
                        },
                        call,
                    )
                }
                Ok((st, SliceExecResult::Done(val))) => {
                    SliceStart::Done(Box::new(self.finish_http(
                        image,
                        input,
                        t0,
                        fuel_limit,
                        st.remaining_fuel(),
                        host.host_calls,
                        host.header_reads,
                        host.header_writes,
                        host.etp_calls,
                        Ok(val),
                        headers,
                        body,
                        out_status,
                    )))
                }
                Err(trap) => SliceStart::Done(Box::new(self.finish_http(
                    image,
                    input,
                    t0,
                    fuel_limit,
                    0,
                    host.host_calls,
                    host.header_reads,
                    host.header_writes,
                    host.etp_calls,
                    Err(trap),
                    headers,
                    body,
                    out_status,
                ))),
            };
        }

        match start_vm_slice(
            &image.module,
            &mut self.arena,
            &mut host,
            image.module.export_handle,
            &[self.arena_ptr as u64],
            fuel_limit,
            slice_fuel,
        ) {
            Ok((st, VmSliceResult::Yielded)) => SliceStart::Yielded(ContainerSliceRun {
                engine: SliceEngineState::Vm(Box::new(st)),
                t0,
                fuel_limit,
                yields: 1,
                host_calls: host.host_calls,
                header_reads: host.header_reads,
                header_writes: host.header_writes,
                etp_calls: host.etp_calls,
                pending_out: None,
            }),
            Ok((st, VmSliceResult::PendingEtp)) => {
                let call = host.pending_etp.take().expect("pending_etp populated");
                let pending_out = Some((call.out_ptr, call.out_cap));
                SliceStart::PendingEtp(
                    ContainerSliceRun {
                        engine: SliceEngineState::Vm(Box::new(st)),
                        t0,
                        fuel_limit,
                        yields: 1,
                        host_calls: host.host_calls,
                        header_reads: host.header_reads,
                        header_writes: host.header_writes,
                        etp_calls: host.etp_calls,
                        pending_out,
                    },
                    call,
                )
            }
            Ok((st, VmSliceResult::Done(val))) => SliceStart::Done(Box::new(self.finish_http(
                image,
                input,
                t0,
                fuel_limit,
                st.remaining_fuel(),
                host.host_calls,
                host.header_reads,
                host.header_writes,
                host.etp_calls,
                Ok(val),
                headers,
                body,
                out_status,
            ))),
            Err(trap) => SliceStart::Done(Box::new(self.finish_http(
                image,
                input,
                t0,
                fuel_limit,
                0,
                host.host_calls,
                host.header_reads,
                host.header_writes,
                host.etp_calls,
                Err(trap),
                headers,
                body,
                out_status,
            ))),
        }
    }

    pub fn resume_http_slice(
        &mut self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        run: &mut ContainerSliceRun,
        headers: &mut HeaderWorkspace,
        body: &mut Body,
        out_status: Option<&mut StatusCode>,
    ) -> SliceStep {
        let mut host = ContainerHostCtx::with_etp(
            image.module.meta,
            headers as *mut HeaderWorkspace,
            run.etp_calls,
            self.etp_binding_count,
        );

        enum Res {
            Yielded,
            PendingEtp,
            Done(Option<u64>),
        }

        let step_res: Result<Res, ContainerTrap> = match &mut run.engine {
            #[cfg(target_arch = "x86_64")]
            SliceEngineState::Native(st) => {
                let nm = image.native.as_ref().expect("native module present");
                nm.resume_slice(&mut self.arena, &mut host, st)
                    .map(|r| match r {
                        SliceExecResult::Yielded => Res::Yielded,
                        SliceExecResult::PendingEtp => Res::PendingEtp,
                        SliceExecResult::Done(v) => Res::Done(v),
                    })
            }
            SliceEngineState::Vm(st) => {
                resume_vm_slice(&image.module, &mut self.arena, &mut host, st).map(|r| match r {
                    VmSliceResult::Yielded => Res::Yielded,
                    VmSliceResult::PendingEtp => Res::PendingEtp,
                    VmSliceResult::Done(v) => Res::Done(v),
                })
            }
        };

        run.host_calls = run.host_calls.saturating_add(host.host_calls);
        run.header_reads = run.header_reads.saturating_add(host.header_reads);
        run.header_writes = run.header_writes.saturating_add(host.header_writes);
        run.etp_calls = host.etp_calls;

        match step_res {
            Ok(Res::Yielded) => {
                run.yields = run.yields.saturating_add(1);
                SliceStep::Yielded { yields: run.yields }
            }
            Ok(Res::PendingEtp) => {
                let call = host.pending_etp.take().expect("pending_etp populated");
                run.pending_out = Some((call.out_ptr, call.out_cap));
                run.yields = run.yields.saturating_add(1);
                SliceStep::PendingEtp(call)
            }
            Ok(Res::Done(val)) => {
                let rem = match &run.engine {
                    #[cfg(target_arch = "x86_64")]
                    SliceEngineState::Native(st) => st.remaining_fuel(),
                    SliceEngineState::Vm(st) => st.remaining_fuel(),
                };
                SliceStep::Done(Box::new(self.finish_http(
                    image,
                    input,
                    run.t0,
                    run.fuel_limit,
                    rem,
                    run.host_calls,
                    run.header_reads,
                    run.header_writes,
                    run.etp_calls,
                    Ok(val),
                    headers,
                    body,
                    out_status,
                )))
            }
            Err(trap) => SliceStep::Done(Box::new(self.finish_http(
                image,
                input,
                run.t0,
                run.fuel_limit,
                0,
                run.host_calls,
                run.header_reads,
                run.header_writes,
                run.etp_calls,
                Err(trap),
                headers,
                body,
                out_status,
            ))),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn resume_http_slice_etp(
        &mut self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        run: &mut ContainerSliceRun,
        reply: Result<&[u8], i32>,
        headers: &mut HeaderWorkspace,
        body: &mut Body,
        out_status: Option<&mut StatusCode>,
    ) -> SliceStep {
        let Some((out_ptr, out_cap)) = run.pending_out.take() else {
            return SliceStep::Done(Box::new(self.finish_http(
                image,
                input,
                run.t0,
                run.fuel_limit,
                0,
                run.host_calls,
                run.header_reads,
                run.header_writes,
                run.etp_calls,
                Err(ContainerTrap::HostTrap {
                    code: ETP_ERR_INTERNAL,
                }),
                headers,
                body,
                out_status,
            )));
        };

        let rv: i32 = match reply {
            Ok(bytes) => {
                if bytes.len() > out_cap as usize {
                    ETP_ERR_OUTPUT_TOO_SMALL
                } else {
                    let start = out_ptr as usize;
                    let end = start.saturating_add(bytes.len());
                    if start >= self.arena.rodata_end as usize
                        && end <= self.arena.current_linear_len
                    {
                        self.arena.linear_mem_mut()[start..end].copy_from_slice(bytes);
                        self.arena.mark_dirty_range(start, bytes.len());
                        bytes.len() as i32
                    } else {
                        ETP_ERR_INTERNAL
                    }
                }
            }
            Err(code) => {
                if code < 0 {
                    code
                } else {
                    ETP_ERR_INTERNAL
                }
            }
        };

        match &mut run.engine {
            #[cfg(target_arch = "x86_64")]
            SliceEngineState::Native(st) => st.push_etp_return(rv),
            SliceEngineState::Vm(st) => st.push_etp_return(&mut self.arena, rv),
        }

        self.resume_http_slice(image, input, run, headers, body, out_status)
    }

    pub fn abort_http_slice(&mut self) {
        self.arena.reset_after_trap();
        self.prev_meta_len = 0;
        self.prev_header_len = 0;
        self.prev_body_len = 0;
        self.prev_mut_len = 0;
        self.prev_log_len = 0;
    }

    fn limit_error_outcome(
        &self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        fuel_limit: u64,
        status: StatusCode,
        body: &'static [u8],
        code: i32,
    ) -> ContainerOutcome {
        ContainerOutcome {
            action: if input.phase == PHASE_POST_RESPONSE {
                Action::Continue
            } else {
                Action::Respond(L7Response::from_bytes(status, Bytes::from_static(body)))
            },
            telemetry: ContainerTelemetry {
                fuel_limit,
                linear_memory_bytes: self.arena.current_linear_len,
                rodata_bytes: image.module.total_rodata_bytes,
                trap: Some(ContainerTrap::HostTrap { code }),
                ..Default::default()
            },
            logs: Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_http(
        &mut self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        t0: velda_core::clock::FastTimestamp,
        fuel_limit: u64,
        fuel_rem: u64,
        host_calls: u32,
        header_reads: u32,
        header_writes: u32,
        etp_calls: u32,
        call_res: Result<Option<u64>, ContainerTrap>,
        headers: &mut HeaderWorkspace,
        body: &mut Body,
        out_status: Option<&mut StatusCode>,
    ) -> ContainerOutcome {
        let duration_ns = velda_core::clock::fast_elapsed_ns(t0);
        let fuel_used = fuel_limit.saturating_sub(fuel_rem);
        let dirty_pages = self.arena.dirty_page_count();
        let arena_ptr = self.arena_ptr;
        let arena_len = self.arena_len;
        let log_buf_off = self.arena.log_buf_off;
        let log_buf_cap = self.arena.log_buf_cap;

        let (written_log, log_truncated) = if log_buf_cap > 0 {
            let mem = self.arena.linear_mem();
            let arena_slice = &mem[arena_ptr..arena_ptr + arena_len];
            let written = (get_u32(arena_slice, 72) as usize).min(log_buf_cap);
            let truncated = (get_u32(arena_slice, 76) & 1) != 0;
            self.prev_log_len = written;
            (written, truncated)
        } else {
            (0, false)
        };

        let is_oom = matches!(call_res, Err(ContainerTrap::OutOfMemory { .. }));
        let start_ns = if written_log > 0 || is_oom || input.need_start_ns {
            velda_core::clock::fast_to_unix_nanos(t0)
        } else {
            0
        };

        let mut logs = if written_log > 0 {
            let raw_log = &self.arena.linear_mem()[log_buf_off..log_buf_off + written_log];
            flush_container_logs(
                raw_log,
                start_ns,
                input.state.request_id,
                log_truncated,
                input.emit_log_store,
                input.capture_logs,
            )
        } else {
            Vec::new()
        };

        let mut telemetry = ContainerTelemetry {
            start_ns,
            duration_ns,
            fuel_used,
            fuel_limit,
            host_calls,
            header_reads,
            header_writes,
            etp_calls,
            dirty_pages,
            linear_memory_bytes: self.arena.current_linear_len,
            rodata_bytes: image.module.total_rodata_bytes,
            log_bytes: written_log as u32,
            log_truncated,
            trap: None,
        };

        let action_code = match call_res {
            Ok(val) => val.unwrap_or(0) as u32 as i32,
            Err(trap) => {
                telemetry.trap = Some(trap);
                if let ContainerTrap::OutOfMemory {
                    current_bytes,
                    requested_bytes,
                    limit_bytes,
                    func_idx,
                } = trap
                {
                    let oom_msg = format!(
                        "[velda-oom] OOMKilled: requested {requested_bytes} bytes (current={current_bytes}, limit={limit_bytes}, func={func_idx})\n"
                    );
                    let oom_lines = flush_container_logs(
                        oom_msg.as_bytes(),
                        start_ns,
                        input.state.request_id,
                        false,
                        input.emit_log_store,
                        input.capture_logs,
                    );
                    logs.extend(oom_lines);
                }
                self.abort_http_slice();
                return ContainerOutcome {
                    action: fail_action(input.fail_mode, input.phase),
                    telemetry,
                    logs,
                };
            }
        };

        let arena_slice = &self.arena.linear_mem()[arena_ptr..arena_ptr + arena_len];
        let mut_len = (get_u32(arena_slice, 60) as usize).min(self.mut_log_cap);
        self.prev_mut_len = mut_len;

        let action = if mut_len == 0 && action_code == ACTION_CONTINUE {
            Action::Continue
        } else {
            apply_mutation_log(
                &arena_slice[self.mut_log_off..self.mut_log_off + mut_len],
                image.module.meta,
                input.phase,
                action_code,
                headers,
                body,
                out_status,
            )
        };

        ContainerOutcome {
            action,
            telemetry,
            logs,
        }
    }
}
