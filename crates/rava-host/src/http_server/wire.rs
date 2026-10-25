//! Request target validation and complete response preparation before commitment.
use super::{Response, ServerIssue};
use flate2::{Compression, write::GzEncoder};
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use std::io::Write;

pub(super) fn component(encoded: &str, query: bool) -> Result<String, ServerIssue> {
    let mut decoded = Vec::with_capacity(encoded.len());
    let bytes = encoded.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                let digit = |at: usize| {
                    bytes.get(at).copied().and_then(|byte| match byte {
                        b'0'..=b'9' => Some(byte - b'0'),
                        b'a'..=b'f' => Some(byte - b'a' + 10),
                        b'A'..=b'F' => Some(byte - b'A' + 10),
                        _ => None,
                    })
                };
                let high = digit(index + 1).ok_or(ServerIssue::InvalidRequest)?;
                let low = digit(index + 2).ok_or(ServerIssue::InvalidRequest)?;
                decoded.push(high * 16 + low);
                index += 3;
            }
            b'+' if query => {
                decoded.push(b' ');
                index += 1;
            }
            value => {
                decoded.push(value);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).map_err(|_| ServerIssue::InvalidRequest)
}

pub(super) fn target(uri: &http::Uri) -> Result<(String, Vec<(String, String)>), ServerIssue> {
    if uri.scheme().is_some() && uri.authority().is_none() {
        return Err(ServerIssue::InvalidRequest);
    }
    let path = uri.path();
    if !path.starts_with('/') {
        return Err(ServerIssue::InvalidRequest);
    }
    // Validate each segment independently. Keep the encoded path for routing so that an
    // encoded slash cannot introduce another segment and percent escapes are decoded once.
    for segment in path.split('/') {
        component(segment, false)?;
    }
    let mut query = Vec::new();
    for pair in uri
        .query()
        .unwrap_or("")
        .split('&')
        .filter(|part| !part.is_empty())
    {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        query.push((component(key, true)?, component(value, true)?));
    }
    Ok((path.to_owned(), query))
}

fn quality(value: &str) -> Option<u16> {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    match whole {
        "0" => {
            let mut number = 0;
            for byte in fraction.bytes() {
                number = number * 10 + u16::from(byte - b'0');
            }
            Some(number * 10_u16.pow((3 - fraction.len()) as u32))
        }
        "1" if fraction.bytes().all(|byte| byte == b'0') => Some(1000),
        _ => None,
    }
}

/// Explicit gzip refusal wins over a wildcard; malformed or contradictory entries refuse it.
pub(super) fn accepts_gzip(headers: &[(String, Vec<u8>)]) -> bool {
    let mut gzip = None;
    let mut wildcard = None;
    let mut identity = None;
    for (_, value) in headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("accept-encoding"))
    {
        let Ok(value) = std::str::from_utf8(value) else {
            return false;
        };
        for item in value.split(',') {
            let mut parts = item.split(';');
            let coding = parts.next().unwrap_or("").trim();
            let mut weight = 1000;
            let mut seen = false;
            for parameter in parts {
                let Some((name, value)) = parameter.trim().split_once('=') else {
                    return false;
                };
                if !name.trim().eq_ignore_ascii_case("q") || seen {
                    return false;
                }
                let Some(parsed) = quality(value.trim()) else {
                    return false;
                };
                weight = parsed;
                seen = true;
            }
            let slot = if coding.eq_ignore_ascii_case("gzip") {
                &mut gzip
            } else if coding == "*" {
                &mut wildcard
            } else if coding.eq_ignore_ascii_case("identity") {
                &mut identity
            } else {
                continue;
            };
            *slot = Some(slot.map_or(weight, |previous: u16| previous.min(weight)));
        }
    }
    let gzip = gzip.or(wildcard).unwrap_or(0);
    gzip > 0 && gzip >= identity.unwrap_or(0)
}

const RESERVED: &[&str] = &[
    "connection",
    "content-length",
    "transfer-encoding",
    "upgrade",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
];

