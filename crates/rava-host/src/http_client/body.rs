//! Incremental decoding with independent wire-input, output and scratch bounds.
use super::*;
use futures_core::Stream;
use http_body::Body;
use std::{
    any::Any,
    fmt, io,
    pin::Pin,
    sync::atomic::AtomicU64,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncReadExt};

#[derive(Debug)]
struct BodyIssue(HttpIssue);
impl fmt::Display for BodyIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}
impl std::error::Error for BodyIssue {}
fn error(issue: HttpIssue) -> io::Error {
    io::Error::other(BodyIssue(issue))
}

struct Frames {
    incoming: hyper::body::Incoming,
    count: u64,
    maximum: u64,
    observed: Arc<AtomicU64>,
}
impl Stream for Frames {
    type Item = io::Result<bytes::Bytes>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        // Yield between control/empty frames; a hostile peer cannot monopolize the executor.
        for _ in 0..32 {
            let frame = match std::task::ready!(Pin::new(&mut self.incoming).poll_frame(cx)) {
                None => return Poll::Ready(None),
                Some(Err(_)) => return Poll::Ready(Some(Err(error(HttpIssue::InvalidResponse)))),
                Some(Ok(frame)) => frame,
            };
            self.count = self.count.saturating_add(1);
            if self.count > self.maximum.saturating_add(1024) {
                return Poll::Ready(Some(Err(error(HttpIssue::ResponseTooLarge))));
            }
            match frame.into_data() {
                Ok(data) => {
                    let previous = self
                        .observed
                        .fetch_add(data.len() as u64, Ordering::Relaxed);
                    if previous.saturating_add(data.len() as u64) > self.maximum {
                        return Poll::Ready(Some(Err(error(HttpIssue::ResponseTooLarge))));
                    }
                    if !data.is_empty() {
                        return Poll::Ready(Some(Ok(data)));
                    }
                }
                Err(frame) => {
                    if let Ok(trailers) = frame.into_trailers() {
                        let bytes = trailers
                            .iter()
                            .map(|(n, v)| n.as_str().len() + v.len() + 4)
                            .sum::<usize>();
                        if bytes > MAXIMUM_HEADER_BYTES || trailers.len() > MAXIMUM_HEADER_FIELDS {
                            return Poll::Ready(Some(Err(error(HttpIssue::HeadersTooLarge))));
                        }
                    }
                }
            }
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

/// Original framing metadata remains available when a representation is decoded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WireMetadata {
    pub content_encoding: Vec<Vec<u8>>,
    pub content_length: Option<u64>,
    pub encoded_bytes: u64,
    pub decoded: bool,
}
pub(super) struct Response {
    status: http::StatusCode,
    headers: http::HeaderMap,
    body: Pin<Box<dyn AsyncRead + Send>>,
    metadata: WireMetadata,
    observed: Arc<AtomicU64>,
    _lease: Arc<dyn Any + Send + Sync>,
}
impl Response {
    pub(super) fn new<L: Any + Send + Sync>(
        response: http::Response<hyper::body::Incoming>,
        decompress: bool,
        maximum: u64,
        lease: Arc<L>,
    ) -> Result<Self, HttpIssue> {
        let (mut parts, incoming) = response.into_parts();
        let encoding = parts
            .headers
            .get_all(http::header::CONTENT_ENCODING)
            .iter()
            .map(|v| v.as_bytes().to_vec())
            .collect::<Vec<_>>();
        let content_length = parts
            .headers
            .get(http::header::CONTENT_LENGTH)
            .and_then(|h| h.to_str().ok())
            .and_then(|v| v.parse().ok());
        let observed = Arc::new(AtomicU64::new(0));
        let frames = Frames {
            incoming,
            count: 0,
            maximum,
            observed: observed.clone(),
        };
        let reader = tokio_util::io::StreamReader::new(frames);
        let value = if encoding.len() == 1 {
            std::str::from_utf8(&encoding[0]).ok().map(str::trim)
        } else {
            None
        };
        let decode =
            decompress && !encoding.is_empty() && !matches!(parts.status.as_u16(), 204 | 304);
        let body: Pin<Box<dyn AsyncRead + Send>> = if decode {
            match value {
                Some(value) if value.eq_ignore_ascii_case("gzip") => {
                    let mut decoder = async_compression::tokio::bufread::GzipDecoder::new(reader);
                    decoder.multiple_members(true);
                    Box::pin(decoder)
                }
                Some(value) if value.eq_ignore_ascii_case("deflate") => {
                    Box::pin(async_compression::tokio::bufread::ZlibDecoder::new(reader))
                }
                Some(value) if value.eq_ignore_ascii_case("identity") => Box::pin(reader),
                _ => return Err(HttpIssue::UnsupportedEncoding),
            }
        } else {
            Box::pin(reader)
        };
        if decode {
            parts.headers.remove(http::header::CONTENT_ENCODING);
            parts.headers.remove(http::header::CONTENT_LENGTH);
        }
        Ok(Self {
            status: parts.status,
            headers: parts.headers,
            body,
            metadata: WireMetadata {
                content_encoding: encoding,
                content_length,
                encoded_bytes: 0,
                decoded: decode,
            },
            observed,
            _lease: lease,
        })
    }
    pub fn headers(&self) -> &http::HeaderMap {
        &self.headers
    }
    pub fn status(&self) -> http::StatusCode {
        self.status
    }
    pub fn metadata(&self) -> WireMetadata {
        let mut m = self.metadata.clone();
        m.encoded_bytes = self.observed.load(Ordering::Relaxed);
        m
    }
    pub async fn chunk(&mut self) -> Result<Option<bytes::Bytes>, HttpIssue> {
        let mut bytes = vec![0; 32 * 1024];
        let count = tokio::time::timeout(IDLE_TIMEOUT, self.body.read(&mut bytes))
            .await
            .map_err(|_| HttpIssue::DeadlineExceeded)?
            .map_err(|e| {
                e.get_ref()
                    .and_then(|e| e.downcast_ref::<BodyIssue>())
                    .map_or(HttpIssue::InvalidResponse, |e| e.0)
            })?;
        bytes.truncate(count);
        Ok((count > 0).then(|| bytes.into()))
    }
}
