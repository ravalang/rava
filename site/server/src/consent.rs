//! The cookie choice. Nothing on the site needs a cookie, so none is set before the reader
//! chooses. Rejecting sets one strictly necessary cookie that remembers the choice. Accepting also
//! sets a visitor identifier that lasts 400 days and a session identifier.

pub const CONSENT: &str = "rava_consent";
pub const VISITOR: &str = "rava_visitor";
pub const SESSION: &str = "rava_session";
const ONE_YEAR: u64 = 365 * 24 * 60 * 60;
/// The longest lifetime that browsers allow a cookie.
const FOUR_HUNDRED_DAYS: u64 = 400 * 24 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Accepted,
    Rejected,
    Unset,
}

impl Choice {
    pub fn word(self) -> &'static str {
        match self {
            Choice::Accepted => "accepted",
            Choice::Rejected => "rejected",
            Choice::Unset => "none",
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cookies {
    pub choice: Option<Choice>,
    pub visitor: Option<String>,
    pub session: Option<String>,
}

impl Cookies {
    pub fn choice(&self) -> Choice {
        self.choice.unwrap_or(Choice::Unset)
    }
}

fn valid_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Read the three cookies from a `Cookie` header. Values that are not well formed are ignored.
pub fn parse(header: Option<&str>) -> Cookies {
    let mut cookies = Cookies::default();
    for pair in header.unwrap_or("").split(';') {
        let Some((name, value)) = pair.trim().split_once('=') else {
            continue;
        };
        match name {
            CONSENT => {
                cookies.choice = match value {
                    "accept" => Some(Choice::Accepted),
                    "reject" => Some(Choice::Rejected),
                    _ => None,
                }
            }
            VISITOR if valid_id(value) => cookies.visitor = Some(value.to_owned()),
            SESSION if valid_id(value) => cookies.session = Some(value.to_owned()),
            _ => {}
        }
    }
    cookies
}

/// A random 128-bit identifier in lowercase hexadecimal.
pub fn new_id() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the operating system provides random bytes");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn attributes(secure: bool) -> &'static str {
    if secure {
        "; Path=/; SameSite=Lax; HttpOnly; Secure"
    } else {
        "; Path=/; SameSite=Lax; HttpOnly"
    }
}

pub fn choice_cookie(choice: Choice, secure: bool) -> String {
    let value = if choice == Choice::Accepted {
        "accept"
    } else {
        "reject"
    };
    format!(
        "{CONSENT}={value}; Max-Age={ONE_YEAR}{}",
        attributes(secure)
    )
}

pub fn visitor_cookie(id: &str, secure: bool) -> String {
    format!(
        "{VISITOR}={id}; Max-Age={FOUR_HUNDRED_DAYS}{}",
        attributes(secure)
    )
}

/// A session cookie has no `Max-Age`: the browser drops it when it closes.
pub fn session_cookie(id: &str, secure: bool) -> String {
    format!("{SESSION}={id}{}", attributes(secure))
}

pub fn expire_cookie(name: &str, secure: bool) -> String {
    format!("{name}=; Max-Age=0{}", attributes(secure))
}

/// A same-site path to return to, or `/privacy/`. Anything else could send the reader away.
pub fn safe_return(value: &str) -> String {
    let local = value.starts_with('/')
        && !value.starts_with("//")
        && !value.contains('\\')
        && !value.chars().any(char::is_control);
    if local && value.len() <= 512 && value != "/consent/" {
        value.to_owned()
    } else {
        "/privacy/".to_owned()
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The banner. Accept and Reject are the same size and style, and the form needs no JavaScript.
pub fn banner(return_path: &str) -> String {
    format!(
        "<aside class=\"consent\" aria-label=\"Cookie choice\"><form method=\"post\" action=\"/consent/\"><p>This site records how it is used. You can also let it recognise you when you come back, with two cookies. <a href=\"/privacy/\">What is recorded</a></p><input type=\"hidden\" name=\"return\" value=\"{}\"><button type=\"submit\" name=\"choice\" value=\"accept\">Accept</button><button type=\"submit\" name=\"choice\" value=\"reject\">Reject</button></form></aside>",
        escape(return_path)
    )
}

/// Put the banner before the last `</body>`.
pub fn inject(html: &str, banner: &str) -> String {
    match html.rfind("</body>") {
        Some(at) => format!("{}{banner}{}", &html[..at], &html[at..]),
        None => html.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_are_read_and_malformed_values_are_ignored() {
        let id = "0123456789abcdef0123456789abcdef";
        let header = format!("other=1; {CONSENT}=accept; {VISITOR}={id}; {SESSION}=not-an-id");
        let cookies = parse(Some(&header));
        assert_eq!(cookies.choice(), Choice::Accepted);
        assert_eq!(cookies.visitor.as_deref(), Some(id));
        assert_eq!(cookies.session, None);
        assert_eq!(parse(Some("rava_consent=maybe")).choice(), Choice::Unset);
        assert_eq!(parse(None), Cookies::default());
        assert_eq!(
            parse(Some(&format!("{VISITOR}=0123456789ABCDEF0123456789ABCDEF"))).visitor,
            None
        );
    }

    #[test]
    fn identifiers_are_random_hex() {
        let a = new_id();
        assert!(valid_id(&a));
        assert_ne!(a, new_id());
    }

    #[test]
    fn the_visitor_cookie_lasts_400_days_and_the_session_cookie_has_no_lifetime() {
        assert!(visitor_cookie("a", false).contains("Max-Age=34560000"));
        assert!(!session_cookie("a", false).contains("Max-Age"));
        assert!(choice_cookie(Choice::Rejected, true).starts_with("rava_consent=reject;"));
        assert!(choice_cookie(Choice::Accepted, true).contains("; Secure"));
        assert!(!choice_cookie(Choice::Accepted, false).contains("Secure"));
        assert!(expire_cookie(VISITOR, false).contains("Max-Age=0"));
    }

    #[test]
    fn only_local_paths_are_returned_to() {
        assert_eq!(safe_return("/docs/1/"), "/docs/1/");
        for bad in [
            "https://evil.example/",
            "//evil.example",
            "/\\evil",
            "evil",
            "",
            "/consent/",
            "/a\nb",
        ] {
            assert_eq!(safe_return(bad), "/privacy/", "{bad:?}");
        }
    }

    #[test]
    fn the_banner_goes_before_the_last_closing_body_tag_and_escapes_the_path() {
        let html = "<html><body>a</body></html>";
        let out = inject(html, &banner("/x/?a=\"1\"&b"));
        assert!(out.ends_with("</body></html>") && out.contains("<aside class=\"consent\""));
        assert!(out.contains("value=\"/x/?a=&quot;1&quot;&amp;b\""));
        assert_eq!(inject("no body", "B"), "no body");
    }
}
