//! `Rava.HttpClient`: requests under an HTTP grant, response and upload bodies on the shared
//! readers and writers, and narrowing. The host makes every check and owns the transport; these
//! kernels convert values and publish results.
use super::*;
mod exchange;
use num_traits::ToPrimitive;
use rava_host::extensions::ResourceRef;
use rava_host::http_client::{
    Commitment, HttpFailure, HttpIssue, HttpNarrowing, HttpRequest, StreamedHead,
};
use rava_host::http_policy::{HttpActions, Method};
use rava_host::{EffectiveWait, Kind};
use std::time::{Duration, Instant};

/// The grant kind HTTP streams are opened under.
const HTTP_GRANT: &str = "Rava.HttpClient.HttpGrant";

/// `Method`'s cases in their declared order.
const METHODS: [Method; 7] = [
    Method::Get,
    Method::Head,
    Method::Post,
    Method::Put,
    Method::Patch,
    Method::Delete,
    Method::Options,
];

/// An unbounded wait still ends; the profile's phase timeouts bound each stage within it.
const UNBOUNDED: Duration = Duration::from_secs(365 * 24 * 60 * 60);

impl Runtime {
    pub(super) fn http_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let kinds: Vec<_> = args.iter().map(|p| p.1).collect();
        rava_core::httpclient::validate_operation(self, code, &kinds, out)
            .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let op = rava_core::httpclient::OPERATIONS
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
            459..=463 => self.http_exchange_operation(code, args, out),
            403..=405 => self.http_request(code, args, out),
            406 => self.http_finish(args, out),
            407 => self.http_redirect_target(args, out),
            // The stream operations run the IO kernels they mirror.
            408 => self.domain_stream(149, HTTP_GRANT, args, out),
            409 => self.domain_stream(152, HTTP_GRANT, args, out),
            410 => self.domain_stream(150, HTTP_GRANT, args, out),
            411 => self.domain_stream(151, HTTP_GRANT, args, out),
            412 => self.http_abandon(args, out),
            413..=417 => self.http_narrowing(code, args, out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    /// The text a single-field carrier (Url, HeaderName, HeaderValue) holds.
    pub(super) fn http_carrier_text(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<String, RuntimeError> {
        let text = self.rf(value, kind, 0)?;
        let n = self.get_string(text)?.len();
        self.codec_work(n)?;
        self.temporary(n, 1)?;
        Ok(self.get_string(text)?.to_owned())
    }

    /// A request value as the host takes it.
    fn http_request_value(&mut self, value: u64, kind: u32) -> Result<HttpRequest, RuntimeError> {
        let method_kind = self.field_kind(kind, 0)?;
        let case = self.variant(self.rf(value, kind, 0)?, method_kind)?.case;
        let method = *METHODS.get(case).ok_or(RuntimeError::InvalidKind)?;
        let url_kind = self.field_kind(kind, 1)?;
        let url = self.http_carrier_text(self.rf(value, kind, 1)?, url_kind)?;
        let headers_kind = self.field_kind(kind, 2)?;
        let header_kind = self.list_shape(headers_kind)?.1;
        let (name_kind, value_kind) = (
            self.field_kind(header_kind, 0)?,
            self.field_kind(header_kind, 1)?,
        );
        let mut headers = Vec::new();
        for header in self.list_values(self.rf(value, kind, 2)?, headers_kind)? {
            let name = self.http_carrier_text(self.rf(header, header_kind, 0)?, name_kind)?;
            let text = self.http_carrier_text(self.rf(header, header_kind, 1)?, value_kind)?;
            headers.push((name, text.into_bytes()));
        }
        let body_kind = self.field_kind(kind, 3)?;
        let body = self.byte_data(self.rf(value, kind, 3)?, body_kind)?;
        Ok(HttpRequest {
            method,
            url,
            headers,
            body,
        })
    }

    /// The deadline a wait gives one call, or the failure a wait the client cannot honour gives.
    fn http_deadline(
        &self,
        value: u64,
        kind: u32,
    ) -> Result<Result<Instant, HttpFailure>, RuntimeError> {
        let unsupported = Err(HttpFailure {
            issue: HttpIssue::UnsupportedWait,
            commitment: Commitment::NotSubmitted,
        });
        Ok(match self.io_wait(value, kind)? {
            Ok(EffectiveWait::Until(at)) => Ok(at),
            Ok(EffectiveWait::Unbounded) => Ok(Instant::now()
                .checked_add(UNBOUNDED)
                .unwrap_or_else(Instant::now)),
            Ok(EffectiveWait::Immediate) | Err(_) => unsupported,
        })
    }

    /// `Outcome of T because HttpFailure` for one failure.
    fn http_failure(&mut self, out: u32, failure: HttpFailure) -> Result<u64, RuntimeError> {
        let failure_kind = self.payload_kind(out, 1)?;
        let issue_kind = self.field_kind(failure_kind, 0)?;
        let context_kind = self.field_kind(failure_kind, 1)?;
        let issue = self.http_issue(issue_kind, failure.issue)?;
        let commitment_kind = self.field_kind(context_kind, 0)?;
        let commitment = self.named_case(
            commitment_kind,
            match failure.commitment {
                Commitment::NotSubmitted => "NotSubmitted",
                Commitment::Unknown => "Unknown",
            },
            0,
        )?;
        let context = self.build_record(context_kind, &[commitment])?;
        let value = self.build_record(failure_kind, &[issue, context])?;
        self.tagged(out, 1, value)
    }

    /// An `HttpIssue` value; the host's cases have the module's names.
    pub(super) fn http_issue(&mut self, kind: u32, issue: HttpIssue) -> Result<u64, RuntimeError> {
        rava_core::standard::validate_pattern(
            self,
            &rava_core::resources::Pattern::parse("Rava.HttpClient.HttpIssue"),
            kind,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        self.named_case(kind, &format!("{issue:?}"), 0)
    }

    /// An `UploadReceipt` value.
    pub(super) fn http_receipt(&mut self, kind: u32, sent: u64) -> Result<u64, RuntimeError> {
        rava_core::standard::validate_pattern(
            self,
            &rava_core::resources::Pattern::parse("Rava.HttpClient.UploadReceipt"),
            kind,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let sent = self.wrapped_int(self.field_kind(kind, 0)?, BigInt::from(sent))?;
        self.build_record(kind, &[sent])
    }

    /// A list of received headers. A header name the host received is always a valid name.
    pub(super) fn http_received_headers(
        &mut self,
        kind: u32,
        headers: &[(String, Vec<u8>)],
    ) -> Result<u64, RuntimeError> {
        let header_kind = self.list_shape(kind)?.1;
        let (name_kind, value_kind) = (
            self.field_kind(header_kind, 0)?,
            self.field_kind(header_kind, 1)?,
        );
        let mut values = self.vector(headers.len())?;
        for (name, value) in headers {
            self.codec_work(name.len() + value.len())?;
            let name = self.wrapped_string(name_kind, name.clone())?;
            let value = self.wrapped_bytes(value_kind, value)?;
            values.push(self.build_record(header_kind, &[name, value])?);
        }
        self.build_list(kind, &values)
    }

    /// `send request`, `open response` and `open upload`.
    fn http_request(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (request, request_kind) = args[0];
        let grant_at = if code == 405 { 2 } else { 1 };
        let (wait, wait_kind) = args[grant_at + 1];
        let request = self.http_request_value(request, request_kind)?;
        let grant = match self.grant_value(args[grant_at].0, args[grant_at].1, Kind::HttpClient) {
            Ok(grant) => grant,
            Err(_) => {
                return self.http_failure(
                    out,
                    HttpFailure {
                        issue: HttpIssue::Denied,
                        commitment: Commitment::NotSubmitted,
                    },
                );
            }
        };
        let deadline = match self.http_deadline(wait, wait_kind)? {
            Ok(deadline) => deadline,
            Err(failure) => return self.http_failure(out, failure),
        };
        let cancellation = self.task_cancellation();
        if code == 403 {
            return match self.host.http_send(grant, request, deadline, cancellation) {
                Ok(response) => {
                    let response_kind = self.payload_kind(out, 0)?;
                    let status =
                        self.natural(self.field_kind(response_kind, 0)?, response.status as usize)?;
                    let headers = self.http_received_headers(
                        self.field_kind(response_kind, 1)?,
                        &response.headers,
                    )?;
                    let body =
                        self.wrapped_bytes(self.field_kind(response_kind, 2)?, &response.body)?;
                    let value = self.build_record(response_kind, &[status, headers, body])?;
                    self.tagged(out, 0, value)
                }
                Err(failure) => self.http_failure(out, failure),
            };
        }
        let length = if code == 405 {
            let (value, kind) = args[1];
            let node = self.variant(value, kind)?;
            match (node.case, node.payload) {
                (0, Some(payload)) => Some(
                    self.ri(payload, self.payload_kind(kind, 0)?)?
                        .to_u64()
                        .unwrap_or(u64::MAX),
                ),
                (1, None) => None,
                _ => return Err(RuntimeError::InvalidKind),
            }
        } else {
            None
        };
        let task = self.resource_task;
        let slot = self.files_resource_slot()?;
        let table_before = self.file_table_charge;
        let opened = self.host_resource_call(4096, "network", |h, b| {
            let opened = if code == 404 {
                h.http_open_response(grant, request, deadline, cancellation, task, b)
                    .map(Opened::Response)
            } else {
                h.http_open_upload(grant, request, length, deadline, cancellation, task, b)
                    .map(Opened::Upload)
            };
            Ok((opened, b.bytes))
        })?;
        let (opened, bytes) = match opened {
            Ok(value) => value,
            Err(_) => {
                return self.http_failure(
                    out,
                    HttpFailure {
                        issue: HttpIssue::Denied,
                        commitment: Commitment::NotSubmitted,
                    },
                );
            }
        };
        let bytes = bytes - (self.file_table_charge - table_before);
        match opened {
            Ok(Opened::Response(head)) => self.http_streamed(out, head, bytes, slot),
            Ok(Opened::Upload(token)) => {
                let upload_kind = self.payload_kind(out, 0)?;
                let writer_kind = self.field_kind(upload_kind, 0)?;
                let writer = self.http_stream_value(writer_kind, token, bytes, slot)?;
                let value = self.build_record(upload_kind, &[writer])?;
                self.tagged(out, 0, value)
            }
            Err(failure) => {
                self.collection_temporary = self.collection_temporary.saturating_sub(bytes);
                self.http_failure(out, failure)
            }
        }
    }

    /// A reader or writer value naming `token`, charged like a file stream until it settles.
    fn http_stream_value(
        &mut self,
        kind: u32,
        token: ResourceRef,
        bytes: usize,
        slot: usize,
    ) -> Result<u64, RuntimeError> {
        let mut handle = None;
        let mut charged = false;
        let result = (|| {
            self.collection_temporary = self
                .collection_temporary
                .checked_sub(bytes)
                .ok_or(RuntimeError::InvalidKind)?;
            self.charged_bytes = self.revised_charge(0, bytes)?;
            charged = true;
            let value = self.io_value(kind, token)?;
            let (id, _) = self.io_resource(value, kind)?;
            handle = Some(id);
            self.file_resource_charges[slot] = (id, bytes);
            Ok(value)
        })();
        if result.is_err() {
            self.host.discard_file_resource(token, self.resource_task);
            if let Some(id) = handle {
                self.io_handles.remove(&id);
                self.files_release_charge(id);
            } else if charged {
                self.charged_bytes -= bytes;
            }
        }
        result
    }

    /// `Outcome of StreamedResponse because HttpFailure` for a response whose head arrived.
    fn http_streamed(
        &mut self,
        out: u32,
        head: StreamedHead,
        bytes: usize,
        slot: usize,
    ) -> Result<u64, RuntimeError> {
        let streamed_kind = self.payload_kind(out, 0)?;
        let reader_kind = self.field_kind(streamed_kind, 2)?;
        let reader = self.http_stream_value(reader_kind, head.body, bytes, slot)?;
        let built = (|| {
            let status = self.natural(self.field_kind(streamed_kind, 0)?, head.status as usize)?;
            let headers =
                self.http_received_headers(self.field_kind(streamed_kind, 1)?, &head.headers)?;
            let value = self.build_record(streamed_kind, &[status, headers, reader])?;
            self.tagged(out, 0, value)
        })();
        if built.is_err()
            && let Ok((handle, token)) = self.io_resource(reader, reader_kind)
        {
            let _ = self.close_direction(handle, token);
        }
        built
    }

    /// `finish upload`: the upload's writer is consumed on every result.
    fn http_finish(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        let [(upload, upload_kind), (wait, wait_kind)] =
            args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
        let writer_kind = self.field_kind(upload_kind, 0)?;
        let (handle, token) = self.io_resource(self.rf(upload, upload_kind, 0)?, writer_kind)?;
        let deadline = self.http_deadline(wait, wait_kind)?;
        let cancellation = self.task_cancellation();
        let task = self.resource_task;
        self.io_handles.remove(&handle);
        self.files_release_charge(handle);
        let deadline = match deadline {
            Ok(deadline) => deadline,
            Err(failure) => {
                let _ = self.host.close_resource(token, task);
                return self.http_failure(out, failure);
            }
        };
        let slot = self.files_resource_slot()?;
        let table_before = self.file_table_charge;
        let finished = self.host_resource_call(4096, "network", |h, b| {
            Ok((
                h.http_finish_upload(token, deadline, cancellation, task, b),
                b.bytes,
            ))
        })?;
        let (finished, bytes) = match finished {
            Ok(value) => value,
            Err(_) => {
                return self.http_failure(
                    out,
                    HttpFailure {
                        issue: HttpIssue::Denied,
                        commitment: Commitment::Unknown,
                    },
                );
            }
        };
        let bytes = bytes - (self.file_table_charge - table_before);
        match finished {
            Ok(head) => self.http_streamed(out, head, bytes, slot),
            Err(failure) => {
                self.collection_temporary = self.collection_temporary.saturating_sub(bytes);
                self.http_failure(out, failure)
            }
        }
    }

    /// `abandon upload`: close the upload's writer, which abandons the request.
    fn http_abandon(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        let [(upload, upload_kind)] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
        let writer_kind = self.field_kind(upload_kind, 0)?;
        let (handle, token) = self.io_resource(self.rf(upload, upload_kind, 0)?, writer_kind)?;
        let result = self.close_direction(handle, token)?;
        self.close_outcome(out, result)
    }

    /// `redirect target`.
    fn http_redirect_target(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        let [
            (status, status_kind),
            (headers, headers_kind),
            (from, from_kind),
        ] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
        let status = self.ri(status, status_kind)?.to_u16().unwrap_or(0);
        let header_kind = self.list_shape(headers_kind)?.1;
        let name_kind = self.field_kind(header_kind, 0)?;
        let value_kind = self.field_kind(header_kind, 1)?;
        let mut received = Vec::new();
        for header in self.list_values(headers, headers_kind)? {
            let name = self.http_carrier_text(self.rf(header, header_kind, 0)?, name_kind)?;
            let value = self.byte_data(self.rf(header, header_kind, 1)?, value_kind)?;
            received.push((name, value));
        }
        let from = self.http_carrier_text(from, from_kind)?;
        match rava_host::http_client::redirect_target(status, &received, &from) {
            Some(target) => {
                let url_kind = self.payload_kind(out, 0)?;
                self.codec_work(target.len())?;
                let url = self.wrapped_string(url_kind, target)?;
                self.tagged(out, 0, url)
            }
            None => self.new_variant(out, 1, 0, NO_PAYLOAD),
        }
    }

    /// `narrow http to origins`, `narrow http to paths`, `restrict http` and the limits.
    fn http_narrowing(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (grant_value, grant_kind) = args[args.len() - 1];
        let denied = |runtime: &mut Self| {
            let kind = runtime.payload_kind(out, 1)?;
            let issue = runtime.http_issue(kind, HttpIssue::Denied)?;
            runtime.tagged(out, 1, issue)
        };
        let grant = match self.grant_value(grant_value, grant_kind, Kind::HttpClient) {
            Ok(grant) => grant,
            Err(_) => return denied(self),
        };
        let narrowing = match code {
            413 | 414 => {
                let (list, list_kind) = args[0];
                let element = self.list_shape(list_kind)?.1;
                let mut texts = Vec::new();
                for value in self.list_values(list, list_kind)? {
                    texts.push(if code == 413 {
                        self.http_carrier_text(value, element)?
                    } else {
                        let n = self.get_string(value)?.len();
                        self.codec_work(n)?;
                        self.get_string(value)?.to_owned()
                    });
                }
                if code == 413 {
                    HttpNarrowing::Origins(texts)
                } else {
                    HttpNarrowing::Paths(texts)
                }
            }
            415 => {
                let (list, list_kind) = args[0];
                let element = self.list_shape(list_kind)?.1;
                let mut methods = Vec::new();
                for value in self.list_values(list, list_kind)? {
                    let case = self.variant(value, element)?.case;
                    methods.push(*METHODS.get(case).ok_or(RuntimeError::InvalidKind)?);
                }
                let (list, list_kind) = args[1];
                let element = self.list_shape(list_kind)?.1;
                let mut actions = HttpActions::default();
                for value in self.list_values(list, list_kind)? {
                    match self.variant(value, element)?.case {
                        0 => actions.request = true,
                        1 => actions.send_body = true,
                        2 => actions.receive_body = true,
                        _ => return Err(RuntimeError::InvalidKind),
                    }
                }
                HttpNarrowing::Restrict { methods, actions }
            }
            // A total beyond 64 bits is no tighter than no total.
            416 | 417 => {
                let total = self.ri(args[0].0, args[0].1)?.to_u64().unwrap_or(u64::MAX);
                if code == 416 {
                    HttpNarrowing::Uploads(total)
                } else {
                    HttpNarrowing::Downloads(total)
                }
            }
            _ => return Err(RuntimeError::InvalidKind),
        };
        match self.host.narrow_http(grant, narrowing) {
            Ok(narrowed) => {
                let value = self.narrowed_value(self.payload_kind(out, 0)?, narrowed, 0)?;
                self.tagged(out, 0, value)
            }
            Err(rava_host::NarrowingIssue::Limit { resource, limit }) => Err(RuntimeError::budget(
                resource,
                limit as u64,
                Some(limit as u64 + 1),
            )),
            Err(_) => denied(self),
        }
    }
}

/// What opening a stream produced.
enum Opened {
    Response(StreamedHead),
    Upload(ResourceRef),
}
