//! Immutable URL/header/cookie kernels behind the closed standard bridge.
use super::protocol_codec::{self as codec, Issue};
use super::string_unicode::Meter;
use super::*;
use url::Url;

struct UrlBuffer {
    value: Url,
    storage: usize,
}
impl std::ops::Deref for UrlBuffer {
    type Target = Url;
    fn deref(&self) -> &Url {
        &self.value
    }
}
impl std::ops::DerefMut for UrlBuffer {
    fn deref_mut(&mut self) -> &mut Url {
        &mut self.value
    }
}
trait Scratch {
    fn bytes(&self) -> usize;
}
impl Scratch for String {
    fn bytes(&self) -> usize {
        self.capacity()
    }
}
impl<T> Scratch for Vec<T> {
    fn bytes(&self) -> usize {
        self.capacity() * std::mem::size_of::<T>()
    }
}
impl Scratch for UrlBuffer {
    fn bytes(&self) -> usize {
        self.storage
    }
}
impl<T: Scratch, E> Scratch for Result<T, E> {
    fn bytes(&self) -> usize {
        self.as_ref().map_or(0, Scratch::bytes)
    }
}
impl<T: Scratch> Scratch for Option<T> {
    fn bytes(&self) -> usize {
        self.as_ref().map_or(0, Scratch::bytes)
    }
}
impl Scratch for usize {
    fn bytes(&self) -> usize {
        0
    }
}
impl Scratch for (Issue, usize) {
    fn bytes(&self) -> usize {
        0
    }
}
impl Scratch for (usize, usize) {
    fn bytes(&self) -> usize {
        0
    }
}
impl Scratch for () {
    fn bytes(&self) -> usize {
        0
    }
}

