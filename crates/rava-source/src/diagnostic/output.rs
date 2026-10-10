//! Count accepted output bytes without retaining program contents.
use super::{Explanation, FactValue, Reason};
use crate::Diagnostic;
use std::io::{self, Write};

#[derive(Debug)]
pub struct WriteFailure {
    pub error: io::Error,
    pub stage: &'static str,
    pub requested: usize,
    pub written: usize,
}
impl WriteFailure {
    pub fn diagnostic(&self) -> Diagnostic {
        let mut e = Explanation::new(Reason::OutputFailure);
        e.fact(FactValue::Operation(self.stage.into()), None);
        e.fact(
            FactValue::Output {
                stage: self.stage.into(),
                stream: "stdout".into(),
                requested_bytes: self.requested as u64,
                written_bytes: self.written as u64,
            },
            None,
        );
        e.fact(
            FactValue::External {
                operation: self.stage.into(),
                detail: self.error.to_string(),
            },
            None,
        );
        let mut d = Diagnostic::error("E_OUTPUT", "The output could not be written completely.")
            .explained(e);
        d.rule = Some("R072");
        d.notes.push(format!(
            "The output stream accepted {} of {} bytes. {}",
            self.written, self.requested, self.error
        ));
        d.notes.push(
            "Check that the receiving process or output destination is still available.".into(),
        );
        d
    }
}
pub fn write_all(output: &mut impl Write, bytes: &[u8]) -> Result<(), WriteFailure> {
    let mut written = 0;
    while written < bytes.len() {
        let error = match output.write(&bytes[written..]) {
            Ok(0) => io::Error::new(
                io::ErrorKind::WriteZero,
                "the stream accepted no further bytes",
            ),
            Ok(n) => {
                written += n;
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => error,
        };
        return Err(WriteFailure {
            error,
            stage: "write standard output",
            requested: bytes.len(),
            written,
        });
    }
    output.flush().map_err(|error| WriteFailure {
        error,
        stage: "flush standard output",
        requested: bytes.len(),
        written,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Receiver {
        left: usize,
        accepted: Vec<u8>,
        interrupted: bool,
    }
    impl Write for Receiver {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if !self.interrupted {
                self.interrupted = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            if self.left == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let n = self.left.min(bytes.len());
            self.left -= n;
            self.accepted.extend_from_slice(&bytes[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    #[test]
    fn partial_delivery_retains_byte_counts_without_payloads_or_retries() {
        let mut receiver = Receiver {
            left: 3,
            accepted: vec![],
            interrupted: false,
        };
        let error = write_all(&mut receiver, b"secret payload").unwrap_err();
        assert_eq!(receiver.accepted, b"sec");
        assert_eq!((error.written, error.requested), (3, 14));
        assert_eq!(error.error.kind(), io::ErrorKind::BrokenPipe);
        let d = error.diagnostic();
        d.explanation.as_ref().unwrap().validate().unwrap();
        assert!(!format!("{d:?}").contains("secret"));
    }
    #[test]
    fn a_flush_failure_keeps_accepted_bytes_and_its_stage() {
        struct Buffered(Vec<u8>);
        impl Write for Buffered {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                self.0.extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        let e = write_all(&mut Buffered(vec![]), b"result").unwrap_err();
        assert_eq!(
            (e.written, e.requested, e.stage),
            (6, 6, "flush standard output")
        );
        e.diagnostic().explanation.unwrap().validate().unwrap();
    }
}
