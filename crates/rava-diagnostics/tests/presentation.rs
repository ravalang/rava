use rava_diagnostics::{Color, Sources, diagnostic_json, human};
use rava_source::{Diagnostic, Label, SourceLimit, SourceStore};

fn without_ansi(value: &str) -> String {
    let mut out = String::new();
    let mut escape = false;
    for ch in value.chars() {
        if ch == '\x1b' {
            escape = true;
        } else if escape {
            if ch == 'm' {
                escape = false;
            }
        } else {
            out.push(ch);
        }
    }
    out
}
#[test]
fn exact_identifier_focus_and_location_last() {
    let source = SourceStore::default()
        .add(
            "basic.rava",
            b"  return value times facto\n",
            SourceLimit::default(),
        )
        .unwrap();
    let d = Diagnostic::at(
        "E_SCOPE",
        "R017",
        "`facto` is not defined here.",
        source.span(21..26).unwrap(),
    );
    let sources = Sources::new([source.as_ref()]);
    let plain = human(&d, &sources, false);
    assert_eq!(
        plain,
        "`facto` is not defined here.\n\n 1    return value times facto\n                         ^^^^^\n\nbasic.rava · line 1\n"
    );
    let styled = human(&d, &sources, true);
    assert!(styled.starts_with("\x1b[1m"));
    assert!(styled.contains("\x1b[31m"));
    assert_eq!(without_ansi(&styled), plain);
}
#[test]
fn each_label_uses_its_own_source_and_missing_sources_keep_byte_identity() {
    let mut store = SourceStore::default();
    let a = store
        .add("use.rava", b"return x\n", SourceLimit::default())
        .unwrap();
    let b = store
        .add(
            "definition.rava",
            b"\n\n  x of Int\n",
            SourceLimit::default(),
        )
        .unwrap();
    let mut d = Diagnostic::at(
        "E_TYPE",
        "R015",
        "The value has an incompatible type.",
        a.span(7..8).unwrap(),
    );
    d.labels.push(Label {
        span: b.span(4..5).unwrap(),
        message: "declared here".into(),
        primary: false,
    });
    let sources = Sources::new([a.as_ref(), b.as_ref()]);
    let json = diagnostic_json(&sources, &d);
    assert_eq!(json["labels"][1]["source"], "definition.rava");
    assert_eq!(json["labels"][1]["line"], 3);
    assert_eq!(json["labels"][1]["column"], 3);
    let missing = diagnostic_json(&Sources::new([a.as_ref()]), &d);
    assert!(missing["labels"][1]["source"].is_null());
    assert!(missing["labels"][1]["line"].is_null());
    assert_eq!(missing["labels"][1]["start"], 4);
    assert_eq!(missing["labels"][1]["revision"], 0);
    let rendered = human(&d, &sources, false);
    assert!(rendered.contains("definition.rava, line 3:\n"));
    assert!(rendered.contains("declared here\n"));
    assert_eq!(rendered.matches(" · line ").count(), 1);
    assert!(rendered.ends_with("use.rava · line 1\n"));
}
#[test]
fn late_focus_is_not_lost_to_field_limits() {
    let text = format!("{}facto", " ".repeat(5000));
    let source = SourceStore::default()
        .add("long.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let d = Diagnostic::at(
        "E_SCOPE",
        "R017",
        "Unknown binding.",
        source.span(5000..5005).unwrap(),
    );
    let out = human(&d, &Sources::new([source.as_ref()]), false);
    assert!(out.contains("facto\n"));
    assert!(out.contains("^^^^^\n"));
    assert!(out.len() < 200);
}
#[test]
fn unicode_tabs_and_source_controls_have_display_coordinates() {
    let text = "\t界e\u{301}\x1bX";
    let source = SourceStore::default()
        .add("unicode.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let byte = text.find('X').unwrap();
    let d = Diagnostic::at(
        "E_PARSE",
        "R007",
        "Unexpected value.",
        source.span(byte..byte + 1).unwrap(),
    );
    let out = human(&d, &Sources::new([source.as_ref()]), false);
    assert!(out.contains(" 1      界e\u{301}\\u{1b}X"));
    assert!(out.contains(&format!("{}^\n", " ".repeat(4 + 4 + 2 + 1 + 6))));
    assert!(!out.contains('\x1b'));
}
#[test]
fn multiline_half_open_range_does_not_mark_the_following_line() {
    let source = SourceStore::default()
        .add(
            "lines.rava",
            b"one\r\ntwo\r\nthree\r\n",
            SourceLimit::default(),
        )
        .unwrap();
    let d = Diagnostic::at(
        "E_PARSE",
        "R007",
        "Invalid expression.",
        source.span(0..10).unwrap(),
    );
    let out = human(&d, &Sources::new([source.as_ref()]), false);
    assert!(out.contains("one\n"));
    assert!(out.contains("two\n"));
    assert!(!out.contains("three"));
    assert!(out.ends_with("lines.rava · lines 1–2\n"));
}
#[test]
fn color_policy_is_deterministic() {
    assert!(Color::Auto.enabled(true, false, false));
    for state in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        assert!(!Color::Auto.enabled(state.0, state.1, state.2));
    }
    assert!(Color::Always.enabled(false, true, true));
    assert!(!Color::Never.enabled(true, false, false));
}
#[test]
fn unavailable_source_and_zero_width_eof_remain_readable() {
    let source = SourceStore::default()
        .add("eof.rava", b"times", SourceLimit::default())
        .unwrap();
    let d = Diagnostic::at(
        "E_PARSE",
        "R007",
        "A value is missing.",
        source.span(5..5).unwrap(),
    );
    let out = human(&d, &Sources::new([source.as_ref()]), false);
    assert!(out.contains(" 1  times\n         ^\n"));
    let missing = human(&d, &Sources::default(), false);
    assert!(missing.contains("Source excerpt unavailable."));
    assert!(!missing.contains("eof.rava"));
}

#[test]
fn emoji_joiners_modifiers_flags_and_variation_selectors_keep_the_focus_aligned() {
    for emoji in ["👩‍💻", "👍🏽", "🇦🇴", "☀️"] {
        let text = format!("{emoji} X");
        let source = SourceStore::default()
            .add("unicode.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let byte = text.find('X').unwrap();
        let d = Diagnostic::at(
            "E_PARSE",
            "R007",
            "Unexpected value.",
            source.span(byte..byte + 1).unwrap(),
        );
        let rendered = human(&d, &Sources::new([source.as_ref()]), false);
        assert!(rendered.contains("       ^\n"), "{emoji}: {rendered}");
    }
}

#[test]
fn numbered_source_lines_keep_multiline_and_wide_character_focus_aligned() {
    let text = format!("{}x\r\n\t界X\r\n", "\r\n".repeat(8));
    let source = SourceStore::default()
        .add("numbered.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let first = text.find('x').unwrap();
    let last = text.find('X').unwrap();
    let sources = Sources::new([source.as_ref()]);
    let d = Diagnostic::at(
        "E_PARSE",
        "R007",
        "Invalid expression.",
        source.span(first..last + 1).unwrap(),
    );
    let plain = human(&d, &sources, false);
    assert!(plain.contains("  9  x\n     ^\n"), "{plain}");
    assert!(plain.contains(" 10      界X\n"), "{plain}");
    assert_eq!(without_ansi(&human(&d, &sources, true)), plain);
    let d = Diagnostic::at(
        "E_PARSE",
        "R007",
        "Unexpected value.",
        source.span(last..last + 1).unwrap(),
    );
    assert!(human(&d, &sources, false).contains("\n           ^\n"));
}
