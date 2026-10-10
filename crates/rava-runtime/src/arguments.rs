//! Immutable argument admission and bounded byte-preserving kernels.
use super::*;
use rava_core::arguments::{ARGUMENTS_ROLE, MAX_ARGUMENT_BYTES, MAX_ARGUMENTS, MAX_TOTAL_BYTES};
use rava_source::diagnostic::{Explanation, FactValue, Reason};
#[cfg(test)]
mod kernel_tests;

/// Launch evidence deliberately contains indexes, lengths and limits only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArgumentLaunchError {
    TooMany {
        count: usize,
    },
    TooLarge {
        index: usize,
        bytes: usize,
        total: usize,
    },
    ContainsNul {
        index: usize,
    },
    UnexpectedInput {
        count: usize,
    },
}
impl std::fmt::Display for ArgumentLaunchError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooMany { count } => {
                write!(formatter, "argument count {count} exceeds {MAX_ARGUMENTS}")
            }
            Self::TooLarge {
                index,
                bytes,
                total,
            } => write!(
                formatter,
                "argument {index} has {bytes} bytes; aggregate {total} bytes exceeds the argument admission limits"
            ),
            Self::ContainsNul { index } => {
                write!(formatter, "argument {index} contains a NUL byte")
            }
            Self::UnexpectedInput { count } => write!(
                formatter,
                "the selected entry does not accept the {count} supplied arguments"
            ),
        }
    }
}
impl std::error::Error for ArgumentLaunchError {}
impl ArgumentLaunchError {
    pub fn diagnostic(&self) -> rava_source::Diagnostic {
        let mut explanation = Explanation::new(Reason::LaunchArguments);
        explanation.fact(
            FactValue::Operation("admit application arguments".into()),
            None,
        );
        explanation.fact(FactValue::Requirement {
            rule: "R073".into(),
            detail: "An Arguments entry accepts at most 4096 NUL-free values, each at most 1048576 bytes and at most 1048576 bytes in total.".into(),
        }, None);
        let mut bound = |name: &str, maximum: usize, observed: usize| {
            explanation.fact(
                FactValue::Budget {
                    name: name.into(),
                    maximum: Some(maximum as u64),
                    observed: Some(observed as u64),
                },
                None,
            );
        };
        match *self {
            Self::TooMany { count } => bound("application argument count", MAX_ARGUMENTS, count),
            Self::TooLarge {
                index,
                bytes,
                total,
            } => {
                bound("argument index", MAX_ARGUMENTS - 1, index);
                bound("argument bytes", MAX_ARGUMENT_BYTES, bytes);
                bound("aggregate argument bytes", MAX_TOTAL_BYTES, total);
            }
            Self::ContainsNul { index } => bound("argument index", MAX_ARGUMENTS - 1, index),
            Self::UnexpectedInput { count } => {
                bound("arguments accepted by selected entry", 0, count)
            }
        }
        rava_source::Diagnostic::error("E_LAUNCH", self.to_string()).explained(explanation)
    }
}

/// Perform all admission passes before allocating or copying payload bytes.
pub fn validate_launch_input(input: &[Vec<u8>]) -> Result<(), ArgumentLaunchError> {
    validate_borrowed_input(input.len(), input.iter().map(Vec::as_slice))
}
/// Check OS storage before a launcher copies it or selects host resources.
pub fn validate_os_arguments(input: &[std::ffi::OsString]) -> Result<(), ArgumentLaunchError> {
    use std::os::unix::ffi::OsStrExt;
    validate_borrowed_input(input.len(), input.iter().map(|value| value.as_bytes()))
}
fn validate_borrowed_input<'a>(
    count: usize,
    input: impl Iterator<Item = &'a [u8]> + Clone,
) -> Result<(), ArgumentLaunchError> {
    if count > MAX_ARGUMENTS {
        return Err(ArgumentLaunchError::TooMany {
            count: MAX_ARGUMENTS + 1,
        });
    }
    let mut total = 0usize;
    for (index, bytes) in input.clone().enumerate() {
        total = total.saturating_add(bytes.len());
        if bytes.len() > MAX_ARGUMENT_BYTES || total > MAX_TOTAL_BYTES {
            return Err(ArgumentLaunchError::TooLarge {
                index,
                bytes: bytes.len(),
                total,
            });
        }
    }
    for (index, bytes) in input.enumerate() {
        if bytes.contains(&0) {
            return Err(ArgumentLaunchError::ContainsNul { index });
        }
    }
    Ok(())
}

