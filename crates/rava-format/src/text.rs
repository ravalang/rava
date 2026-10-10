//! Fixed RFC 5646 well-formed syntax; no registry or preferred-value rewriting.
pub fn valid_language(tag: &str) -> bool {
    if tag.is_empty() || tag.len() > 255 || !tag.is_ascii() {
        return false;
    }
    const GRANDFATHERED: &[&str] = &[
        "en-gb-oed",
        "i-ami",
        "i-bnn",
        "i-default",
        "i-enochian",
        "i-hak",
        "i-klingon",
        "i-lux",
        "i-mingo",
        "i-navajo",
        "i-pwn",
        "i-tao",
        "i-tay",
        "i-tsu",
        "sgn-be-fr",
        "sgn-be-nl",
        "sgn-ch-de",
        "art-lojban",
        "cel-gaulish",
        "no-bok",
        "no-nyn",
        "zh-guoyu",
        "zh-hakka",
        "zh-min",
        "zh-min-nan",
        "zh-xiang",
    ];
    if GRANDFATHERED.iter().any(|g| tag.eq_ignore_ascii_case(g)) {
        return true;
    }
    let mut parts = [""; 128];
    let mut count = 0;
    for part in tag.split('-') {
        if part.is_empty() || part.len() > 8 || !part.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
        parts[count] = part;
        count += 1;
    }
    let parts = &parts[..count];
    if parts[0].eq_ignore_ascii_case("x") {
        return count > 1;
    }
    let alpha = |s: &str| s.bytes().all(|b| b.is_ascii_alphabetic());
    let first = parts[0];
    if !(2..=8).contains(&first.len()) || !alpha(first) {
        return false;
    }
    let mut i = 1;
    if first.len() <= 3 {
        for _ in 0..3 {
            if i < count && parts[i].len() == 3 && alpha(parts[i]) {
                i += 1;
            } else {
                break;
            }
        }
    }
    if i < count && parts[i].len() == 4 && alpha(parts[i]) {
        i += 1;
    }
    if i < count
        && (parts[i].len() == 2 && alpha(parts[i])
            || parts[i].len() == 3 && parts[i].bytes().all(|b| b.is_ascii_digit()))
    {
        i += 1;
    }
    let variants = i;
    while i < count
        && (parts[i].len() >= 5 || parts[i].len() == 4 && parts[i].as_bytes()[0].is_ascii_digit())
    {
        if parts[variants..i]
            .iter()
            .any(|p| p.eq_ignore_ascii_case(parts[i]))
        {
            return false;
        }
        i += 1;
    }
    let mut singletons = [false; 36];
    while i < count && parts[i].len() == 1 && !parts[i].eq_ignore_ascii_case("x") {
        let b = parts[i].as_bytes()[0].to_ascii_lowercase();
        let key = if b.is_ascii_digit() {
            (b - b'0') as usize
        } else {
            (b - b'a') as usize + 10
        };
        if singletons[key] {
            return false;
        }
        singletons[key] = true;
        i += 1;
        let start = i;
        while i < count && parts[i].len() >= 2 {
            i += 1;
        }
        if start == i {
            return false;
        }
    }
    if i < count && parts[i].eq_ignore_ascii_case("x") {
        return i + 1 < count;
    }
    i == count
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn complete_language_grammar() {
        for tag in [
            "und",
            "EN",
            "pt-AO",
            "zh-cmn-Hans-CN",
            "ar-aao-abh-abv",
            "es-419",
            "de-CH-1901",
            "sl-rozaj-biske-1994",
            "en-a-abc-b-def-x-Q",
            "x-a",
            "i-klingon",
            "en-GB-oed",
            "sgn-BE-FR",
            "abcdefgh",
            "en-0-abc",
        ] {
            assert!(valid_language(tag), "{tag}");
        }
        for tag in [
            "",
            "x",
            "x-",
            "en_Us",
            "é",
            "e",
            "abcdefghi",
            "en-a",
            "en-a-a",
            "en-a-abc-A-def",
            "sl-rozaj-ROZAJ",
            "en-US-US",
            "en-abc-def-ghi-jkl",
            "en-abcd-abcd",
            "en-x",
            "en--US",
            "en-1234-1234",
            "i-unknown",
            "en-a-abcdefghi",
        ] {
            assert!(!valid_language(tag), "{tag}");
        }
        assert!(!valid_language(&"a".repeat(256)));
        assert!(valid_language(&format!("x-{}a", "a-".repeat(126))));
    }
}