impl Runtime {
    fn protocol_scratch(&mut self, bytes: usize) -> Result<(), RuntimeError> {
        self.temporary(bytes, 1).map_err(|e| match e {
            RuntimeError::Limit(mut l) => {
                l.resource = "String scratch bytes";
                RuntimeError::Limit(l)
            }
            e => e,
        })
    }
    fn protocol_meter<T: Scratch>(
        &mut self,
        f: impl FnOnce(&mut Meter<'_>) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        let cancellation = self.task_cancellation();
        let mut meter = Meter {
            steps: &mut self.steps,
            maximum_steps: self.limits.steps,
            available: self
                .heap_budget
                .saturating_sub(self.charged_bytes)
                .saturating_sub(self.collection_temporary),
            scratch: 0,
            string_bytes: self.budgets.string_bytes,
            cancellation: Some(&cancellation),
        };
        let value = f(&mut meter)?;
        let scratch = value.bytes();
        self.protocol_scratch(scratch)?;
        Ok(value)
    }
    fn protocol_read<T: Scratch>(
        &mut self,
        a: u64,
        b: Option<u64>,
        f: impl FnOnce(&str, Option<&str>, &mut Meter<'_>) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        let (value, scratch) = self.string_read(a, b, |a, b, m| {
            let value = f(a, b, m)?;
            let scratch = value.bytes();
            Ok((value, scratch))
        })?;
        self.protocol_scratch(scratch)?;
        Ok(value)
    }
    fn protocol_field(
        &mut self,
        arg: (u64, u32),
        role: u8,
        field: usize,
    ) -> Result<u64, RuntimeError> {
        self.expect_role(arg.1, role)?;
        self.tick()?;
        let value = self.rf(arg.0, arg.1, field)?;
        self.get_string(value)?;
        Ok(value)
    }
    fn protocol_publish(&mut self, value: String) -> Result<u64, RuntimeError> {
        let reserved = value.capacity();
        self.protocol_publish_reserved(value, reserved)
    }
    fn protocol_publish_reserved(
        &mut self,
        value: String,
        reserved: usize,
    ) -> Result<u64, RuntimeError> {
        // Managed Strings charge their length. Compact parser/decoder spare capacity
        // while both the original and possible replacement allocation are admitted.
        let extra = if value.capacity() != value.len() {
            value.len()
        } else {
            0
        };
        self.protocol_scratch(extra)?;
        self.codec_work(extra)?;
        let value = value.into_boxed_str().into_string();
        self.collection_temporary = self
            .collection_temporary
            .checked_sub(reserved + extra)
            .ok_or(RuntimeError::InvalidKind)?;
        self.allocate_string(value)
    }
    fn protocol_vector<T>(&mut self, count: usize) -> Result<Vec<T>, RuntimeError> {
        let bytes = count
            .checked_mul(std::mem::size_of::<T>())
            .ok_or(RuntimeError::InvalidKind)?;
        self.protocol_scratch(bytes)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| RuntimeError::allocation("String scratch bytes", Some(bytes as u64)))?;
        Ok(values)
    }
    fn protocol_url_size(&self, length: usize) -> Result<(), RuntimeError> {
        self.protocol_size(length, true)
    }
    fn protocol_size(&self, length: usize, url: bool) -> Result<(), RuntimeError> {
        if length > self.budgets.string_bytes {
            return Err(RuntimeError::budget(
                "String bytes",
                self.budgets.string_bytes as u64,
                Some(length as u64),
            ));
        }
        if url && length > u32::MAX as usize {
            return Err(RuntimeError::budget(
                "URL parser bytes",
                u32::MAX as u64,
                Some(length as u64),
            ));
        }
        Ok(())
    }
    fn protocol_growth(
        &mut self,
        url: &mut UrlBuffer,
        length: usize,
        inserted: usize,
    ) -> Result<(), RuntimeError> {
        self.protocol_url_size(length)?;
        let bytes = inserted
            .checked_mul(6)
            .and_then(|n| n.checked_add(2))
            .ok_or(RuntimeError::InvalidKind)?;
        self.protocol_scratch(bytes)?;
        url.storage = url
            .storage
            .checked_add(bytes)
            .ok_or(RuntimeError::InvalidKind)?;
        self.numeric_poll()
    }
    fn protocol_text(&mut self, text: &str) -> Result<u64, RuntimeError> {
        self.codec_work(text.len())?;
        let value = self.protocol_meter(|m| {
            let mut s = codec::buffer(text.len(), m)?;
            s.push_str(text);
            Ok(s)
        })?;
        self.protocol_publish(value)
    }
    fn protocol_copy(&mut self, source: u64) -> Result<u64, RuntimeError> {
        let n = self.get_string(source)?.len();
        self.codec_work(n)?;
        self.string_copy(source, 0..n)
    }
    fn protocol_optional_text(
        &mut self,
        kind: u32,
        text: Option<&str>,
    ) -> Result<u64, RuntimeError> {
        if let Some(s) = text {
            let value = self.protocol_text(s)?;
            self.tagged(kind, 0, value)
        } else {
            self.tagged(kind, 1, 0)
        }
    }
    fn protocol_carrier(&mut self, kind: u32, text: String) -> Result<u64, RuntimeError> {
        let value = self.protocol_publish(text)?;
        self.build_record(kind, &[value])
    }
    fn protocol_url_result(&mut self, kind: u32, url: UrlBuffer) -> Result<u64, RuntimeError> {
        self.protocol_url_size(url.as_str().len())?;
        self.numeric_poll()?;
        self.codec_work(url.as_str().len())?;
        let value: String = url.value.into();
        let value = self.protocol_publish_reserved(value, url.storage)?;
        self.build_record(kind, &[value])
    }
    fn protocol_position(&mut self, kind: u32, at: usize) -> Result<u64, RuntimeError> {
        let index = self.string_new_index(self.field_kind(kind, 0)?, at)?;
        self.build_record(kind, &[index])
    }
    fn protocol_failure(
        &mut self,
        out: u32,
        case: usize,
        at: Option<usize>,
    ) -> Result<u64, RuntimeError> {
        let kind = self.payload_kind(out, 1)?;
        let payload = if let Some(at) = at {
            self.protocol_position(self.payload_kind(kind, case)?, at)?
        } else {
            0
        };
        let reason = self.tagged(kind, case, payload)?;
        self.tagged(out, 1, reason)
    }
    fn protocol_parse_failure(&mut self, out: u32, issue: Issue) -> Result<u64, RuntimeError> {
        match issue {
            Issue::Relative | Issue::Opaque => self.protocol_failure(out, 1, None),
            Issue::Url(case, at) => {
                let reason = self.payload_kind(out, 1)?;
                let inner = self.payload_kind(reason, 0)?;
                let payload = if let Some(at) = at {
                    self.protocol_position(self.payload_kind(inner, case)?, at)?
                } else {
                    0
                };
                let inner = self.tagged(inner, case, payload)?;
                let reason = self.tagged(reason, 0, inner)?;
                self.tagged(out, 1, reason)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    fn protocol_url(&mut self, arg: (u64, u32)) -> Result<UrlBuffer, RuntimeError> {
        let text = self.protocol_field(arg, 53, 0)?;
        self.protocol_read(text, None, |s, _, m| {
            let url = codec::parse(s, None, m)?.map_err(|_| RuntimeError::InvalidKind)?;
            if url.as_str() != s {
                return Err(RuntimeError::InvalidKind);
            }
            Ok(UrlBuffer {
                value: url,
                storage: s
                    .len()
                    .checked_mul(6)
                    .and_then(|n| n.checked_add(512))
                    .ok_or(RuntimeError::InvalidKind)?,
            })
        })
    }
    fn protocol_items(&mut self, mut value: u64, kind: u32) -> Result<Vec<u64>, RuntimeError> {
        let start = value;
        let (link, element) = self.list_shape(kind)?;
        let mut count = 0;
        loop {
            self.tick()?;
            let node = self.variant(value, kind)?;
            if node.case == 0 {
                break;
            }
            count += 1;
            if count > self.budgets.collection_entries {
                return Err(RuntimeError::budget(
                    "collection entries",
                    self.budgets.collection_entries as u64,
                    Some(count as u64),
                ));
            }
            value = self.rf(node.payload.ok_or(RuntimeError::InvalidKind)?, link, 1)?;
        }
        self.protocol_scratch(count * 8)?;
        let mut result = Vec::new();
        result.try_reserve_exact(count).map_err(|_| {
            RuntimeError::allocation("String scratch bytes", Some((count * 8) as u64))
        })?;
        value = start;
        for _ in 0..count {
            self.tick()?;
            let node = self.variant(value, kind)?;
            let node = node.payload.ok_or(RuntimeError::InvalidKind)?;
            result.push(self.project_record(node, link, 0, element)?);
            value = self.project_record(node, link, 1, kind)?;
        }
        Ok(result)
    }
    fn protocol_form(&mut self, arg: (u64, u32)) -> Result<String, RuntimeError> {
        self.protocol_form_after(arg, 0)
    }
    fn protocol_form_after(
        &mut self,
        arg: (u64, u32),
        prefix: usize,
    ) -> Result<String, RuntimeError> {
        let values = self.protocol_items(arg.0, arg.1)?;
        let prefix = if values.is_empty() { 0 } else { prefix };
        let (_, pair) = self.list_shape(arg.1)?;
        let mut size = prefix;
        for (i, &v) in values.iter().enumerate() {
            let a = self.project_record(v, pair, 0, self.field_kind(pair, 0)?)?;
            let b = self.project_record(v, pair, 1, self.field_kind(pair, 1)?)?;
            size += usize::from(i != 0) + 1;
            self.protocol_read(a, Some(b), |a, b, m| {
                codec::size(size, m)?;
                size = codec::encoded_length_with_prefix(a.as_bytes(), 4, size, m)?;
                size = codec::encoded_length_with_prefix(b.unwrap().as_bytes(), 4, size, m)?;
                Ok(())
            })?;
        }
        self.protocol_size(size, prefix != 0)?;
        let mut result = self.protocol_meter(|m| codec::buffer(size - prefix, m))?;
        for (i, &v) in values.iter().enumerate() {
            let a = self.rf(v, pair, 0)?;
            let b = self.rf(v, pair, 1)?;
            if i != 0 {
                self.codec_work(1)?;
                result.push('&')
            }
            self.protocol_read(a, Some(b), |a, b, m| {
                codec::encode_into(a.as_bytes(), 4, &mut result, m)?;
                m.tick()?;
                result.push('=');
                codec::encode_into(b.unwrap().as_bytes(), 4, &mut result, m)
            })?;
        }
        let storage = values.capacity() * std::mem::size_of::<u64>();
        drop(values);
        self.collection_temporary -= storage;
        Ok(result)
    }
    fn protocol_decode_form(
        &mut self,
        text: &str,
        out: u32,
        query: bool,
    ) -> Result<u64, RuntimeError> {
        let prior = self.collection_temporary;
        let result = self.protocol_decode_form_inner(text, out, query);
        self.collection_temporary = prior;
        result
    }
    fn protocol_decode_form_inner(
        &mut self,
        text: &str,
        out: u32,
        query: bool,
    ) -> Result<u64, RuntimeError> {
        let invalid = self.protocol_meter(|m| {
            let mut offset = 0;
            for sequence in text.split('&') {
                m.ticks(sequence.len() + 1)?;
                if !sequence.is_empty() {
                    let (a, b) = sequence.split_once('=').unwrap_or((sequence, ""));
                    for (part, base) in [
                        (a, offset),
                        (b, offset + sequence.chars().count() - b.chars().count()),
                    ] {
                        let saved = m.scratch;
                        match codec::decode_text(part, true, m)? {
                            Ok(value) => drop(value),
                            Err(error) => return Ok(Some((error, base))),
                        }
                        m.scratch = saved;
                    }
                }
                offset += sequence.chars().count() + 1;
            }
            Ok(None)
        })?;
        if let Some((e, base)) = invalid {
            let (case, at) = match e {
                Issue::Escape(at) => (0, at),
                Issue::Utf8(at) => (usize::from(!query), at),
                _ => return Err(RuntimeError::InvalidKind),
            };
            return self.protocol_failure(out, case, Some(base + at));
        }
        let list = self.payload_kind(out, 0)?;
        let (_, pair) = self.list_shape(list)?;
        self.codec_work(text.len())?;
        let count = text.split('&').filter(|s| !s.is_empty()).count();
        if count > self.budgets.collection_entries {
            return Err(RuntimeError::budget(
                "collection entries",
                self.budgets.collection_entries as u64,
                Some(count as u64),
            ));
        }
        let mut values = self.protocol_vector(count)?;
        let mut offset = 0;
        for sequence in text.split('&') {
            if !sequence.is_empty() {
                let (a, b) = sequence.split_once('=').unwrap_or((sequence, ""));
                let prior = self.collection_temporary;
                let first = self.protocol_meter(|m| codec::decode_text(a, true, m))?;
                let second = match first {
                    Ok(a) => match self.protocol_meter(|m| codec::decode_text(b, true, m))? {
                        Ok(b) => Ok((a, b)),
                        Err(e) => Err((e, offset + sequence.chars().count() - b.chars().count())),
                    },
                    Err(e) => Err((e, offset)),
                };
                match second {
                    Ok((a, b)) => {
                        let a = self.protocol_publish(a)?;
                        let b = self.protocol_publish(b)?;
                        values.push(self.build_record(pair, &[a, b])?);
                    }
                    Err((e, base)) => {
                        self.collection_temporary = prior;
                        let (case, at) = match e {
                            Issue::Escape(at) => (0, at),
                            Issue::Utf8(at) => (usize::from(!query), at),
                            _ => return Err(RuntimeError::InvalidKind),
                        };
                        return self.protocol_failure(out, case, Some(base + at));
                    }
                }
                self.collection_temporary = prior;
            }
            offset += sequence.chars().count() + 1;
        }
        let list = self.build_list(list, &values)?;
        self.tagged(out, 0, list)
    }
    fn protocol_components(&mut self, url: &Url, out: u32) -> Result<u64, RuntimeError> {
        let prior = self.collection_temporary;
        let result = self.protocol_components_inner(url, out);
        self.collection_temporary = prior;
        result
    }
    fn protocol_components_inner(&mut self, url: &Url, out: u32) -> Result<u64, RuntimeError> {
        let scheme = self.protocol_text(url.scheme())?;
        let hostkind = self.field_kind(out, 1)?;
        let host = if let Some(h) = url.host_str().filter(|s| !s.is_empty()) {
            let kind = self.payload_kind(hostkind, 0)?;
            let (case, text) = match url.host() {
                Some(url::Host::Ipv4(_)) => (1, h),
                Some(url::Host::Ipv6(_)) => (2, &h[1..h.len() - 1]),
                _ if codec::special(url.scheme()) => (0, h),
                _ => (3, h),
            };
            let text = self.protocol_text(text)?;
            let value = self.tagged(kind, case, text)?;
            self.tagged(hostkind, 0, value)?
        } else {
            self.tagged(hostkind, 1, 0)?
        };
        let pk = self.field_kind(out, 2)?;
        let port = if let Some(p) = url.port() {
            let n = self.natural(self.payload_kind(pk, 0)?, p as usize)?;
            self.tagged(pk, 0, n)?
        } else {
            self.tagged(pk, 1, 0)?
        };
        let path = self.protocol_text(url.path())?;
        let sk = self.field_kind(out, 4)?;
        let segments = if let Some(path) = url.path().strip_prefix('/') {
            self.codec_work(path.len())?;
            let count = path.split('/').count();
            if count > self.budgets.collection_entries {
                return Err(RuntimeError::budget(
                    "collection entries",
                    self.budgets.collection_entries as u64,
                    Some(count as u64),
                ));
            }
            let mut values = self.protocol_vector(count)?;
            for s in path.split('/') {
                values.push(self.protocol_text(s)?)
            }
            let list = self.build_list(self.payload_kind(sk, 0)?, &values)?;
            let storage = values.capacity() * std::mem::size_of::<u64>();
            drop(values);
            self.collection_temporary -= storage;
            self.tagged(sk, 0, list)?
        } else {
            self.tagged(sk, 1, 0)?
        };
        let query = self.protocol_optional_text(self.field_kind(out, 5)?, url.query())?;
        let fragment = self.protocol_optional_text(self.field_kind(out, 6)?, url.fragment())?;
        self.build_record(out, &[scheme, host, port, path, segments, query, fragment])
    }
    pub(super) fn protocol_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::protocols::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        self.numeric_poll()?;
        match code {
            300 | 301 => {
                let base = if code == 301 {
                    let checked = self.protocol_url(args[1])?;
                    let storage = checked.storage;
                    drop(checked);
                    self.collection_temporary -= storage;
                    Some(self.protocol_field(args[1], 53, 0)?)
                } else {
                    None
                };
                match self.protocol_read(args[0].0, base, |s, b, m| {
                    let result = codec::parse(s, b, m)?;
                    let storage = (s.len() + b.map_or(0, str::len))
                        .checked_mul(6)
                        .and_then(|n| n.checked_add(512))
                        .ok_or(RuntimeError::InvalidKind)?;
                    Ok(result.map(|value| UrlBuffer { value, storage }))
                })? {
                    Ok(url) => {
                        let value = self.protocol_url_result(self.payload_kind(out, 0)?, url)?;
                        self.tagged(out, 0, value)
                    }
                    Err(e) => self.protocol_parse_failure(out, e),
                }
            }
            302 => {
                let url = self.protocol_url(args[0])?;
                let value = self.protocol_text(url.as_str());
                self.collection_temporary -= url.storage;
                value
            }
            316 | 318 | 320 | 321 => {
                let role = match code {
                    302 => 53,
                    316 => 54,
                    318 => 55,
                    _ => 56,
                };
                let field = usize::from(code == 321);
                let text = self.protocol_field(args[0], role, field)?;
                self.protocol_copy(text)
            }
            303 => {
                let url = self.protocol_url(args[0])?;
                self.protocol_components(&url, out)
            }
            304 => {
                let mut url = self.protocol_url(args[0])?;
                let s = self.get_string(args[1].0)?;
                if s == "." || s == ".." {
                    let storage = url.storage;
                    drop(url);
                    self.collection_temporary -= storage;
                    return self.protocol_failure(out, 0, None);
                }
                if url.cannot_be_a_base() {
                    let storage = url.storage;
                    drop(url);
                    self.collection_temporary -= storage;
                    return self.protocol_failure(out, 1, None);
                }
                let prefix = url.as_str().len() - usize::from(url.path().ends_with('/')) + 1;
                let total = self.protocol_read(args[1].0, None, |s, _, m| {
                    codec::encoded_length_with_prefix(s.as_bytes(), 1, prefix, m)
                })?;
                self.protocol_url_size(total)?;
                let encoded = self
                    .protocol_read(args[1].0, None, |s, _, m| codec::encode(s.as_bytes(), 1, m))?;
                let length =
                    url.path().len() - usize::from(url.path().ends_with('/')) + encoded.len() + 1;
                let mut path = self.protocol_meter(|m| codec::buffer(length, m))?;
                path.push_str(url.path().strip_suffix('/').unwrap_or(url.path()));
                path.push('/');
                path.push_str(&encoded);
                self.codec_work(path.len())?;
                let length = url.as_str().len() - url.path().len() + path.len();
                self.protocol_growth(&mut url, length, path.len())?;
                url.set_path(&path);
                self.numeric_poll()?;
                let value = self.protocol_url_result(self.payload_kind(out, 0)?, url)?;
                self.tagged(out, 0, value)
            }
            305 => {
                let mut url = self.protocol_url(args[0])?;
                let prefix = url.as_str().len()
                    + usize::from(url.query().is_none())
                    + usize::from(url.query().is_some_and(|q| !q.is_empty()))
                    + 1;
                let total = self.protocol_read(args[1].0, Some(args[2].0), |a, b, m| {
                    let n = codec::encoded_length_with_prefix(a.as_bytes(), 4, prefix, m)?;
                    codec::encoded_length_with_prefix(b.unwrap().as_bytes(), 4, n, m)
                })?;
                self.protocol_url_size(total)?;
                let query = self.protocol_read(args[1].0, Some(args[2].0), |a, b, m| {
                    let a = codec::encode(a.as_bytes(), 4, m)?;
                    let b = codec::encode(b.unwrap().as_bytes(), 4, m)?;
                    let old = url.query().unwrap_or("");
                    let n = old.len() + usize::from(!old.is_empty()) + a.len() + b.len() + 1;
                    let mut s = codec::buffer(n, m)?;
                    m.ticks(n)?;
                    s.push_str(old);
                    if !old.is_empty() {
                        s.push('&')
                    }
                    s.push_str(&a);
                    s.push('=');
                    s.push_str(&b);
                    Ok(s)
                })?;
                let length =
                    url.as_str().len() - url.query().map_or(0, |q| q.len() + 1) + query.len() + 1;
                self.protocol_growth(&mut url, length, query.len())?;
                url.set_query(Some(&query));
                self.numeric_poll()?;
                self.protocol_url_result(out, url)
            }
            306 => {
                let mut url = self.protocol_url(args[0])?;
                let prefix = url.as_str().len() - url.query().map_or(0, |q| q.len() + 1) + 1;
                let query = self.protocol_form_after(args[1], prefix)?;
                let replacement = if query.is_empty() {
                    None
                } else {
                    Some(query.as_str())
                };
                let length = url.as_str().len() - url.query().map_or(0, |q| q.len() + 1)
                    + replacement.map_or(0, |q| q.len() + 1);
                self.protocol_growth(&mut url, length, query.len())?;
                url.set_query(replacement);
                self.numeric_poll()?;
                self.protocol_url_result(out, url)
            }
            307 => {
                let mut url = self.protocol_url(args[0])?;
                let option = self.variant(args[1].0, args[1].1)?;
                let value = if option.case == 0 {
                    let text = option.payload.ok_or(RuntimeError::InvalidKind)?;
                    let prefix = url.as_str().len() - url.fragment().map_or(0, |f| f.len() + 1) + 1;
                    let total = self.protocol_read(text, None, |s, _, m| {
                        codec::encoded_length_with_prefix(s.as_bytes(), 3, prefix, m)
                    })?;
                    self.protocol_url_size(total)?;
                    Some(
                        self.protocol_read(text, None, |s, _, m| {
                            codec::encode(s.as_bytes(), 3, m)
                        })?,
                    )
                } else {
                    None
                };
                let length = url.as_str().len() - url.fragment().map_or(0, |f| f.len() + 1)
                    + value.as_ref().map_or(0, |f| f.len() + 1);
                self.protocol_growth(&mut url, length, value.as_ref().map_or(0, String::len))?;
                url.set_fragment(value.as_deref());
                self.numeric_poll()?;
                self.protocol_url_result(out, url)
            }
            308 => {
                let url = self.protocol_url(args[0])?;
                let normalized = self.protocol_meter(|m| {
                    let s = url.as_str();
                    let mut out = codec::buffer(s.len(), m)?;
                    let bytes = s.as_bytes();
                    let mut i = 0;
                    const HEX: &[u8; 16] = b"0123456789ABCDEF";
                    while i < bytes.len() {
                        m.tick()?;
                        if bytes[i] == b'%' {
                            m.ticks(2)?;
                            let b = codec::hex(bytes[i + 1]).unwrap() * 16
                                + codec::hex(bytes[i + 2]).unwrap();
                            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                                out.push(b as char)
                            } else {
                                out.push('%');
                                out.push(HEX[(b >> 4) as usize] as char);
                                out.push(HEX[(b & 15) as usize] as char)
                            }
                            i += 3;
                        } else {
                            out.push(bytes[i] as char);
                            i += 1;
                        }
                    }
                    m.ticks(out.len())?;
                    Ok(out)
                })?;
                // Decoding escapes can expose dot segments; reparse to keep the invariant.
                let url = self.protocol_meter(|m| {
                    m.reserve(codec::parser_admission(normalized.len(), 253)?)?;
                    m.ticks(normalized.len())?;
                    let value = Url::parse(&normalized).map_err(|_| RuntimeError::InvalidKind)?;
                    if m.cancellation.is_some_and(|c| c.is_cancelled()) {
                        return Err(RuntimeError::TaskCancelled);
                    }
                    Ok(UrlBuffer {
                        value,
                        storage: normalized.len() * 6 + 512,
                    })
                })?;
                self.protocol_url_result(out, url)
            }
            309 => {
                let bytes = self.octets(args[0].0)?;
                let set = self.variant(args[1].0, args[1].1)?.case;
                if set > 3 {
                    return Err(RuntimeError::InvalidKind);
                }
                let text = self.protocol_meter(|m| codec::encode(&bytes, set, m))?;
                self.protocol_publish(text)
            }
            310 => {
                match self.protocol_read(args[0].0, None, |s, _, m| codec::decode(s, false, m))? {
                    Ok(bytes) => {
                        let value = self.wrapped_bytes(self.payload_kind(out, 0)?, &bytes)?;
                        self.tagged(out, 0, value)
                    }
                    Err(Issue::Escape(at)) => self.protocol_failure(out, 0, Some(at)),
                    _ => Err(RuntimeError::InvalidKind),
                }
            }
            311 => {
                match self
                    .protocol_read(args[0].0, None, |s, _, m| codec::decode_text(s, false, m))?
                {
                    Ok(s) => {
                        let value = self.protocol_publish(s)?;
                        self.tagged(out, 0, value)
                    }
                    Err(Issue::Escape(at)) => self.protocol_failure(out, 0, Some(at)),
                    Err(Issue::Utf8(at)) => self.protocol_failure(out, 1, Some(at)),
                    _ => Err(RuntimeError::InvalidKind),
                }
            }
            312 => {
                let text = self.protocol_form(args[0])?;
                self.protocol_publish(text)
            }
            313 => {
                // Retain an admitted copy while managed Pair/List publication borrows it.
                let text = self.protocol_read(args[0].0, None, |s, _, m| {
                    let mut out = codec::buffer(s.len(), m)?;
                    m.ticks(s.len())?;
                    out.push_str(s);
                    Ok(out)
                })?;
                self.protocol_decode_form(&text, out, false)
            }
            314 => {
                let url = self.protocol_url(args[0])?;
                self.protocol_decode_form(url.query().unwrap_or(""), out, true)
            }
            315 | 317 => {
                let checked = self.protocol_read(args[0].0, None, |s, _, m| {
                    let issue = if code == 315 {
                        codec::name_issue(s, m)?
                    } else {
                        codec::header_issue(s, m)?
                    };
                    if let Some(at) = issue {
                        return Ok(Err(at));
                    }
                    let mut text = codec::buffer(s.len(), m)?;
                    m.ticks(s.len())?;
                    for c in s.chars() {
                        text.push(if code == 315 {
                            c.to_ascii_lowercase()
                        } else {
                            c
                        })
                    }
                    Ok(Ok(text))
                })?;
                match checked {
                    Ok(s) => {
                        let value = self.protocol_carrier(self.payload_kind(out, 0)?, s)?;
                        self.tagged(out, 0, value)
                    }
                    Err(at) => self.protocol_failure(out, 0, Some(at)),
                }
            }
            319 => {
                let checked = self.protocol_read(args[0].0, Some(args[1].0), |a, b, m| {
                    if let Some(at) = codec::name_issue(a, m)? {
                        return Ok(Some((0, at)));
                    }
                    if let Some(at) = codec::cookie_issue(b.unwrap(), m)? {
                        return Ok(Some((1, at)));
                    }
                    Ok(None)
                })?;
                if let Some((case, at)) = checked {
                    return self.protocol_failure(out, case, Some(at));
                }
                let a = self.protocol_copy(args[0].0)?;
                let b = self.protocol_copy(args[1].0)?;
                let value = self.build_record(self.payload_kind(out, 0)?, &[a, b])?;
                self.tagged(out, 0, value)
            }
            322 => {
                let values = self.protocol_items(args[0].0, args[0].1)?;
                let (_, kind) = self.list_shape(args[0].1)?;
                let mut size = 0;
                for (i, &v) in values.iter().enumerate() {
                    let a = self.protocol_field((v, kind), 56, 0)?;
                    let b = self.protocol_field((v, kind), 56, 1)?;
                    self.protocol_read(a, Some(b), |a, b, m| {
                        m.ticks(a.len() + b.unwrap().len())?;
                        size += a.len() + b.unwrap().len() + 1 + 2 * usize::from(i != 0);
                        codec::size(size, m)
                    })?;
                }
                let mut text = self.protocol_meter(|m| codec::buffer(size, m))?;
                for (i, &v) in values.iter().enumerate() {
                    let a = self.rf(v, kind, 0)?;
                    let b = self.rf(v, kind, 1)?;
                    if i != 0 {
                        text.push_str("; ");
                        self.codec_work(2)?
                    }
                    self.protocol_read(a, Some(b), |a, b, m| {
                        m.ticks(a.len() + b.unwrap().len() + 1)?;
                        text.push_str(a);
                        text.push('=');
                        text.push_str(b.unwrap());
                        Ok(())
                    })?;
                }
                self.protocol_carrier(out, text)
            }
            323 => self.protocol_cookie_header(args[0], out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    fn protocol_cookie_header(&mut self, arg: (u64, u32), out: u32) -> Result<u64, RuntimeError> {
        let prior = self.collection_temporary;
        let result = self.protocol_cookie_header_inner(arg, out);
        self.collection_temporary = prior;
        result
    }
    fn protocol_cookie_header_inner(
        &mut self,
        arg: (u64, u32),
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let text = self.protocol_field(arg, 55, 0)?;
        let text = self.protocol_read(text, None, |s, _, m| {
            let mut result = codec::buffer(s.len(), m)?;
            m.ticks(s.len())?;
            result.push_str(s);
            Ok(result)
        })?;
        let invalid = self.protocol_meter(|m| {
            if text.is_empty() {
                return Ok(None);
            }
            let mut start = 0;
            for sequence in text.split(';') {
                m.ticks(sequence.len() + 1)?;
                let trimmed = sequence.trim_matches([' ', '\t']);
                let lead = sequence.len() - sequence.trim_start_matches([' ', '\t']).len();
                let Some((name, value)) = trimmed.split_once('=') else {
                    return Ok(Some((0, start + lead)));
                };
                if let Some(at) = codec::name_issue(name, m)? {
                    return Ok(Some((1, start + lead + at)));
                }
                if let Some(at) = codec::cookie_issue(value, m)? {
                    let at = if at == value.len() {
                        start + sequence.len()
                    } else {
                        start + lead + name.len() + 1 + at
                    };
                    return Ok(Some((2, at)));
                }
                start += sequence.len() + 1;
            }
            Ok(None)
        })?;
        if let Some((case, at)) = invalid {
            return self.protocol_failure(out, case, Some(at));
        }
        let list = self.payload_kind(out, 0)?;
        let (_, cookie) = self.list_shape(list)?;
        if text.is_empty() {
            let value = self.build_list(list, &[])?;
            return self.tagged(out, 0, value);
        }
        self.codec_work(text.len())?;
        let count = text.split(';').count();
        if count > self.budgets.collection_entries {
            return Err(RuntimeError::budget(
                "collection entries",
                self.budgets.collection_entries as u64,
                Some(count as u64),
            ));
        }
        let mut values = self.protocol_vector(count)?;
        let mut start = 0;
        for sequence in text.split(';') {
            let trimmed = sequence.trim_matches([' ', '\t']);
            let lead = sequence.len() - sequence.trim_start_matches([' ', '\t']).len();
            let Some((name, value)) = trimmed.split_once('=') else {
                return self.protocol_failure(out, 0, Some(start + lead));
            };
            let invalid = self.protocol_meter(|m| {
                if let Some(at) = codec::name_issue(name, m)? {
                    return Ok(Some((1, start + lead + at)));
                }
                if let Some(at) = codec::cookie_issue(value, m)? {
                    let position = if at == value.chars().count() {
                        start + sequence.len()
                    } else {
                        start + lead + name.len() + 1 + at
                    };
                    return Ok(Some((2, position)));
                }
                Ok(None)
            })?;
            if let Some((case, at)) = invalid {
                return self.protocol_failure(out, case, Some(at));
            }
            let a = self.protocol_text(name)?;
            let b = self.protocol_text(value)?;
            values.push(self.build_record(cookie, &[a, b])?);
            start += sequence.len() + 1;
        }
        let value = self.build_list(list, &values)?;
        self.tagged(out, 0, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standard_test_schema::Schemas;
    fn fixture() -> (Runtime, Schemas) {
        let mut r = Runtime::default();
        let mut s = Schemas::new();
        for ty in [
            "Outcome<Rava.Url.Url,Rava.Url.ParseUrlIssue>",
            "Outcome<Rava.Url.Url,Rava.Url.ResolveUrlIssue>",
            "Outcome<Rava.Url.Url,Rava.Url.SegmentIssue>",
            "Outcome<String,Rava.Url.EscapedTextIssue>",
            "Rava.Url.UrlComponents",
            "Outcome<List<Pair<String,String>>,Rava.Url.EscapedTextIssue>",
            "Outcome<List<Rava.Http.Cookie>,Rava.Http.CookieHeaderIssue>",
            "Rava.Http.HeaderValue",
        ] {
            s.add(&mut r, ty);
        }
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        (r, s)
    }
    #[test]
    fn protocol_forged_carriers_refuse_before_render_projection_and_normalization() {
        let (mut r, s) = fixture();
        let k = s.ids["Rava.Url.Url"];
        for text in [
            "https://a/%zz",
            "HTTPS://A/",
            "file:///a",
            "https://user@a/",
            "not url",
        ] {
            let text = r.allocate_string(text.into()).unwrap();
            let value = r.build_record(k, &[text]).unwrap();
            let reference = r.allocate_string("#f".into()).unwrap();
            let live = r.live;
            let bytes = r.charged_bytes;
            assert!(matches!(
                r.collection(
                    301,
                    &[(reference, 4), (value, k)],
                    s.ids["Outcome<Rava.Url.Url,Rava.Url.ResolveUrlIssue>"]
                ),
                Err(RuntimeError::InvalidKind)
            ));
            assert_eq!(
                (r.live, r.charged_bytes, r.collection_temporary),
                (live, bytes, 0)
            );
            for (code, out) in [(302, 4), (303, s.ids["Rava.Url.UrlComponents"]), (308, k)] {
                let live = r.live;
                let bytes = r.charged_bytes;
                assert!(
                    matches!(
                        r.collection(code, &[(value, k)], out),
                        Err(RuntimeError::InvalidKind)
                    ),
                    "{code}"
                );
                assert_eq!(
                    (r.live, r.charged_bytes, r.collection_temporary),
                    (live, bytes, 0)
                );
            }
        }
    }
    #[test]
    fn protocol_scratch_publication_and_typed_failure_restore_entry_reservation() {
        let (mut r, s) = fixture();
        r.collection_temporary = 37;
        for _ in 0..20 {
            r.protocol_text("published").unwrap();
            assert_eq!(r.collection_temporary, 37);
        }
        let out = s.ids["Outcome<List<Pair<String,String>>,Rava.Url.EscapedTextIssue>"];
        let list = s.ids["List<Pair<String,String>>"];
        for _ in 0..10 {
            let result = r.protocol_decode_form("a=1&b=2", out, false).unwrap();
            assert_eq!(r.collection_temporary, 37);
            let value = r.variant(result, out).unwrap().payload.unwrap();
            let encoded = r.protocol_form((value, list)).unwrap();
            let storage = encoded.capacity();
            assert_eq!(r.collection_temporary, 37 + storage);
            assert_eq!(encoded, "a=1&b=2");
            r.protocol_publish(encoded).unwrap();
            assert_eq!(r.collection_temporary, 37);
        }
        let live = r.live;
        let result = r.protocol_decode_form("a=1&b=%zz", out, false).unwrap();
        assert_eq!(r.variant(result, out).unwrap().case, 1);
        assert_eq!(r.live - live, 6);
        assert_eq!(r.collection_temporary, 37);
        r.heap_budget = r.charged_bytes + 37 + 7;
        let before = r.collection_temporary;
        assert!(matches!(
            r.protocol_vector::<u64>(1),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "String scratch bytes",
                ..
            }))
        ));
        assert_eq!(r.collection_temporary, before);
    }
    #[test]
    fn protocol_publication_discards_parser_and_decoder_spare_capacity() {
        let (mut r, s) = fixture();
        let source = format!("https://a/{}", "x/../".repeat(8192));
        let input = r.allocate_string(source).unwrap();
        let out = s.ids["Outcome<Rava.Url.Url,Rava.Url.ParseUrlIssue>"];
        let result = r.collection(300, &[(input, 4)], out).unwrap();
        let url = r.variant(result, out).unwrap().payload.unwrap();
        let text = r.rf(url, s.ids["Rava.Url.Url"], 0).unwrap();
        assert_eq!(r.get_string(text).unwrap(), "https://a/");
        for value in [text, {
            let encoded = "%41".repeat(8192);
            let decoded = r
                .protocol_meter(|m| codec::decode_text(&encoded, false, m))
                .unwrap()
                .unwrap();
            assert!(decoded.capacity() > decoded.len());
            r.protocol_publish(decoded).unwrap()
        }] {
            let ManagedValue::String(text) =
                r.slots[r.index(value).unwrap()].value.as_ref().unwrap()
            else {
                panic!()
            };
            assert_eq!(text.capacity(), text.len());
        }
        assert_eq!(r.collection_temporary, 0);
    }
    #[test]
    fn protocol_mutation_size_refusal_precedes_output_work() {
        let (mut r, s) = fixture();
        let k = s.ids["Rava.Url.Url"];
        let text = r.allocate_string("https://a/x".into()).unwrap();
        let url = r.build_record(k, &[text]).unwrap();
        let segment = r.allocate_string("y".into()).unwrap();
        // Only carrier validation can consume work: the whole-result minimum
        // already exceeds 12 before the encoder's first scan/emission tick.
        r.steps = 0;
        let parsed = r.protocol_url((url, k)).unwrap();
        let validation = r.steps;
        drop(parsed);
        r.collection_temporary = 0;
        r.budgets.string_bytes = 12;
        r.steps = 0;
        r.limits.steps = Some(validation);
        let out = s.ids["Outcome<Rava.Url.Url,Rava.Url.SegmentIssue>"];
        assert!(matches!(
            r.collection(304, &[(url, k), (segment, 4)], out),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "String bytes",
                ..
            }))
        ));
        assert_eq!(r.steps, validation);
        assert_eq!(r.collection_temporary, 0);
        r.steps = 0;
        r.limits.steps = Some(validation - 1);
        assert!(matches!(
            r.collection(304, &[(url, k), (segment, 4)], out),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "execution step",
                ..
            }))
        ));
    }
    #[test]
    fn protocol_components_releases_segment_vector_before_large_fragment() {
        let url = Url::parse(&format!(
            "https://a/{}#{}",
            "x/".repeat(100),
            "y".repeat(10000)
        ))
        .unwrap();
        let (mut r, s) = fixture();
        let out = s.ids["Rava.Url.UrlComponents"];
        r.collection_temporary = 37;
        r.protocol_components(&url, out).unwrap();
        let boundary = r.charged_bytes + 37;
        let (mut r, s) = fixture();
        r.collection_temporary = 37;
        r.heap_budget = boundary;
        r.protocol_components(&url, s.ids["Rava.Url.UrlComponents"])
            .unwrap();
        assert_eq!(r.charged_bytes + r.collection_temporary, boundary);
        let (mut r, s) = fixture();
        r.collection_temporary = 37;
        r.heap_budget = boundary - 1;
        assert!(matches!(
            r.protocol_components(&url, s.ids["Rava.Url.UrlComponents"]),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(r.collection_temporary, 37);
    }
    #[test]
    fn protocol_form_size_keeps_host_limit_independent_of_url_offsets() {
        let mut r = Runtime::default();
        let n = u32::MAX as usize + 1;
        r.budgets.string_bytes = n;
        r.protocol_size(n, false).unwrap();
        assert!(matches!(
            r.protocol_size(n, true),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "URL parser bytes",
                ..
            }))
        ));
    }
    #[test]
    fn protocol_compaction_reservation_is_exact_and_transactional() {
        for available in [16383, 16384] {
            let (mut r, s) = fixture();
            let input = "%41".repeat(4096);
            let value = r.allocate_string(input.clone()).unwrap();
            let live = r.live;
            let bytes = r.charged_bytes;
            r.collection_temporary = 37;
            r.heap_budget = bytes + available;
            let result = r.collection(
                311,
                &[(value, 4)],
                s.ids["Outcome<String,Rava.Url.EscapedTextIssue>"],
            );
            if available == 16384 {
                let out = s.ids["Outcome<String,Rava.Url.EscapedTextIssue>"];
                let value = r.variant(result.unwrap(), out).unwrap().payload.unwrap();
                assert_eq!(r.get_string(value).unwrap(), "A".repeat(4096));
            } else {
                assert!(matches!(
                    result,
                    Err(RuntimeError::Limit(ResourceLimit {
                        resource: "String scratch bytes",
                        ..
                    }))
                ));
                assert_eq!((r.live, r.charged_bytes), (live, bytes));
            }
            assert_eq!(r.collection_temporary, 37);
            assert_eq!(r.get_string(value).unwrap(), input);
        }
    }
    #[test]
    fn protocol_late_outcome_failure_rolls_back_carrier_and_string() {
        let (mut r, s) = fixture();
        let input = r.allocate_string("https://a/".into()).unwrap();
        let out = s.ids["Outcome<Rava.Url.Url,Rava.Url.ParseUrlIssue>"];
        let live = r.live;
        let bytes = r.charged_bytes;
        r.limits.values = live + 2;
        r.collection_temporary = 37;
        assert!(matches!(
            r.collection(300, &[(input, 4)], out),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(
            (r.live, r.charged_bytes, r.collection_temporary),
            (live, bytes, 37)
        );
        assert_eq!(r.get_string(input).unwrap(), "https://a/");
    }
}