/// Explicit embedding snapshot; callers retain independent mutable input buffers.
pub fn snapshot_launch_input(input: &[Vec<u8>]) -> Result<Vec<Vec<u8>>, RuntimeError> {
    validate_launch_input(input).map_err(|error| RuntimeError::Launch(Box::new(error)))?;
    let mut snapshot = Vec::new();
    snapshot
        .try_reserve_exact(input.len())
        .map_err(|_| RuntimeError::allocation("argument entries", Some(input.len() as u64)))?;
    for bytes in input {
        let mut captured = Vec::new();
        captured
            .try_reserve_exact(bytes.len())
            .map_err(|_| RuntimeError::allocation("argument bytes", Some(bytes.len() as u64)))?;
        captured.extend_from_slice(bytes);
        snapshot.push(captured);
    }
    Ok(snapshot)
}

/// Consume Unix OS argument storage without a UTF-8 conversion or payload copy.
pub fn capture_os_arguments(
    input: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<Vec<Vec<u8>>, RuntimeError> {
    use std::os::unix::ffi::OsStringExt;
    let mut values = Vec::new();
    for value in input {
        if values.len() == MAX_ARGUMENTS {
            return Err(RuntimeError::Launch(Box::new(
                ArgumentLaunchError::TooMany {
                    count: MAX_ARGUMENTS + 1,
                },
            )));
        }
        values.try_reserve(1).map_err(|_| {
            RuntimeError::allocation("argument entries", Some(values.len() as u64 + 1))
        })?;
        values.push(value.into_vec());
    }
    validate_launch_input(&values).map_err(|error| RuntimeError::Launch(Box::new(error)))?;
    Ok(values)
}

impl Runtime {
    /// Charge byte traversal in bounded blocks, as well as individual list nodes.
    /// This keeps a full admitted payload within the existing graph-work ceiling.
    fn argument_byte_work(&mut self, bytes: usize) -> Result<(), RuntimeError> {
        for _ in 0..bytes.div_ceil(64) {
            self.tick()?;
        }
        Ok(())
    }

    fn argument_link(&self, value: u64, kind: u32) -> Result<Option<(u64, u64)>, RuntimeError> {
        let (link_kind, element) = self.list_shape(kind)?;
        let node = self.variant(value, kind)?;
        if node.case == 0 {
            return Ok(None);
        }
        let link = node.payload.ok_or(RuntimeError::InvalidKind)?;
        let head = self.rf(link, link_kind, 0)?;
        self.validate_value(head, element)?;
        Ok(Some((head, self.rf(link, link_kind, 1)?)))
    }
    fn argument_handles(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<Option<Vec<u64>>, RuntimeError> {
        let mut cursor = value;
        let mut count = 0usize;
        loop {
            self.tick()?;
            let Some((_, tail)) = self.argument_link(cursor, kind)? else {
                break;
            };
            if count == MAX_ARGUMENTS {
                return Ok(None);
            }
            count += 1;
            cursor = tail;
        }
        let mut values = self.vector(count)?;
        cursor = value;
        for _ in 0..count {
            self.tick()?;
            let (head, tail) = self
                .argument_link(cursor, kind)?
                .ok_or(RuntimeError::InvalidKind)?;
            values.push(head);
            cursor = tail;
        }
        Ok(Some(values))
    }

    fn arguments_issue(
        &mut self,
        out: u32,
        case: usize,
        index: Option<usize>,
    ) -> Result<u64, RuntimeError> {
        let issue_kind = self.payload_kind(out, 1)?;
        let issue = if let Some(index) = index {
            let index_kind = self.payload_kind(issue_kind, case)?;
            let nat = self.natural(self.field_kind(index_kind, 0)?, index)?;
            let index = self.build_record(index_kind, &[nat])?;
            self.tagged(issue_kind, case, index)?
        } else {
            self.new_variant(issue_kind, case, 0, NO_PAYLOAD)?
        };
        self.tagged(out, 1, issue)
    }

    pub(super) fn arguments_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::arguments::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
        let (value, kind) = args[0];
        let list_kind = if code == 133 {
            kind
        } else {
            self.field_kind(kind, 0)?
        };
        let list = if code == 133 {
            value
        } else {
            self.rf(value, kind, 0)?
        };
        let Some(values) = self.argument_handles(list, list_kind)? else {
            return if code == 133 {
                self.arguments_issue(out, 0, None)
            } else {
                Err(RuntimeError::InvalidKind)
            };
        };
        match code {
            133 => {
                let mut total = 0usize;
                for value in &values {
                    self.tick()?;
                    let bytes = self
                        .byte_buffers
                        .get(value)
                        .ok_or(RuntimeError::InvalidHandle)?;
                    total = total.saturating_add(bytes.len());
                    if bytes.len() > MAX_ARGUMENT_BYTES || total > MAX_TOTAL_BYTES {
                        return self.arguments_issue(out, 1, None);
                    }
                }
                for (index, value) in values.iter().enumerate() {
                    let bytes = self
                        .byte_buffers
                        .get(value)
                        .ok_or(RuntimeError::InvalidHandle)?
                        .clone();
                    self.argument_byte_work(bytes.len())?;
                    if bytes.contains(&0) {
                        return self.arguments_issue(out, 2, Some(index));
                    }
                }
                let argument_kind = self.payload_kind(out, 0)?;
                let value = self.build_record(argument_kind, &[list])?;
                self.tagged(out, 0, value)
            }
            134 => self.build_list(out, &values),
            135 => {
                // Validate the complete input before allocating any output String.
                for (index, value) in values.iter().enumerate() {
                    let bytes = self
                        .byte_buffers
                        .get(value)
                        .ok_or(RuntimeError::InvalidHandle)?
                        .clone();
                    self.argument_byte_work(bytes.len())?;
                    if std::str::from_utf8(&bytes).is_err() {
                        return self.arguments_issue(out, 3, Some(index));
                    }
                }
                let mut strings = self.vector(values.len())?;
                for value in values {
                    let bytes = self
                        .byte_buffers
                        .get(&value)
                        .ok_or(RuntimeError::InvalidHandle)?
                        .clone();
                    self.argument_byte_work(bytes.len())?;
                    self.revised_charge(0, 128 + bytes.len() * 2)?;
                    let mut string = String::new();
                    string.try_reserve_exact(bytes.len()).map_err(|_| {
                        RuntimeError::allocation("argument String bytes", Some(bytes.len() as u64))
                    })?;
                    string.push_str(
                        std::str::from_utf8(&bytes).map_err(|_| RuntimeError::InvalidKind)?,
                    );
                    strings.push(self.allocate_string(string)?);
                }
                let list = self.build_list(self.payload_kind(out, 0)?, &strings)?;
                self.tagged(out, 0, list)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    /// Called inside the entry's allocation frame; failure releases all new values.
    pub fn capture_argument_value(
        &mut self,
        kind: u32,
        input: &[Vec<u8>],
    ) -> Result<u64, RuntimeError> {
        rava_core::arguments::validate_shape(self, kind)
            .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
        validate_launch_input(input).map_err(|error| RuntimeError::Launch(Box::new(error)))?;
        self.collection_transaction(|runtime| {
            let list_kind = runtime.field_kind(kind, 0)?;
            let (_, byte_kind) = runtime.list_shape(list_kind)?;
            let mut values = runtime.vector(input.len())?;
            for bytes in input {
                runtime.argument_byte_work(bytes.len())?;
                values.push(runtime.wrapped_bytes(byte_kind, bytes)?);
            }
            let list = runtime.build_list(list_kind, &values)?;
            runtime.build_record(kind, &[list])
        })
    }

    /// Read-only rendering inspects at most the admitted number of list links
    /// and only byte-buffer lengths. The renderer includes the returned item
    /// count in its aggregate rendered-value budget.
    pub(super) fn arguments_counts(
        &self,
        value: u64,
        kind: u32,
    ) -> Result<(usize, usize), RuntimeError> {
        if self.role(kind) != ARGUMENTS_ROLE {
            return Err(RuntimeError::InvalidKind);
        }
        let list_kind = self.field_kind(kind, 0)?;
        let mut cursor = self.rf(value, kind, 0)?;
        let (mut count, mut total) = (0usize, 0usize);
        loop {
            let Some((head, tail)) = self.argument_link(cursor, list_kind)? else {
                return Ok((count, total));
            };
            if count == MAX_ARGUMENTS {
                return Err(RuntimeError::InvalidKind);
            }
            total = total
                .checked_add(
                    self.byte_buffers
                        .get(&head)
                        .ok_or(RuntimeError::InvalidHandle)?
                        .len(),
                )
                .ok_or(RuntimeError::InvalidKind)?;
            count += 1;
            cursor = tail;
        }
    }
    pub(super) fn arguments_equal(
        &mut self,
        a: u64,
        b: u64,
        kind: u32,
    ) -> Result<bool, RuntimeError> {
        if self.role(kind) != ARGUMENTS_ROLE {
            return Err(RuntimeError::InvalidKind);
        }
        let list_kind = self.field_kind(kind, 0)?;
        let (mut left, mut right) = (self.rf(a, kind, 0)?, self.rf(b, kind, 0)?);
        for _ in 0..=MAX_ARGUMENTS {
            self.tick()?;
            let (a, b) = match (
                self.argument_link(left, list_kind)?,
                self.argument_link(right, list_kind)?,
            ) {
                (None, None) => return Ok(true),
                (Some(a), Some(b)) => (a, b),
                _ => return Ok(false),
            };
            let av = self
                .byte_buffers
                .get(&a.0)
                .ok_or(RuntimeError::InvalidHandle)?
                .clone();
            let bv = self
                .byte_buffers
                .get(&b.0)
                .ok_or(RuntimeError::InvalidHandle)?
                .clone();
            self.argument_byte_work(av.len().min(bv.len()))?;
            if av != bv {
                return Ok(false);
            }
            left = a.1;
            right = b.1;
        }
        Err(RuntimeError::InvalidKind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admission_precedence_and_exact_boundaries() {
        let mut count = vec![vec![]; MAX_ARGUMENTS + 1];
        count[0] = vec![0; MAX_ARGUMENT_BYTES + 1];
        assert!(matches!(
            validate_launch_input(&count),
            Err(ArgumentLaunchError::TooMany { .. })
        ));
        assert!(matches!(
            validate_launch_input(&[vec![0], vec![1; MAX_ARGUMENT_BYTES]]),
            Err(ArgumentLaunchError::TooLarge { index: 1, .. })
        ));
        assert_eq!(
            validate_launch_input(&[vec![1], vec![0], vec![0]]),
            Err(ArgumentLaunchError::ContainsNul { index: 1 })
        );
        assert!(validate_launch_input(&vec![vec![]; MAX_ARGUMENTS]).is_ok());
        assert!(validate_launch_input(&[vec![1; MAX_ARGUMENT_BYTES]]).is_ok());
        assert!(validate_launch_input(&[vec![0xff], vec![], vec![0xff]]).is_ok());
    }
    #[test]
    fn explicit_snapshot_is_independent_and_evidence_redacts_payload() {
        let mut source = vec![b"private-value".to_vec(), vec![0xff]];
        let snapshot = snapshot_launch_input(&source).unwrap();
        source[0].fill(b'x');
        assert_eq!(snapshot[0], b"private-value");
        let error = validate_launch_input(&[b"private-value\0".to_vec()]).unwrap_err();
        assert!(!format!("{error:?} {error} {:?}", error.diagnostic()).contains("private-value"));
    }
}
