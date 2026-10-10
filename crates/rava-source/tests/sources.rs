use rava_source::{Diagnostic, Label, Position, Severity, SourceError, SourceLimit, SourceStore};
use std::io::{self, Cursor, Read};

fn source(text: &str) -> (SourceStore, std::sync::Arc<rava_source::SourceSnapshot>) {
    let mut store = SourceStore::default();
    let snapshot = store
        .add("main.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    (store, snapshot)
}

#[test]
fn original_bytes_and_crlf_are_preserved() {
    let (_, s) = source("first\r\nsecond\n");
    assert_eq!(s.text(), "first\r\nsecond\n");
    assert_eq!(s.line_count(), 3);
    assert_eq!(s.line_text(1), Some("first"));
    assert_eq!(s.line_text(2), Some("second"));
    assert_eq!(s.line_text(3), Some(""));
    assert_eq!(s.position(7).unwrap().line, 2);
    assert_eq!(s.position(7).unwrap().byte_column, 1);
}

#[test]
fn empty_file_has_one_empty_line() {
    let (store, s) = source("");
    assert_eq!(s.line_count(), 1);
    assert_eq!(s.line_text(1), Some(""));
    assert_eq!(store.slice(s.span(0..0).unwrap()).unwrap(), "");
    assert_eq!(
        s.position(0).unwrap(),
        Position {
            line: 1,
            byte_column: 1,
            scalar_column: 1,
            utf16_column: 1
        }
    );
}

#[test]
fn eof_without_final_newline_is_valid() {
    let (_, s) = source("abc");
    assert_eq!(s.position(3).unwrap().scalar_column, 4);
    assert_eq!(s.line_count(), 1);
    assert_eq!(s.line_text(1), Some("abc"));
}

#[test]
fn line_bounds_and_lone_carriage_return() {
    let (_, s) = source("a\r");
    assert_eq!(s.line_text(0), None);
    assert_eq!(s.line_text(2), Some(""));
    assert_eq!(s.line_text(1), Some("a"));
    assert_eq!(s.position(2).unwrap().line, 2);
}

#[test]
fn unicode_columns_distinguish_units() {
    let (_, s) = source("é😀x");
    assert_eq!(
        s.position(6).unwrap(),
        Position {
            line: 1,
            byte_column: 7,
            scalar_column: 3,
            utf16_column: 4
        }
    );
    assert_eq!(s.slice(s.span(2..6).unwrap()).unwrap(), "😀");
}

#[test]
fn spans_reject_mid_codepoints() {
    let (_, s) = source("é😀");
    assert!(matches!(
        s.span(1..2),
        Err(SourceError::MidCodepoint { offset: 1 })
    ));
    assert!(matches!(
        s.span(0..3),
        Err(SourceError::MidCodepoint { offset: 3 })
    ));
    assert!(matches!(
        s.position(4),
        Err(SourceError::MidCodepoint { offset: 4 })
    ));
}

#[test]
fn spans_validate_order_and_bounds() {
    let (_, s) = source("abc");
    let start = 2;
    let end = 1;
    assert!(matches!(
        s.span(start..end),
        Err(SourceError::InvalidRange { .. })
    ));
    assert!(matches!(
        s.span(0..4),
        Err(SourceError::InvalidRange { .. })
    ));
    assert!(matches!(
        s.position(usize::MAX),
        Err(SourceError::InvalidRange { .. })
    ));
}

#[test]
fn half_open_spans_slice_exactly() {
    let (store, s) = source("return 42");
    let span = s.span(7..9).unwrap();
    assert_eq!(span.range(), 7..9);
    assert_eq!(span.file(), s.file());
    assert_eq!(span.revision(), s.revision());
    assert_eq!(store.slice(span).unwrap(), "42");
}

#[test]
fn revisions_preserve_older_snapshots() {
    let (mut store, first) = source("old");
    let old_span = first.span(0..3).unwrap();
    let second = store
        .revise(first.file(), b"newer", SourceLimit::default())
        .unwrap();
    assert_eq!(second.file(), first.file());
    assert_eq!(second.revision().number(), 1);
    assert_eq!(store.slice(old_span).unwrap(), "old");
    assert!(matches!(
        second.slice(old_span),
        Err(SourceError::WrongSnapshot)
    ));
    assert_eq!(first.text(), "old");
}

#[test]
fn failed_revision_keeps_next_revision_available() {
    let (mut store, s) = source("valid");
    assert!(
        store
            .revise(s.file(), &[0xff], SourceLimit::default())
            .is_err()
    );
    let next = store
        .revise(s.file(), b"updated", SourceLimit::default())
        .unwrap();
    assert_eq!(next.revision().number(), 1);
}

#[test]
fn file_identities_are_unique_across_stores() {
    let (_, a) = source("same");
    let (mut other, b) = source("same");
    assert_ne!(a.file(), b.file());
    assert!(matches!(
        b.slice(a.span(0..4).unwrap()),
        Err(SourceError::WrongSnapshot)
    ));
    assert!(matches!(
        other.revise(a.file(), b"bad", SourceLimit::default()),
        Err(SourceError::UnknownFile)
    ));
    assert!(matches!(
        other.slice(a.span(0..4).unwrap()),
        Err(SourceError::UnknownRevision)
    ));
}

#[test]
fn invalid_utf8_reports_original_offset() {
    let mut store = SourceStore::default();
    assert!(matches!(
        store.add("x", &[b'a', 0xff], SourceLimit::default()),
        Err(SourceError::InvalidUtf8 {
            offset: 1,
            length: Some(1)
        })
    ));
    assert!(matches!(
        store.add("x", &[0xe2, 0x82], SourceLimit::default()),
        Err(SourceError::InvalidUtf8 {
            offset: 0,
            length: None
        })
    ));
}

#[test]
fn source_limit_accepts_boundary_and_rejects_overflow() {
    let mut store = SourceStore::default();
    let limit = SourceLimit { max_bytes: 3 };
    assert!(store.add("ok", b"abc", limit).is_ok());
    assert!(matches!(
        store.add("large", b"abcd", limit),
        Err(SourceError::TooLarge {
            limit: 3,
            observed: 4
        })
    ));
    assert!(
        store
            .add("empty", b"", SourceLimit { max_bytes: 0 })
            .is_ok()
    );
}

#[test]
fn bounded_reader_consumes_at_most_one_extra_byte() {
    let mut reader = Cursor::new(vec![b'x'; 1000]);
    let mut store = SourceStore::default();
    assert!(matches!(
        store.add_reader("large", &mut reader, SourceLimit { max_bytes: 7 }),
        Err(SourceError::TooLarge {
            limit: 7,
            observed: 8
        })
    ));
    assert_eq!(reader.position(), 8);
}

#[test]
fn reader_boundary_and_limit_overflow() {
    let mut store = SourceStore::default();
    assert_eq!(
        store
            .add_reader("ok", Cursor::new(b"abc"), SourceLimit { max_bytes: 3 })
            .unwrap()
            .text(),
        "abc"
    );
    assert!(matches!(
        store.add_reader(
            "x",
            Cursor::new(b""),
            SourceLimit {
                max_bytes: usize::MAX
            }
        ),
        Err(SourceError::InvalidLimit)
    ));
}

struct FailingReader;
impl Read for FailingReader {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("fixture read failure"))
    }
}

