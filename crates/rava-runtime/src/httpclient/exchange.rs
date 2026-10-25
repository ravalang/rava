//! Checked values for explicit cookie storage and multi-hop exchanges.
use super::*;
use rava_host::http_client::{
    WireMetadata,
    cookies::{CookieContext, CookieJar, CookieLimits},
    exchange::{Exchange, ExchangeIssue, ExchangeOptions},
};

impl Runtime {
    fn cookie_value(&mut self, value: u64, kind: u32) -> Result<CookieJar, RuntimeError> {
        let bytes = self.byte_data(self.rf(value, kind, 0)?, self.field_kind(kind, 0)?)?;
        self.codec_work(bytes.len())?;
        self.temporary(bytes.len().saturating_mul(8), 1)?;
        CookieJar::decode(&bytes).ok_or(RuntimeError::InvalidKind)
    }
    fn cookie_result(&mut self, jar: &CookieJar, kind: u32) -> Result<u64, RuntimeError> {
        let encoded = jar.encode();
        self.codec_work(encoded.len())?;
        let bytes = self.wrapped_bytes(self.field_kind(kind, 0)?, &encoded)?;
        self.build_record(kind, &[bytes])
    }
    fn exchange_nat(
        &self,
        value: u64,
        kind: u32,
        field: usize,
    ) -> Result<Option<usize>, RuntimeError> {
        Ok(self
            .ri(self.rf(value, kind, field)?, self.field_kind(kind, field)?)?
            .to_usize())
    }
    pub(super) fn http_exchange_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        if code == 459 {
            let (value, kind) = args[0];
            let bounds = (0..4)
                .map(|i| self.exchange_nat(value, kind, i))
                .collect::<Result<Vec<_>, _>>()?;
            let jar = bounds
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .and_then(|n| {
                    CookieJar::new(CookieLimits {
                        cookies: n[0],
                        per_domain: n[1],
                        cookie_bytes: n[2],
                        jar_bytes: n[3],
                    })
                });
            return match jar {
                Some(jar) => {
                    let value = self.cookie_result(&jar, self.payload_kind(out, 0)?)?;
                    self.tagged(out, 0, value)
                }
                None => {
                    let issue = self.named_case(self.payload_kind(out, 1)?, "InvalidLimits", 0)?;
                    self.tagged(out, 1, issue)
                }
            };
        }
        if code == 460 {
            let jar = self.cookie_value(args[0].0, args[0].1)?;
            return self.wrapped_bytes(out, &jar.encode());
        }
        if code == 461 {
            let bytes = self.byte_data(args[0].0, args[0].1)?;
            self.codec_work(bytes.len())?;
            self.temporary(bytes.len().saturating_mul(8), 1)?;
            return match CookieJar::decode(&bytes) {
                Some(jar) => {
                    let value = self.cookie_result(&jar, self.payload_kind(out, 0)?)?;
                    self.tagged(out, 0, value)
                }
                None => {
                    let issue = self.named_case(self.payload_kind(out, 1)?, "InvalidData", 0)?;
                    self.tagged(out, 1, issue)
                }
            };
        }
        if code == 462 {
            let left = self.cookie_value(args[0].0, args[0].1)?;
            let right = self.cookie_value(args[1].0, args[1].1)?;
            return self.cookie_result(&left.merge(&right), out);
        }
        let request = self.http_request_value(args[0].0, args[0].1)?;
        let (value, kind) = args[1];
        let hops = self.exchange_nat(value, kind, 1)?;
        let bytes = self.exchange_nat(value, kind, 2)?;
        let hk = self.field_kind(kind, 4)?;
        let element = self.list_shape(hk)?.1;
        let mut headers = Vec::new();
        for h in self.list_values(self.rf(value, kind, 4)?, hk)? {
            headers.push(self.http_carrier_text(h, element)?);
        }
        let ck = self.field_kind(kind, 5)?;
        let cookie = self.variant(self.rf(value, kind, 5)?, ck)?;
        let cookies = cookie
            .payload
            .map(|v| self.cookie_value(v, self.payload_kind(ck, 0)?))
            .transpose()?;
        let sk = self.field_kind(kind, 6)?;
        let context = self.variant(self.rf(value, kind, 6)?, sk)?;
        let cookie_context = match context.payload {
            Some(v) => {
                let k = self.payload_kind(sk, 0)?;
                Some(CookieContext {
                    site: self.http_carrier_text(self.rf(v, k, 0)?, self.field_kind(k, 0)?)?,
                    navigation: self.rf(v, k, 1)? != 0,
                })
            }
            None => None,
        };
        let options = ExchangeOptions {
            follow_redirects: self.rf(value, kind, 0)? != 0,
            maximum_hops: hops.unwrap_or(0),
            maximum_bytes: bytes.unwrap_or(0),
            allow_downgrade: self.rf(value, kind, 3)? != 0,
            cross_origin_headers: headers,
            cookies: cookies.clone(),
            cookie_context,
            decompress: self.rf(value, kind, 7)? != 0,
        };
        let empty = || Exchange {
            response: None,
            wire: WireMetadata::default(),
            hops: Vec::new(),
            cookies: cookies.clone(),
            ignored_cookies: 0,
            evicted_cookies: 0,
            received_bytes: 0,
            commitment: Commitment::NotSubmitted,
        };
        let grant = match self.grant_value(args[2].0, args[2].1, Kind::HttpClient) {
            Ok(g) => g,
            Err(_) => {
                return self.exchange_failure(
                    out,
                    ExchangeIssue::Transport(HttpIssue::Denied),
                    empty(),
                );
            }
        };
        if hops.is_none() || bytes.is_none() {
            return self.exchange_failure(out, ExchangeIssue::InvalidOptions, empty());
        }
        let deadline = match self.http_deadline(args[3].0, args[3].1)? {
            Ok(d) => d,
            Err(f) => {
                return self.exchange_failure(out, ExchangeIssue::Transport(f.issue), empty());
            }
        };
        match self
            .host
            .http_exchange(grant, request, options, deadline, self.task_cancellation())
        {
            Ok(result) => {
                let value = self.exchange_value(self.payload_kind(out, 0)?, result)?;
                self.tagged(out, 0, value)
            }
            Err(f) => self.exchange_failure(out, f.issue, f.progress),
        }
    }
    fn exchange_failure(
        &mut self,
        out: u32,
        issue: ExchangeIssue,
        progress: Exchange,
    ) -> Result<u64, RuntimeError> {
        let fk = self.payload_kind(out, 1)?;
        let ik = self.field_kind(fk, 0)?;
        let issue = match issue {
            ExchangeIssue::Transport(reason) => {
                let value = self.http_issue(self.payload_kind(ik, 0)?, reason)?;
                self.named_case(ik, "Transport", value)?
            }
            reason => self.named_case(ik, &format!("{reason:?}"), 0)?,
        };
        let progress = self.exchange_value(self.field_kind(fk, 1)?, progress)?;
        let value = self.build_record(fk, &[issue, progress])?;
        self.tagged(out, 1, value)
    }
    fn exchange_wire(&mut self, kind: u32, wire: WireMetadata) -> Result<u64, RuntimeError> {
        let lk = self.field_kind(kind, 0)?;
        let bk = self.list_shape(lk)?.1;
        let mut values = self.vector(wire.content_encoding.len())?;
        for bytes in wire.content_encoding {
            values.push(self.wrapped_bytes(bk, &bytes)?);
        }
        let encodings = self.build_list(lk, &values)?;
        let ok = self.field_kind(kind, 1)?;
        let length = match wire.content_length {
            Some(n) => {
                let v = self.wrapped_int(self.payload_kind(ok, 0)?, BigInt::from(n))?;
                self.tagged(ok, 0, v)?
            }
            None => self.tagged(ok, 1, 0)?,
        };
        let encoded =
            self.wrapped_int(self.field_kind(kind, 2)?, BigInt::from(wire.encoded_bytes))?;
        self.build_record(kind, &[encodings, length, encoded, u64::from(wire.decoded)])
    }
    fn exchange_value(&mut self, kind: u32, result: Exchange) -> Result<u64, RuntimeError> {
        let rk = self.field_kind(kind, 0)?;
        let response = match result.response {
            Some(r) => {
                let k = self.payload_kind(rk, 0)?;
                let status = self.natural(self.field_kind(k, 0)?, r.status as usize)?;
                let headers = self.http_received_headers(self.field_kind(k, 1)?, &r.headers)?;
                let body = self.wrapped_bytes(self.field_kind(k, 2)?, &r.body)?;
                let value = self.build_record(k, &[status, headers, body])?;
                self.tagged(rk, 0, value)?
            }
            None => self.tagged(rk, 1, 0)?,
        };
        let wire = self.exchange_wire(self.field_kind(kind, 1)?, result.wire)?;
        let lk = self.field_kind(kind, 2)?;
        let hk = self.list_shape(lk)?.1;
        let mut hops = self.vector(result.hops.len())?;
        for hop in result.hops {
            let status = self.natural(self.field_kind(hk, 0)?, hop.status as usize)?;
            let from = self.allocate_string(hop.from)?;
            let destination = self.allocate_string(hop.destination)?;
            let wire = self.exchange_wire(self.field_kind(hk, 3)?, hop.wire)?;
            hops.push(self.build_record(hk, &[status, from, destination, wire])?);
        }
        let hops = self.build_list(lk, &hops)?;
        let ck = self.field_kind(kind, 3)?;
        let cookies = match result.cookies {
            Some(jar) => {
                let v = self.cookie_result(&jar, self.payload_kind(ck, 0)?)?;
                self.tagged(ck, 0, v)?
            }
            None => self.tagged(ck, 1, 0)?,
        };
        let ignored = self.natural(self.field_kind(kind, 4)?, result.ignored_cookies)?;
        let evicted = self.natural(self.field_kind(kind, 5)?, result.evicted_cookies)?;
        let received = self.natural(self.field_kind(kind, 6)?, result.received_bytes)?;
        let commitment = self.named_case(
            self.field_kind(kind, 7)?,
            &format!("{:?}", result.commitment),
            0,
        )?;
        self.build_record(
            kind,
            &[
                response, wire, hops, cookies, ignored, evicted, received, commitment,
            ],
        )
    }
}
