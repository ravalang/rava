//! Console bridge, exact terminal presentation and explicit application status.
use super::*;
use num_traits::ToPrimitive;
use rava_core::resources::Schema;
use rava_host::{
    Kind,
    console::{Channel, Issue},
};
use unicode_width::UnicodeWidthStr;

impl Runtime {
    pub(super) fn console_issue(&mut self, kind: u32, issue: Issue) -> Result<u64, RuntimeError> {
        rava_core::standard::validate_pattern(
            self,
            &rava_core::resources::Pattern::parse("Rava.Console.ConsoleIssue"),
            kind,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let (case, payload) = match issue {
            Issue::Denied => (0, 0),
            Issue::Busy => (1, 0),
            Issue::Unavailable => (2, 0),
            Issue::BrokenPipe => (3, 0),
            Issue::TooLarge => (4, 0),
            Issue::Other(code) => return self.safe_issue(kind, code),
            Issue::InvalidExitCode => (6, 0),
        };
        self.tagged(kind, case, payload)
    }
    fn console_failure(&mut self, out: u32, issue: Issue) -> Result<u64, RuntimeError> {
        let v = self.console_issue(self.payload_kind(out, 1)?, issue)?;
        self.tagged(out, 1, v)
    }
    pub(super) fn console_receipt(
        &mut self,
        kind: u32,
        accepted: usize,
    ) -> Result<u64, RuntimeError> {
        rava_core::standard::validate_pattern(
            self,
            &rava_core::resources::Pattern::parse("Rava.Console.ConsoleReceipt"),
            kind,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let count = self.natural(self.field_kind(kind, 0)?, accepted)?;
        self.build_record(kind, &[count])
    }
    pub(super) fn console_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::console::validate_operation(
            self,
            code,
            &args.iter().map(|p| p.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let op = rava_core::console::OPERATIONS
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
        if (389..=393).contains(&code) {
            return self.domain_stream(code - 240, "Console", args, out);
        }
        if code == 356 {
            return self.console_line(args, out);
        }
        if code == 388 {
            let total = self.ri(args[0].0, args[0].1)?.to_u64().unwrap_or(u64::MAX);
            let Ok(grant) = self.grant_value(args[1].0, args[1].1, rava_host::Kind::Console) else {
                return self.console_failure(out, Issue::Denied);
            };
            return match self.host.limit_console(grant, total) {
                Ok(narrowed) => {
                    let value = self.narrowed_value(self.payload_kind(out, 0)?, narrowed, 0)?;
                    self.tagged(out, 0, value)
                }
                Err(rava_host::NarrowingIssue::Limit { resource, limit }) => Err(
                    RuntimeError::budget(resource, limit as u64, Some(limit as u64 + 1)),
                ),
                Err(_) => self.console_failure(out, Issue::Denied),
            };
        }
        if code == 357 {
            let Some(code) = self.get(self.rf(args[0].0, args[0].1, 0)?)?.to_u8() else {
                return self.console_failure(out, Issue::InvalidExitCode);
            };
            let k = self.payload_kind(out, 0)?;
            let n = self.natural(self.field_kind(k, 0)?, code as usize)?;
            let status = self.build_record(k, &[n])?;
            return self.tagged(out, 0, status);
        }
        let channel = if code == 355 {
            self.variant(args[0].0, args[0].1)?.case
        } else {
            (code - 352) as usize
        };
        let channel = match channel {
            0 => Channel::Input,
            1 => Channel::Output,
            2 => Channel::Error,
            _ => return Err(RuntimeError::InvalidKind),
        };
        let grant_arg = if code == 355 { args[1] } else { args[0] };
        let grant = match self.grant_value(grant_arg.0, grant_arg.1, Kind::Console) {
            Ok(g) => g,
            Err(_) => return self.console_failure(out, Issue::Denied),
        };
        if code == 355 {
            return match self.host_resource_call(2048, "console", |h, b| {
                h.console_terminal(grant, channel, b)
            })? {
                Ok(Ok(info)) => {
                    let k = self.payload_kind(out, 0)?;
                    let ok = self.field_kind(k, 1)?;
                    let columns = match info.columns {
                        Some(n) => {
                            let n = self.natural(self.payload_kind(ok, 0)?, n)?;
                            self.tagged(ok, 0, n)?
                        }
                        None => self.tagged(ok, 1, 0)?,
                    };
                    let value = self.build_record(k, &[u64::from(info.terminal), columns])?;
                    self.tagged(out, 0, value)
                }
                Ok(Err(issue)) => self.console_failure(out, issue),
                Err(rava_host::files::Issue::Interrupted(_)) => Err(RuntimeError::TaskCancelled),
                Err(_) => self.console_failure(out, Issue::Denied),
            };
        }
        let task = self.resource_task;
        let slot = self.files_resource_slot()?;
        let table_before = self.file_table_charge;
        let result = self.host_resource_call(4096, "console", |h, b| {
            let result = h.open_console(grant, channel, task, b)?;
            Ok((result, b.bytes))
        })?;
        match result {
            Ok((Ok(token), bytes)) => self.files_publish_resource(
                out,
                token,
                bytes - (self.file_table_charge - table_before),
                slot,
            ),
            Ok((Err(issue), _)) => self.console_failure(out, issue),
            Err(rava_host::files::Issue::Interrupted(_)) => Err(RuntimeError::TaskCancelled),
            Err(_) => self.console_failure(out, Issue::Denied),
        }
    }
    fn console_line(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        use std::fmt::Write as _;
        let n = self.get_string(args[0].0)?.len();
        self.codec_work(n)?;
        self.temporary(n, 1)?;
        let text = self.get_string(args[0].0)?.to_owned();
        let style = self.variant(args[1].0, args[1].1)?.case;
        let ansi = self.variant(args[2].0, args[2].1)?.case == 1;
        let prefix = if ansi {
            match style {
                0 => "",
                1 => "\u{1b}[1m",
                2 => "\u{1b}[32m",
                3 => "\u{1b}[33m",
                4 => "\u{1b}[31m",
                _ => return Err(RuntimeError::InvalidKind),
            }
        } else {
            ""
        };
        let suffix = if prefix.is_empty() { "" } else { "\u{1b}[0m" };
        let mut length = 0usize;
        for c in text.chars() {
            self.tick()?;
            let size = match c {
                '\\' | '\t' | '\n' | '\r' => 2,
                c if escaped(c) => 4 + hex_digits(c as u32),
                c => c.len_utf8(),
            };
            length = length.checked_add(size).ok_or(RuntimeError::InvalidKind)?;
        }
        let total = length
            .checked_add(prefix.len() + suffix.len())
            .ok_or(RuntimeError::InvalidKind)?;
        if total > self.budgets.string_bytes {
            return Err(RuntimeError::budget(
                "String bytes",
                self.budgets.string_bytes as u64,
                Some(total as u64),
            ));
        }
        // Reserve the String, Nat and result record before emission and width work.
        if self.live.saturating_add(4) > self.limits.values {
            return Err(RuntimeError::budget(
                "live managed values",
                self.limits.values as u64,
                self.live.checked_add(4).map(|n| n as u64),
            ));
        }
        self.temporary(total, 1)?;
        self.revised_charge(
            0,
            total
                .checked_mul(2)
                .and_then(|n| n.checked_add(1024))
                .ok_or(RuntimeError::InvalidKind)?,
        )?;
        let mut rendered = String::new();
        rendered
            .try_reserve_exact(total)
            .map_err(|_| RuntimeError::allocation("console line", None))?;
        rendered.push_str(prefix);
        for c in text.chars() {
            self.tick()?;
            match c {
                '\\' => rendered.push_str("\\\\"),
                '\t' => rendered.push_str("\\t"),
                '\n' => rendered.push_str("\\n"),
                '\r' => rendered.push_str("\\r"),
                c if escaped(c) => write!(&mut rendered, "\\u{{{:x}}}", c as u32)
                    .map_err(|_| RuntimeError::InvalidKind)?,
                c => rendered.push(c),
            }
        }
        self.codec_work(length)?;
        if self.task_cancellation().is_cancelled() {
            return Err(RuntimeError::TaskCancelled);
        }
        let width = UnicodeWidthStr::width(&rendered[prefix.len()..]);
        if self.task_cancellation().is_cancelled() {
            return Err(RuntimeError::TaskCancelled);
        }
        rendered.push_str(suffix);
        let text = self.allocate_string(rendered)?;
        let columns = self.natural(self.field_kind(out, 1)?, width)?;
        self.build_record(out, &[text, columns])
    }
    /// Exact nominal validation keeps user records with a similar spelling ordinary.
    pub(super) fn console_exit_status(
        &self,
        value: u64,
        kind: u32,
    ) -> Result<Option<u8>, RuntimeError> {
        let Some(identity) = self.nominal_ref(kind) else {
            return Ok(None);
        };
        if identity.declaration.module
            != (rava_source::identity::ModuleIdentity::Standard {
                bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                domain: "Rava.Console".into(),
            })
            || identity.declaration.name != ["ExitStatus"]
        {
            return Ok(None);
        }
        rava_core::standard::validate_pattern(
            self,
            &rava_core::resources::Pattern::parse("Rava.Console.ExitStatus"),
            kind,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let nat = self.rf(value, kind, 0)?;
        let nat_kind = self.field_kind(kind, 0)?;
        self.ri(nat, nat_kind)?
            .to_u8()
            .map(Some)
            .ok_or(RuntimeError::InvalidKind)
    }
}
pub(super) fn escaped(c: char) -> bool {
    matches!(c as u32,0..=0x1f|0x7f..=0x9f|0x61c|0x200e..=0x200f|0x2028..=0x202e|0x2066..=0x2069)
}
pub(super) fn hex_digits(mut n: u32) -> usize {
    let mut size = 1;
    while n >= 16 {
        size += 1;
        n /= 16;
    }
    size
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};
    const NAT: u32 = RECORD_KIND_BASE;
    const LINE: u32 = RECORD_KIND_BASE + 1;
    const EXIT: u32 = RECORD_KIND_BASE + 2;
    const STYLE: u32 = VARIANT_KIND_BASE;
    const PRESENTATION: u32 = VARIANT_KIND_BASE + 1;
    fn schema(r: &mut Runtime, kind: u32, name: &str, fields: &[(&str, u32)], role: u32) {
        r.schema_begin(kind, fields.len()).unwrap();
        for c in name.chars() {
            r.schema_name(kind, None, c as u32).unwrap();
        }
        for (i, (name, ty)) in fields.iter().enumerate() {
            r.schema_field(kind, i, *ty).unwrap();
            for c in name.chars() {
                r.schema_name(kind, Some(i), c as u32).unwrap();
            }
        }
        r.type_role(kind, role).unwrap();
        for c in name.chars() {
            r.type_label(kind, c as u32).unwrap();
        }
    }
    fn fixture() -> Runtime {
        let mut r = Runtime::default();
        schema(&mut r, NAT, "Nat", &[("value", 0)], 6);
        schema(
            &mut r,
            LINE,
            "Rava.Console.RenderedLine",
            &[("text", 4), ("columns", NAT)],
            0,
        );
        schema(&mut r, EXIT, "Rava.Console.ExitStatus", &[("code", NAT)], 0);
        r.type_nominal(
            EXIT,
            rava_core::NominalIdentity {
                declaration: SymbolKey {
                    module: ModuleIdentity::Standard {
                        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                        domain: "Rava.Console".into(),
                    },
                    kind: SymbolKind::Record,
                    name: vec!["ExitStatus".into()],
                },
                arguments: vec![],
                public: true,
            },
        )
        .unwrap();
        for kind in [STYLE, PRESENTATION] {
            r.variant_schema_begin(kind, 2).unwrap();
            for c in format!("Kind{kind}").chars() {
                r.variant_schema_name(kind, None, c as u32).unwrap();
            }
            for (i, name) in ["Plain", "Ansi"].iter().enumerate() {
                r.variant_schema_case(kind, i, NO_PAYLOAD).unwrap();
                for c in name.chars() {
                    r.variant_schema_name(kind, Some(i), c as u32).unwrap();
                }
            }
        }
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        r
    }
    #[test]
    fn rendering_admits_expansion_and_all_output_cells_before_emission() {
        for mode in 0..3 {
            let mut r = fixture();
            let text = r.allocate_string("\n".repeat(64)).unwrap();
            let style = r.tagged(STYLE, 0, 0).unwrap();
            let presentation = r.tagged(PRESENTATION, 0, 0).unwrap();
            let live = r.live;
            let charged = r.charged_bytes;
            if mode == 0 {
                r.budgets.string_bytes = 127;
            }
            if mode == 1 {
                r.limits.values = live + 3;
            }
            if mode == 2 {
                r.heap_budget = charged + 64 + 128 + 128 * 2 + 1023;
            }
            r.limits.steps = Some(r.steps + 130);
            let error = r
                .collection_transaction(|r| {
                    r.console_line(
                        &[(text, 4), (style, STYLE), (presentation, PRESENTATION)],
                        LINE,
                    )
                })
                .unwrap_err();
            let message = error.to_string();
            assert!(
                message
                    .contains(["String bytes", "live managed values", "managed value bytes"][mode]),
                "{message}"
            );
            assert_eq!((r.live, r.charged_bytes), (live, charged));
            assert_eq!(r.collection_temporary, 0);
            assert_eq!(r.get_string(text).unwrap(), "\n".repeat(64));
        }
        let mut r = fixture();
        let text = r.allocate_string("\n".repeat(64)).unwrap();
        let style = r.tagged(STYLE, 0, 0).unwrap();
        let presentation = r.tagged(PRESENTATION, 0, 0).unwrap();
        r.budgets.string_bytes = 128;
        let line = r
            .collection_transaction(|r| {
                r.console_line(
                    &[(text, 4), (style, STYLE), (presentation, PRESENTATION)],
                    LINE,
                )
            })
            .unwrap();
        let value = r.rf(line, LINE, 0).unwrap();
        assert_eq!(r.get_string(value).unwrap(), "\\n".repeat(64));
    }
    #[test]
    fn authentic_exit_identity_with_malformed_fields_is_refused() {
        for mode in 0..3 {
            let mut r = fixture();
            let index = r.schema_index(EXIT).unwrap();
            if mode == 0 {
                r.schemas[index].fields[0].name = "other".into();
            }
            if mode == 1 {
                r.schemas[index].fields[0].kind = Some(0);
            }
            if mode == 2 {
                r.schemas[index].fields.clear();
            }
            assert!(matches!(
                r.console_exit_status(0, EXIT),
                Err(RuntimeError::Verification(_))
            ));
        }
        let r = fixture();
        assert_eq!(r.console_exit_status(0, NAT).unwrap(), None);
    }
    #[test]
    fn completion_requires_explicitly_settled_console_owners() {
        let mut r = fixture();
        let mut h = rava_host::Host::memory();
        h.install_console_memory(vec![], [Default::default(); 3])
            .unwrap();
        h.install_io_work(
            rava_host::IOWorkPolicy::release(rava_host::RELEASE_CLEANUP_GRACE).unwrap(),
        )
        .unwrap();
        let g = h
            .grant(rava_host::Request {
                name: "console".into(),
                kind: Kind::Console,
                root: None,
                maximum: 8,
                persistence: rava_host::Persistence::Written,
                provider: None,
                file_policy: None,
            })
            .unwrap();
        let c = rava_host::transport::Cancellation::default();
        let mut b = rava_host::files::Budget {
            maximum_entries: 100,
            maximum_bytes: 8 << 20,
            maximum_steps: 10000,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: &c,
            active: vec![],
        };
        let owner = h
            .open_console(g, Channel::Output, r.resource_task, &mut b)
            .unwrap()
            .unwrap();
        r.host = h;
        r.io_handles.insert(42, owner);
        let code = r.natural(NAT, 37).unwrap();
        let value = r.build_record(EXIT, &[code]).unwrap();
        r.leave(value, EXIT).unwrap();
        assert!(
            r.finish(value, EXIT)
                .unwrap_err()
                .to_string()
                .contains("unclosed IO owner")
        );
        r.host
            .close_resource(owner, r.resource_task)
            .unwrap()
            .unwrap();
        r.io_handles.remove(&42);
        assert_eq!(r.finish(value, EXIT).unwrap(), "");
        assert_eq!(r.application_exit_status(), 37);
    }
}
