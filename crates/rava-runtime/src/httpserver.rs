//! HTTP values, affine replies and isolated concurrent request execution.
use super::*;
use num_traits::ToPrimitive;
use rava_host::{
    Kind,
    http_policy::Method,
    http_server::{self as server, Accepted, Received, ServerIssue, StopReason},
};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub struct ServeCall {
    pub arguments: [(u64, u32); 3],
    pub output: u32,
    pub closure: u32,
    pub request: u32,
    pub context: u32,
    pub callback_result: u32,
    pub effects: u16,
}
const METHODS: [Method; 7] = [
    Method::Get,
    Method::Head,
    Method::Post,
    Method::Put,
    Method::Patch,
    Method::Delete,
    Method::Options,
];
impl Runtime {
    fn server_failure(&mut self, out: u32, issue: ServerIssue) -> Result<u64, RuntimeError> {
        let value = self.named_case(self.payload_kind(out, 1)?, &format!("{issue:?}"), 0)?;
        self.tagged(out, 1, value)
    }
    fn server_method(&self, value: u64, kind: u32) -> Result<Method, RuntimeError> {
        METHODS
            .get(self.variant(value, kind)?.case)
            .copied()
            .ok_or(RuntimeError::InvalidKind)
    }
    fn server_pairs(&mut self, kind: u32, pairs: &[(String, String)]) -> Result<u64, RuntimeError> {
        let element = self.list_shape(kind)?.1;
        let mut values = self.vector(pairs.len())?;
        for (name, value) in pairs {
            let name = self.allocate_string(name.clone())?;
            let value = self.allocate_string(value.clone())?;
            values.push(self.build_record(element, &[name, value])?);
        }
        self.build_list(kind, &values)
    }
    fn server_request(&mut self, kind: u32, request: server::Request) -> Result<u64, RuntimeError> {
        self.codec_work(
            request.body.len()
                + request.path.len()
                + request
                    .headers
                    .iter()
                    .map(|(k, v)| k.len() + v.len())
                    .sum::<usize>(),
        )?;
        let method = self.named_case(
            self.field_kind(kind, 0)?,
            &format!("{:?}", request.method),
            0,
        )?;
        let path = self.allocate_string(request.path)?;
        let query = self.server_pairs(self.field_kind(kind, 2)?, &request.query)?;
        let headers = self.http_received_headers(self.field_kind(kind, 3)?, &request.headers)?;
        let body = self.wrapped_bytes(self.field_kind(kind, 4)?, &request.body)?;
        let peer = self.allocate_string(request.peer.to_string())?;
        let number = self.allocate(BigInt::from(request.context.id))?;
        let context = self.build_record(self.field_kind(kind, 6)?, &[number])?;
        self.charged_bytes = self.revised_charge(0, 128)?;
        self.http_contexts.insert(context, request.context);
        self.build_record(kind, &[method, path, query, headers, body, peer, context])
    }
    fn server_response(&mut self, value: u64, kind: u32) -> Result<server::Response, RuntimeError> {
        let status = self
            .ri(self.rf(value, kind, 0)?, self.field_kind(kind, 0)?)?
            .to_u16()
            .unwrap_or(0);
        let hk = self.field_kind(kind, 1)?;
        let element = self.list_shape(hk)?.1;
        let mut headers = Vec::new();
        for h in self.list_values(self.rf(value, kind, 1)?, hk)? {
            let name =
                self.http_carrier_text(self.rf(h, element, 0)?, self.field_kind(element, 0)?)?;
            let text =
                self.http_carrier_text(self.rf(h, element, 1)?, self.field_kind(element, 1)?)?;
            headers.push((name, text.into_bytes()));
        }
        let body = self.byte_data(self.rf(value, kind, 2)?, self.field_kind(kind, 2)?)?;
        Ok(server::Response {
            status,
            headers,
            body,
            compress: self.rf(value, kind, 3)? != 0,
        })
    }
    fn server_response_value(
        &mut self,
        kind: u32,
        response: server::Response,
    ) -> Result<u64, RuntimeError> {
        let status = self.natural(self.field_kind(kind, 0)?, response.status as usize)?;
        let hk = self.field_kind(kind, 1)?;
        let element = self.list_shape(hk)?.1;
        let mut headers = self.vector(response.headers.len())?;
        for (name, value) in response.headers {
            let name = self.wrapped_string(self.field_kind(element, 0)?, name)?;
            let value = self.wrapped_string(
                self.field_kind(element, 1)?,
                String::from_utf8(value).map_err(|_| RuntimeError::InvalidKind)?,
            )?;
            headers.push(self.build_record(element, &[name, value])?);
        }
        let headers = self.build_list(hk, &headers)?;
        let body = self.wrapped_bytes(self.field_kind(kind, 2)?, &response.body)?;
        self.build_record(kind, &[status, headers, body, u64::from(response.compress)])
    }
    pub(super) fn http_server_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::httpserver::validate_operation(
            self,
            code,
            &args.iter().map(|p| p.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let op = rava_core::httpserver::OPERATIONS
            .iter()
            .find(|op| op.code == code)
            .ok_or(RuntimeError::InvalidKind)?;
        let allowed = self.effect_frames.last().copied().unwrap_or(0);
        if op.effects & !allowed != 0 {
            return Err(RuntimeError::Host(rava_host::HostError::effects(
                op.name,
                effect_names(op.effects),
                effect_names(allowed),
            )));
        }
        self.tick()?;
        match code {
            464 => {
                let context = self.rf(args[0].0, args[0].1, 6)?;
                let kind = self.field_kind(args[0].1, 6)?;
                let id = self.get(self.rf(context, kind, 0)?)?.clone();
                self.wrapped_int(out, id)
            }
            465 => {
                let context = self
                    .http_contexts
                    .get(&args[0].0)
                    .ok_or(RuntimeError::InvalidHandle)?;
                let remaining = context
                    .deadline
                    .saturating_duration_since(Instant::now())
                    .as_nanos();
                self.wrapped_int(out, BigInt::from(remaining))
            }
            466..=468 => {
                use rava_host::http_server_policy::ServerNarrowing;
                let last = args.len() - 1;
                let grant = match self.grant_value(args[last].0, args[last].1, Kind::HttpServer) {
                    Ok(g) => g,
                    Err(_) => return self.server_failure(out, ServerIssue::Denied),
                };
                let narrowing = if code == 468 {
                    let index = self.variant(args[0].0, args[0].1)?.case;
                    let Some(value) = self.ri(args[1].0, args[1].1)?.to_u64() else {
                        return self.server_failure(out, ServerIssue::Denied);
                    };
                    ServerNarrowing::Limit { index, value }
                } else {
                    let values = self.list_values(args[0].0, args[0].1)?;
                    let mut texts = Vec::new();
                    for value in values {
                        let text = self.get_string(value)?;
                        let n = text.len();
                        let text = text.to_owned();
                        self.codec_work(n)?;
                        texts.push(text);
                    }
                    if code == 466 {
                        ServerNarrowing::Addresses(texts)
                    } else {
                        ServerNarrowing::Peers(texts)
                    }
                };
                match self.host.narrow_listener(grant, narrowing) {
                    Ok(grant) => {
                        let value = self.narrowed_value(self.payload_kind(out, 0)?, grant, 0)?;
                        self.tagged(out, 0, value)
                    }
                    Err(rava_host::NarrowingIssue::Limit { resource, limit }) => Err(
                        RuntimeError::budget(resource, limit as u64, Some(limit as u64 + 1)),
                    ),
                    Err(_) => self.server_failure(out, ServerIssue::Denied),
                }
            }
            445 | 446 | 449 => {
                let grant = match self.grant_value(args[0].0, args[0].1, Kind::HttpServer) {
                    Ok(g) => g,
                    Err(_) => return self.server_failure(out, ServerIssue::Denied),
                };
                if code == 449 {
                    return match self.host.stop_http_server(grant, StopReason::Requested) {
                        Ok(()) => self.tagged(out, 0, 0),
                        Err(e) => self.server_failure(out, e),
                    };
                }
                if code == 445 {
                    return match self.host.http_server(grant, false) {
                        Ok(server) => {
                            let kind = self.payload_kind(out, 0)?;
                            let mut values = self.vector(server.addresses().len())?;
                            for addr in server.addresses() {
                                values.push(self.allocate_string(addr.to_string())?);
                            }
                            let list = self.build_list(kind, &values)?;
                            self.tagged(out, 0, list)
                        }
                        Err(e) => self.server_failure(out, e),
                    };
                }
                let wait = match self.io_wait(args[1].0, args[1].1)? {
                    Ok(wait) => wait,
                    Err(_) => return self.server_failure(out, ServerIssue::UnsupportedWait),
                };
                let cancellation = self.task_cancellation();
                let task = self.resource_task;
                let received = self.host_resource_call(4096, "http reply", |host, b| {
                    Ok((
                        host.http_accept(grant, wait, &cancellation, task, b),
                        b.bytes,
                    ))
                })?;
                let (received, charge) = match received {
                    Ok(result) => result,
                    Err(_) => return self.server_failure(out, ServerIssue::Busy),
                };
                let accepted = self.payload_kind(out, 0)?;
                match received {
                    Ok(Received::Arrived { request, reply }) => {
                        let arrival = self.payload_kind(accepted, 0)?;
                        let built = (|| {
                            let request =
                                self.server_request(self.field_kind(arrival, 0)?, request)?;
                            let reply = self.database_owner_value(
                                self.field_kind(arrival, 1)?,
                                reply,
                                charge,
                            )?;
                            let value = self.build_record(arrival, &[request, reply])?;
                            self.named_case(accepted, "Arrived", value)
                        })();
                        if built.is_err() {
                            self.host.discard_file_resource(reply, task);
                        }
                        let value = built?;
                        self.tagged(out, 0, value)
                    }
                    Ok(Received::Idle) => {
                        let value = self.named_case(accepted, "Idle", 0)?;
                        self.tagged(out, 0, value)
                    }
                    Ok(Received::Stopped) => {
                        let value = self.named_case(accepted, "Stopped", 0)?;
                        self.tagged(out, 0, value)
                    }
                    Err(e) => self.server_failure(out, e),
                }
            }
            447 | 448 => {
                let (handle, token) = self.io_resource(args[0].0, args[0].1)?;
                let response = if code == 447 {
                    Some(self.server_response(args[1].0, args[1].1)?)
                } else {
                    None
                };
                self.io_handles.remove(&handle);
                self.files_release_charge(handle);
                match self.host.http_respond(token, response, self.resource_task) {
                    Ok(()) => self.tagged(out, 0, 0),
                    Err(e) => self.server_failure(out, e),
                }
            }
            450 | 451 => {
                let (entries, list_kind) = if code == 450 {
                    args[0]
                } else {
                    (
                        self.rf(args[1].0, args[1].1, 0)?,
                        self.field_kind(args[1].1, 0)?,
                    )
                };
                let entry_kind = self.list_shape(list_kind)?.1;
                let values = self.list_values(entries, list_kind)?;
                let mut routes = Vec::new();
                self.temporary(values.len().saturating_mul(256), values.len())?;
                for v in &values {
                    routes.push((
                        self.server_method(
                            self.rf(*v, entry_kind, 0)?,
                            self.field_kind(entry_kind, 0)?,
                        )?,
                        self.get_string(self.rf(*v, entry_kind, 1)?)?.to_owned(),
                    ));
                }
                let routes = match server::routes::Routes::new(&routes) {
                    Ok(r) => r,
                    Err(e) => return self.server_failure(out, e),
                };
                if code == 450 {
                    let table = self.build_record(self.payload_kind(out, 0)?, &[entries])?;
                    return self.tagged(out, 0, table);
                }
                let method = self.server_method(
                    self.rf(args[0].0, args[0].1, 0)?,
                    self.field_kind(args[0].1, 0)?,
                )?;
                let selected =
                    routes.select(method, self.get_string(self.rf(args[0].0, args[0].1, 1)?)?);
                let routed = self.payload_kind(out, 0)?;
                let value = match selected {
                    Ok(server::routes::Routed::Matched { index, parameters }) => {
                        let matched = self.payload_kind(routed, 0)?;
                        let name = self.rf(values[index], entry_kind, 2)?;
                        let pairs = self.server_pairs(self.field_kind(matched, 1)?, &parameters)?;
                        let value = self.build_record(matched, &[name, pairs])?;
                        self.named_case(routed, "Matched", value)?
                    }
                    Ok(server::routes::Routed::Respond(response)) => {
                        let response =
                            self.server_response_value(self.payload_kind(routed, 1)?, response)?;
                        self.named_case(routed, "Respond", response)?
                    }
                    Err(e) => return self.server_failure(out, e),
                };
                self.tagged(out, 0, value)
            }
            452..=454 => {
                let status_arg = if code == 454 { 0 } else { 1 };
                let status = self
                    .ri(args[status_arg].0, args[status_arg].1)?
                    .to_u16()
                    .unwrap_or(0);
                let body = match code {
                    452 => {
                        let s = self.get_string(args[0].0)?;
                        self.temporary(s.len(), 1)?;
                        self.get_string(args[0].0)?.as_bytes().to_vec()
                    }
                    453 => self.byte_data(args[0].0, args[0].1)?,
                    _ => vec![],
                };
                let headers = if code == 454 {
                    vec![]
                } else {
                    let media = if code == 452 {
                        "text/plain; charset=utf-8".to_owned()
                    } else {
                        self.get_string(args[2].0)?.to_owned()
                    };
                    if http_header_invalid(&media) {
                        return self.server_failure(out, ServerIssue::InvalidResponse);
                    }
                    vec![("content-type".into(), media.into_bytes())]
                };
                let kind = if code == 453 {
                    self.payload_kind(out, 0)?
                } else {
                    out
                };
                let value = self.server_response_value(
                    kind,
                    server::Response {
                        status,
                        headers,
                        body,
                        compress: true,
                    },
                )?;
                if code == 453 {
                    self.tagged(out, 0, value)
                } else {
                    Ok(value)
                }
            }
            455 | 456 => {
                let wanted = if code == 455 {
                    self.http_carrier_text(args[0].0, args[0].1)?
                } else {
                    self.get_string(args[0].0)?.to_owned()
                };
                let field = if code == 455 { 3 } else { 2 };
                let list_kind = self.field_kind(args[1].1, field)?;
                let entry = self.list_shape(list_kind)?.1;
                let mut matches = Vec::new();
                for value in self.list_values(self.rf(args[1].0, args[1].1, field)?, list_kind)? {
                    let name = if code == 455 {
                        self.http_carrier_text(
                            self.rf(value, entry, 0)?,
                            self.field_kind(entry, 0)?,
                        )?
                    } else {
                        self.get_string(self.rf(value, entry, 0)?)?.to_owned()
                    };
                    if (code == 455 && name.eq_ignore_ascii_case(&wanted))
                        || (code == 456 && name == wanted)
                    {
                        matches.push(self.rf(value, entry, 1)?);
                    }
                }
                self.build_list(out, &matches)
            }
            457 => {
                let body = self.byte_data(
                    self.rf(args[0].0, args[0].1, 4)?,
                    self.field_kind(args[0].1, 4)?,
                )?;
                match String::from_utf8(body) {
                    Ok(text) => {
                        let value = self.allocate_string(text)?;
                        self.tagged(out, 0, value)
                    }
                    Err(_) => self.server_failure(out, ServerIssue::InvalidRequest),
                }
            }
            458 => {
                let context = self
                    .http_contexts
                    .get(&args[0].0)
                    .ok_or(RuntimeError::InvalidHandle)?;
                Ok(u64::from(context.check().is_err()))
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    pub fn serve_http<F>(&mut self, call: ServeCall, execute: F) -> Result<u64, RuntimeError>
    where
        F: Fn(&mut Runtime, u64, u64, u64) -> Result<u64, RuntimeError> + Sync,
    {
        self.collection_transaction(|parent| parent.serve_http_inner(call, &execute))
    }
    fn serve_http_inner<F>(&mut self, call: ServeCall, execute: &F) -> Result<u64, RuntimeError>
    where
        F: Fn(&mut Runtime, u64, u64, u64) -> Result<u64, RuntimeError> + Sync,
    {
        rava_core::httpserver::validate_serve(
            self,
            &call.arguments.map(|p| p.1),
            call.output,
            call.closure,
            call.request,
            call.context,
            call.callback_result,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let required = 4 | call.effects;
        let allowed = self.effect_frames.last().copied().unwrap_or(0);
        if required & !allowed != 0 {
            return Err(RuntimeError::Host(rava_host::HostError::effects(
                "serve",
                effect_names(required),
                effect_names(allowed),
            )));
        }
        let grant =
            match self.grant_value(call.arguments[0].0, call.arguments[0].1, Kind::HttpServer) {
                Ok(g) => g,
                Err(_) => return self.server_failure(call.output, ServerIssue::Denied),
            };
        let server = match self.host.http_server(grant, true) {
            Ok(s) => s,
            Err(e) => return self.server_failure(call.output, e),
        };
        let dispatcher = match server.acquire_dispatcher() {
            Ok(d) => d,
            Err(e) => return self.server_failure(call.output, e),
        };
        let snapshot = self.snapshot(
            &[call.arguments[1], call.arguments[2]],
            self.task_limits.transfer_bytes,
        )?;
        let schemas = self.task_schemas();
        let host = Mutex::new(self.host.fork_task().map_err(RuntimeError::Host)?);
        let grants = self.grants.clone();
        let limits = self.limits;
        let task_limits = self.task_limits;
        let heap = self.heap_budget;
        let budgets = self.budgets;
        let (audio, images, services) = (self.audio_limits, self.image_limits, self.service_limits);
        let cancellation = self.task_cancellation();
        let signal = match rava_host::test_process::SignalCancellation::shared() {
            Ok(s) => s,
            Err(_) => return self.server_failure(call.output, ServerIssue::Unavailable),
        };
        let done = std::sync::atomic::AtomicBool::new(false);
        let failed = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            // A scoped observer shares the launcher's signal owner and stays alive through drain.
            scope.spawn(|| {
                while !done.load(std::sync::atomic::Ordering::Acquire) {
                    if cancellation.is_cancelled() {
                        server.stop(StopReason::Requested);
                    }
                    if signal.signal().is_some() {
                        server.stop(StopReason::Signal);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
            let mut workers = Vec::new();
            for _ in 0..server.policy().limits.workers {
                let spawned = std::thread::Builder::new()
                    .name("rava-http-handler".into())
                    .stack_size(task_limits.stack_bytes)
                    .spawn_scoped(scope, || {
                        loop {
                            let arrived = match dispatcher.accept(Duration::from_millis(20)) {
                                Ok(Accepted::Arrived(a)) => a,
                                Ok(Accepted::Idle) => continue,
                                Ok(Accepted::Stopped) => break,
                                Err(ServerIssue::Busy) => {
                                    std::thread::yield_now();
                                    continue;
                                }
                                Err(_) => {
                                    server.stop(StopReason::Unavailable);
                                    break;
                                }
                            };
                            let mut child = Runtime::with_heap_budget(limits, heap)
                                .with_budgets(budgets)
                                .with_task_limits(task_limits);
                            child.audio_limits = audio;
                            child.image_limits = images;
                            child.service_limits = services;
                            child.execution_cancellation =
                                Some(rava_host::transport::Cancellation::linked(vec![
                                    cancellation.clone(),
                                    arrived.request.context.cancellation.clone(),
                                ]));
                            child.install_task_schemas(&schemas);
                            let result =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    child.install_host(
                                        host.lock()
                                            .map_err(|_| RuntimeError::InvalidHandle)?
                                            .fork_task()
                                            .map_err(RuntimeError::Host)?,
                                        grants.clone(),
                                    )?;
                                    child.enter()?;
                                    let context = child.import_snapshot(
                                        &snapshot,
                                        call.arguments[1].0,
                                        call.context,
                                    )?;
                                    let closure = child.import_snapshot(
                                        &snapshot,
                                        call.arguments[2].0,
                                        call.closure,
                                    )?;
                                    let request =
                                        child.server_request(call.request, arrived.request)?;
                                    let value = execute(&mut child, closure, request, context)?;
                                    child.validate_value(value, call.callback_result)?;
                                    child.server_response(value, call.callback_result)
                                }));
                            match result {
                                Ok(Ok(response)) => {
                                    let _ = arrived.reply.respond(response);
                                }
                                _ => arrived.reply.fault(),
                            }
                        }
                    });
                match spawned {
                    Ok(worker) => workers.push(worker),
                    Err(_) => {
                        failed.store(true, std::sync::atomic::Ordering::Release);
                        server.stop(StopReason::Unavailable);
                        break;
                    }
                }
            }
            for worker in workers {
                if worker.join().is_err() {
                    failed.store(true, std::sync::atomic::Ordering::Release);
                    server.stop(StopReason::Unavailable);
                }
            }
            // The host bounds the final socket drain independently of worker completion.
            let until = Instant::now() + server.policy().limits.drain;
            while !server.is_drained() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            done.store(true, std::sync::atomic::Ordering::Release);
        });
        if failed.load(std::sync::atomic::Ordering::Acquire) {
            return self.server_failure(call.output, ServerIssue::Unavailable);
        }
        let report = server.report();
        let kind = self.payload_kind(call.output, 0)?;
        let counts = [
            report.accepted,
            report.served,
            report.status_classes[0],
            report.status_classes[1],
            report.status_classes[2],
            report.status_classes[3],
            report.handler_faults,
            report.cancellations,
            report.refused,
            u64::try_from(report.longest.as_nanos()).unwrap_or(u64::MAX),
        ];
        let mut values = Vec::new();
        for (i, count) in counts.into_iter().enumerate() {
            values.push(self.wrapped_int(self.field_kind(kind, i)?, BigInt::from(count))?);
        }
        values.push(self.named_case(
            self.field_kind(kind, 10)?,
            &format!("{:?}", report.reason),
            0,
        )?);
        let value = self.build_record(kind, &values)?;
        self.tagged(call.output, 0, value)
    }
}
fn http_header_invalid(value: &str) -> bool {
    value
        .as_bytes()
        .iter()
        .any(|b| *b == 0 || *b == b'\r' || *b == b'\n' || (*b < 32 && *b != b'\t') || *b == 127)
}