pub(super) struct Prepared {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

fn compressible(headers: &HeaderMap) -> bool {
    let Some(value) = headers
        .get(http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let mime = value
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    mime.starts_with("text/")
        || mime == "application/json"
        || mime.ends_with("+json")
        || mime == "application/javascript"
        || mime == "application/xml"
        || mime.ends_with("+xml")
        || mime == "image/svg+xml"
}

struct BoundedOutput {
    bytes: Vec<u8>,
    maximum: usize,
}
impl Write for BoundedOutput {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.maximum.saturating_sub(self.bytes.len()) {
            return Err(std::io::Error::other(
                "compressed response exceeds its bound",
            ));
        }
        self.bytes
            .try_reserve_exact(bytes.len())
            .map_err(std::io::Error::other)?;
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `poll` checks request cancellation/deadline between bounded compression chunks.
pub(super) fn prepare(
    response: Response,
    maximum: usize,
    maximum_headers: usize,
    maximum_fields: usize,
    head: bool,
    negotiate_gzip: bool,
    mut poll: impl FnMut() -> Result<(), ServerIssue>,
) -> Result<Prepared, ServerIssue> {
    poll()?;
    let status = StatusCode::from_u16(response.status).map_err(|_| ServerIssue::InvalidResponse)?;
    if !(200..=599).contains(&response.status) {
        return Err(ServerIssue::InvalidResponse);
    }
    if response.body.len() > maximum {
        return Err(ServerIssue::ResponseTooLarge);
    }
    let bodyless = matches!(response.status, 204 | 304);
    if bodyless && !response.body.is_empty() {
        return Err(ServerIssue::BodyNotAllowed);
    }
    let mut headers = HeaderMap::new();
    let mut header_bytes = 0usize;
    for (name, value) in response.headers {
        if RESERVED
            .iter()
            .any(|reserved| name.eq_ignore_ascii_case(reserved))
        {
            return Err(ServerIssue::ReservedHeader);
        }
        header_bytes = header_bytes
            .checked_add(name.len())
            .and_then(|total| {
                total
                    .checked_add(value.len())
                    .and_then(|total| total.checked_add(4))
            })
            .ok_or(ServerIssue::HeadersTooLarge)?;
        if header_bytes > maximum_headers {
            return Err(ServerIssue::HeadersTooLarge);
        }
        let name =
            HeaderName::from_bytes(name.as_bytes()).map_err(|_| ServerIssue::InvalidResponse)?;
        let value = HeaderValue::from_bytes(&value).map_err(|_| ServerIssue::InvalidResponse)?;
        headers.append(name, value);
    }
    let transform_allowed = !headers
        .get_all(http::header::CACHE_CONTROL)
        .iter()
        .any(|value| {
            value.to_str().map_or(true, |value| {
                value.split(',').any(|directive| {
                    directive
                        .trim()
                        .split('=')
                        .next()
                        .unwrap_or("")
                        .eq_ignore_ascii_case("no-transform")
                })
            })
        });
    let compress = response.compress
        && negotiate_gzip
        && !head
        && !bodyless
        && response.body.len() >= 1024
        && response.status != 206
        && transform_allowed
        && !headers.contains_key(http::header::CONTENT_ENCODING)
        && !headers.contains_key(http::header::CONTENT_RANGE)
        && compressible(&headers);
    let mut body = response.body;
    if compress {
        let output = BoundedOutput {
            bytes: Vec::new(),
            maximum: maximum.min(body.len()),
        };
        let mut encoder = GzEncoder::new(output, Compression::fast());
        let mut fits = true;
        for chunk in body.chunks(64 * 1024) {
            poll()?;
            if encoder.write_all(chunk).is_err() {
                fits = false;
                break;
            }
        }
        if fits
            && let Ok(encoded) = encoder.finish()
            && encoded.bytes.len() < body.len()
        {
            body = encoded.bytes;
            headers.insert(
                http::header::CONTENT_ENCODING,
                HeaderValue::from_static("gzip"),
            );
            if let Some(etag) = headers
                .get(http::header::ETAG)
                .and_then(|value| value.to_str().ok())
                && !etag.starts_with("W/")
            {
                let weak = HeaderValue::from_str(&format!("W/{etag}"))
                    .map_err(|_| ServerIssue::InvalidResponse)?;
                headers.insert(http::header::ETAG, weak);
            }
            for stale in ["content-md5", "content-digest", "repr-digest"] {
                headers.remove(stale);
            }
        }
    }
    // Negotiation affects the representation even on a request that declined gzip.
    if response.compress && !head && !bodyless && transform_allowed && compressible(&headers) {
        let varied = headers.get_all(http::header::VARY).iter().any(|value| {
            value.to_str().is_ok_and(|value| {
                value.split(',').any(|field| {
                    field.trim() == "*" || field.trim().eq_ignore_ascii_case("accept-encoding")
                })
            })
        });
        if !varied {
            headers.append(
                http::header::VARY,
                HeaderValue::from_static("Accept-Encoding"),
            );
        }
    }
    if !bodyless {
        let length = HeaderValue::from_str(&body.len().to_string())
            .map_err(|_| ServerIssue::InvalidResponse)?;
        headers.insert(http::header::CONTENT_LENGTH, length);
    }
    if head {
        body.clear();
    }
    let final_bytes = headers.iter().try_fold(0usize, |total, (name, value)| {
        total
            .checked_add(name.as_str().len())?
            .checked_add(value.as_bytes().len())?
            .checked_add(4)
    });
    if headers.len() > maximum_fields || final_bytes.is_none_or(|n| n > maximum_headers) {
        return Err(ServerIssue::HeadersTooLarge);
    }
    poll()?;
    Ok(Prepared {
        status,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response() -> Response {
        Response {
            status: 200,
            headers: vec![("Content-Type".into(), b"text/plain".to_vec())],
            body: vec![b'a'; 2048],
            compress: true,
        }
    }
    fn prepared(response: Response, head: bool, gzip: bool) -> Result<Prepared, ServerIssue> {
        prepare(response, 4096, 4096, 256, head, gzip, || Ok(()))
    }
    #[test]
    fn target_keeps_encoded_segments_and_ordered_empty_query_values() {
        let (path, query) =
            target(&"/a%2Fb/%252F+/%C3%A9?x=1&x=&=v&word=a+b".parse().unwrap()).unwrap();
        assert_eq!(path, "/a%2Fb/%252F+/%C3%A9");
        assert_eq!(
            query,
            [
                ("x".into(), "1".into()),
                ("x".into(), "".into()),
                ("".into(), "v".into()),
                ("word".into(), "a b".into())
            ]
        );
        assert_eq!(component("%252F+", false).unwrap(), "%2F+");
        for path in ["/%", "/%XZ", "/%ff", "/ok?q=%c3"] {
            assert!(target(&path.parse().unwrap()).is_err());
        }
    }
    #[test]
    fn compression_honors_weights_refusals_and_wildcards() {
        for text in [
            "gzip",
            "br, gzip;q=0.8",
            "*;q=1",
            "gzip;q=0.8, identity;q=0.1",
        ] {
            assert!(
                accepts_gzip(&[("Accept-Encoding".into(), text.as_bytes().to_vec())]),
                "{text}"
            );
        }
        for text in [
            "",
            "gzip;q=0, *;q=1",
            "gzip;q=0.1, identity;q=1",
            "gzip;q=1.1",
            "gzip;q=1, gzip;q=0",
            "gzip;q=0.1234",
        ] {
            assert!(
                !accepts_gzip(&[("accept-encoding".into(), text.as_bytes().to_vec())]),
                "{text}"
            );
        }
    }
    #[test]
    fn gzip_updates_representation_headers_and_keeps_duplicate_cookies() {
        let mut input = response();
        input.headers.extend([
            ("etag".into(), b"\"v1\"".to_vec()),
            ("set-cookie".into(), b"a=1".to_vec()),
            ("set-cookie".into(), b"b=2".to_vec()),
        ]);
        let result = prepared(input, false, true).unwrap();
        assert_eq!(result.headers[http::header::CONTENT_ENCODING], "gzip");
        assert_eq!(result.headers[http::header::ETAG], "W/\"v1\"");
        assert_eq!(
            result
                .headers
                .get_all(http::header::SET_COOKIE)
                .iter()
                .count(),
            2
        );
        assert!(result.body.len() < 2048);
        let mut decoded = String::new();
        std::io::Read::read_to_string(
            &mut flate2::read::GzDecoder::new(result.body.as_slice()),
            &mut decoded,
        )
        .unwrap();
        assert_eq!(decoded, "a".repeat(2048));
    }
    #[test]
    fn no_transform_ranges_opt_out_and_head_suppress_compression() {
        for (name, value) in [
            ("cache-control", "private, no-transform"),
            ("content-range", "bytes 0-2047/4096"),
            ("content-encoding", "identity"),
        ] {
            let mut input = response();
            input.headers.push((name.into(), value.as_bytes().to_vec()));
            assert_eq!(prepared(input, false, true).unwrap().body.len(), 2048);
        }
        let mut input = response();
        input.compress = false;
        assert_eq!(prepared(input, false, true).unwrap().body.len(), 2048);
        let head = prepared(response(), true, true).unwrap();
        assert!(head.body.is_empty());
        assert_eq!(head.headers[http::header::CONTENT_LENGTH], "2048");
        assert!(!head.headers.contains_key(http::header::CONTENT_ENCODING));
    }
    #[test]
    fn invalid_responses_are_refused_before_preparation_succeeds() {
        for status in [0, 101, 199, 600] {
            let mut input = response();
            input.status = status;
            assert!(prepared(input, false, true).is_err());
        }
        for status in [204, 304] {
            let mut input = response();
            input.status = status;
            assert!(matches!(
                prepared(input, false, true),
                Err(ServerIssue::BodyNotAllowed)
            ));
        }
        for (name, value) in [
            ("connection", "close"),
            ("content-length", "1"),
            ("x-value", "bad\r\nfield"),
        ] {
            let mut input = response();
            input.headers.push((name.into(), value.as_bytes().to_vec()));
            assert!(prepared(input, false, true).is_err());
        }
        assert!(matches!(
            prepare(response(), 1, 4096, 256, false, true, || Ok(())),
            Err(ServerIssue::ResponseTooLarge)
        ));
        assert!(matches!(
            prepare(response(), 4096, 4096, 256, false, true, || Err(
                ServerIssue::Cancelled
            )),
            Err(ServerIssue::Cancelled)
        ));
    }
}