#[test]
fn reader_failures_propagate() {
    let mut store = SourceStore::default();
    let error = store
        .add_reader("failed", FailingReader, SourceLimit::default())
        .unwrap_err();
    assert!(matches!(error, SourceError::Io(_)));
    assert!(error.to_string().contains("fixture read failure"));
}

#[test]
fn snapshots_outlive_the_store() {
    let (_, snapshot) = source("retained");
    assert_eq!(snapshot.text(), "retained");
    assert_eq!(snapshot.name(), "main.rava");
}

#[test]
fn diagnostic_labels_keep_the_source_revision() {
    let (_, source) = source("return true");
    let mut diagnostic = Diagnostic::error("E_TYPE", "expected Int, found Bool");
    diagnostic.rule = Some("R022");
    diagnostic.labels.push(Label {
        span: source.span(7..11).unwrap(),
        message: "Bool expression".to_owned(),
        primary: true,
    });
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(source.slice(diagnostic.labels[0].span).unwrap(), "true");
    assert_eq!(diagnostic.code, "E_TYPE");
}

#[test]
fn byte_positions_cover_all_unicode_boundaries() {
    for text in ["", "abc", "é😀x", "e\u{301}\nñ", "a\r\n😀\n"] {
        let (_, snapshot) = source(text);
        for offset in 0..=text.len() {
            if text.is_char_boundary(offset) {
                let pos = snapshot.position(offset).unwrap();
                let prefix = &text[..offset];
                let line_prefix = prefix.rsplit('\n').next().unwrap();
                assert_eq!(pos.line, prefix.bytes().filter(|&b| b == b'\n').count() + 1);
                assert_eq!(pos.byte_column, line_prefix.len() + 1);
                assert_eq!(pos.scalar_column, line_prefix.chars().count() + 1);
                assert_eq!(pos.utf16_column, line_prefix.encode_utf16().count() + 1);
            } else {
                assert!(snapshot.position(offset).is_err());
            }
        }
    }
}
#[test]
fn unavailable_source_coordinates_keep_the_original_byte_domain() {
    use rava_source::{
        SourceError,
        diagnostic::{FactValue, Reason},
    };
    let d = SourceError::MidCodepoint { offset: 7 }.diagnostic("unicode.rava");
    let e = d.explanation.unwrap();
    assert_eq!(e.reason, Reason::SourceLocation);
    e.validate().unwrap();
    assert!(e.facts.iter().any(|f| matches!(
        f.value,
        FactValue::Source {
            byte_offset: Some(7),
            ..
        }
    )));
    assert!(d.labels.is_empty());
}
