use super::*;

#[derive(Default)]
struct Count {
    tokens: usize,
    commands: usize,
}
impl Visitor for Count {
    fn token(&mut self, _: usize, _: usize, _: Token<'_>) {
        self.tokens += 1;
    }
    fn end_command(&mut self, _: usize, _: usize) {
        self.commands += 1;
    }
}
fn parse(text: &str) -> Result<Count, LoadError> {
    let mut count = Count::default();
    assert_eq!(Scanner::new(text).scan(&mut count)?, count.commands);
    Ok(count)
}

#[test]
fn quoted_values_preserve_empty_unicode_and_the_two_supported_escapes() {
    struct Expected;
    impl Visitor for Expected {
        fn token(&mut self, command: usize, index: usize, token: Token<'_>) {
            assert_eq!(command, 0);
            let values = ["/tool/clang", "", "ação 🦀", "quote\"slash\\end"];
            assert!(token.equals(values[index].as_bytes()));
            assert!(!token.equals(b"different"));
        }
        fn end_command(&mut self, command: usize, count: usize) {
            assert_eq!((command, count), (0, 4));
        }
    }
    assert_eq!(
        Scanner::new(" \"/tool/clang\" \"\" \"ação 🦀\" \"quote\\\"slash\\\\end\"")
            .scan(&mut Expected)
            .unwrap(),
        1
    );
}

#[test]
fn matches_python_whitespace_line_boundaries_and_banner_rules() {
    for space in [
        '\t', '\u{1f}', ' ', '\u{a0}', '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}',
        '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200a}',
        '\u{202f}', '\u{205f}', '\u{3000}',
    ] {
        let count = parse(&format!("{space}\"/clang\"{space}\"\"{space}")).unwrap();
        assert_eq!((count.commands, count.tokens), (1, 2), "{space:?}");
    }
    for line in [
        "\n", "\r", "\r\n", "\u{b}", "\u{c}", "\u{1c}", "\u{1d}", "\u{1e}", "\u{85}", "\u{2028}",
        "\u{2029}",
    ] {
        let text = format!("{line} \"/clang\"{line}\t\"/ld\"{line}{line}");
        let count = parse(&text).unwrap();
        assert_eq!((count.commands, count.tokens), (2, 2), "{line:?}");
    }
    let mut text = String::new();
    for header in HEADERS {
        text.push_str(&format!("\t{header}retained banner  \n"));
    }
    text.push_str(" (in-process) \n \"/clang\"\n");
    assert_eq!(parse(&text).unwrap().commands, 1);
    for text in [
        "clang version\n \"/clang\"", // The exact prefix includes a space.
        "CLANG version 1\n \"/clang\"",
        "(in-process) suffix\n \"/clang\"",
        "\u{200b}\"/clang\"", // Zero-width space is not Python whitespace.
        "\u{feff}\"/clang\"",
    ] {
        assert!(
            matches!(parse(text), Err(LoadError::Invalid(_))),
            "{text:?}"
        );
    }
}

#[test]
fn rejects_unsupported_records_quotes_escapes_nul_and_relative_executables() {
    for text in [
        "",
        " \n",
        "clang version 1\n",
        "\"/clang\"",
        " warning: issue",
        " /clang",
        " ''",
        " \"\"",
        " \"clang\"",
        " \"./clang\"",
        " \"/clang",
        " \"/clang\" \"unterminated",
        " \"/clang\" unquoted",
        " \"/clang\"\"adjacent\"",
        " \"/clang\" \"nul\0\"",
        " \"/clang\" \"back\\n\"",
        " \"/clang\" \"back\\t\"",
        " \"/clang\" \"back\\x41\"",
        " \"/clang\" \"back\\",
        " \"/clang\" \"split\nline\"",
        " \"/clang\" ; \"/ld\"",
    ] {
        assert!(
            matches!(parse(text), Err(LoadError::Invalid(_))),
            "{text:?}"
        );
    }
}

#[test]
fn exact_command_token_and_decoded_byte_limits() {
    assert_eq!(parse(&" \"/clang\"\n".repeat(16)).unwrap().commands, 16);
    assert!(matches!(
        parse(&" \"/clang\"\n".repeat(17)),
        Err(LoadError::Configuration(error)) if error.limit.is_some()
    ));
    let text = format!(" \"/clang\"{}", " \"\"".repeat(4095));
    assert_eq!(parse(&text).unwrap().tokens, 4096);
    assert!(
        matches!(parse(&(text + " \"\"")), Err(LoadError::Configuration(error)) if error.limit.is_some())
    );
    // The count is shared across commands, rather than reset at each line.
    let arguments = " \"\"".repeat(2047);
    let text = format!(" \"/clang\"{arguments}\n \"/ld\"{arguments}");
    assert_eq!(parse(&text).unwrap().tokens, 4096);
    assert!(
        matches!(parse(&(text + " \"\"")), Err(LoadError::Configuration(error)) if error.limit.is_some())
    );
    for value in ["x".repeat(4096), "🦀".repeat(1024), "\\\\".repeat(4096)] {
        assert_eq!(
            parse(&format!(" \"/clang\" \"{value}\"")).unwrap().tokens,
            2
        );
        assert!(matches!(
            parse(&format!(" \"/clang\" \"{value}x\"")),
            Err(LoadError::Configuration(error)) if error.limit.is_some()
        ));
    }
}

#[test]
fn retained_macos_and_linux_capture_traces_use_the_same_grammar() {
    for fixture in [
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/fixtures/configuration-host/macos-driver.json"
        )),
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/fixtures/configuration-host/linux-driver.json"
        )),
    ] {
        let value: serde_json::Value = serde_json::from_str(fixture).unwrap();
        for stage in ["compile", "link"] {
            let raw = value[stage].as_str().unwrap();
            let mut text = raw.to_owned();
            while let Some(start) = text.find("{{") {
                let end = start + text[start..].find("}}").unwrap() + 2;
                let name = text[start + 2..end - 2].to_owned();
                text.replace_range(start..end, &format!("/fixture/{name}"));
            }
            let count = parse(&text).unwrap();
            assert_eq!(count.commands, 1, "{stage}: {text}");
            assert!(count.tokens > 8);
        }
    }
}
