//! Literal listener scope and bounded HTTP server capacity (Design 159).
use crate::http_policy::{AddressClass, Cidr, classify, normalized};
use std::{net::SocketAddr, path::PathBuf, time::Duration};

pub enum ServerNarrowing {
    Addresses(Vec<String>),
    Peers(Vec<String>),
    Limit { index: usize, value: u64 },
}

/// Alternatives within a peer scope; derived scopes intersect with their parents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerScope {
    pub classes: Vec<AddressClass>,
    pub cidrs: Vec<Cidr>,
}

impl PeerScope {
    pub fn allows(&self, address: std::net::IpAddr) -> bool {
        let address = normalized(address);
        classify(address).is_some_and(|class| self.classes.contains(&class))
            || self.cidrs.iter().any(|range| range.contains(address))
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty() && self.cidrs.is_empty()
    }
}

/// Host-read files. Their contents never become values in the served application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TlsFiles {
    pub certificate: PathBuf,
    pub key: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerLimits {
    pub workers: usize,
    pub connections: usize,
    pub pending_requests: usize,
    pub request_bytes: usize,
    pub response_bytes: usize,
    pub header_bytes: usize,
    pub in_flight_bytes: usize,
    pub header_fields: usize,
    pub h2_streams: u32,
    pub header_timeout: Duration,
    pub body_timeout: Duration,
    pub request_timeout: Duration,
    pub idle_timeout: Duration,
    pub drain: Duration,
    pub maximum_requests: Option<u64>,
}

impl Default for ServerLimits {
    fn default() -> Self {
        Self {
            workers: std::thread::available_parallelism().map_or(1, usize::from),
            connections: 256,
            pending_requests: 256,
            request_bytes: 1024 * 1024,
            response_bytes: 16 * 1024 * 1024,
            header_bytes: 64 * 1024,
            in_flight_bytes: 64 * 1024 * 1024,
            header_fields: 256,
            h2_streams: 128,
            header_timeout: Duration::from_secs(10),
            body_timeout: Duration::from_secs(30),
            request_timeout: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(60),
            drain: Duration::from_secs(10),
            maximum_requests: None,
        }
    }
}

impl ServerLimits {
    pub const FIELD_NAMES: &'static [&'static str] = &[
        "workers",
        "maximum_connections",
        "maximum_pending_requests",
        "maximum_request_bytes",
        "maximum_response_bytes",
        "maximum_header_bytes",
        "maximum_in_flight_bytes",
        "maximum_header_fields",
        "maximum_h2_streams",
        "header_timeout_seconds",
        "body_timeout_seconds",
        "request_timeout_seconds",
        "idle_timeout_seconds",
        "drain_seconds",
        "maximum_requests",
    ];
    pub(crate) fn set(&mut self, field: &str, value: u64) -> Result<(), ()> {
        if value == 0 {
            return Err(());
        }
        let size = || {
            usize::try_from(value)
                .ok()
                .filter(|n| *n <= isize::MAX as usize)
                .ok_or(())
        };
        match field {
            "workers" => self.workers = size()?,
            "maximum_connections" => self.connections = size()?,
            "maximum_pending_requests" => self.pending_requests = size()?,
            "maximum_request_bytes" => self.request_bytes = size()?,
            "maximum_response_bytes" => self.response_bytes = size()?,
            "maximum_header_bytes" => self.header_bytes = size()?,
            "maximum_in_flight_bytes" => self.in_flight_bytes = size()?,
            "maximum_header_fields" => self.header_fields = size()?,
            "maximum_h2_streams" => self.h2_streams = u32::try_from(value).map_err(|_| ())?,
            "header_timeout_seconds" => self.header_timeout = Duration::from_secs(value),
            "body_timeout_seconds" => self.body_timeout = Duration::from_secs(value),
            "request_timeout_seconds" => self.request_timeout = Duration::from_secs(value),
            "idle_timeout_seconds" => self.idle_timeout = Duration::from_secs(value),
            "drain_seconds" => self.drain = Duration::from_secs(value),
            "maximum_requests" => self.maximum_requests = Some(value),
            _ => return Err(()),
        }
        self.invalid_field().map_or(Ok(()), |_| Err(()))
    }
    pub(crate) fn values(&self) -> [Option<u64>; 15] {
        [
            Some(self.workers as u64),
            Some(self.connections as u64),
            Some(self.pending_requests as u64),
            Some(self.request_bytes as u64),
            Some(self.response_bytes as u64),
            Some(self.header_bytes as u64),
            Some(self.in_flight_bytes as u64),
            Some(self.header_fields as u64),
            Some(u64::from(self.h2_streams)),
            Some(self.header_timeout.as_secs()),
            Some(self.body_timeout.as_secs()),
            Some(self.request_timeout.as_secs()),
            Some(self.idle_timeout.as_secs()),
            Some(self.drain.as_secs()),
            self.maximum_requests,
        ]
    }
    /// The field whose supplied value is zero or cannot fit a host timer/allocation.
    pub fn invalid_field(&self) -> Option<&'static str> {
        for (name, value) in [
            ("workers", self.workers),
            ("maximum_connections", self.connections),
            ("maximum_pending_requests", self.pending_requests),
            ("maximum_request_bytes", self.request_bytes),
            ("maximum_response_bytes", self.response_bytes),
            ("maximum_header_bytes", self.header_bytes),
            ("maximum_in_flight_bytes", self.in_flight_bytes),
            ("maximum_header_fields", self.header_fields),
            ("maximum_h2_streams", self.h2_streams as usize),
        ] {
            if value == 0 || value > isize::MAX as usize {
                return Some(name);
            }
        }
        for (name, duration) in [
            ("header_timeout_seconds", self.header_timeout),
            ("body_timeout_seconds", self.body_timeout),
            ("request_timeout_seconds", self.request_timeout),
            ("idle_timeout_seconds", self.idle_timeout),
            ("drain_seconds", self.drain),
        ] {
            if duration.is_zero() || std::time::Instant::now().checked_add(duration).is_none() {
                return Some(name);
            }
        }
        (self.maximum_requests == Some(0)).then_some("maximum_requests")
    }

    /// A child may only reduce a bound, including the total admitted request count.
    pub fn within(&self, parent: &Self) -> bool {
        self.invalid_field().is_none()
            && self.workers <= parent.workers
            && self.connections <= parent.connections
            && self.pending_requests <= parent.pending_requests
            && self.request_bytes <= parent.request_bytes
            && self.response_bytes <= parent.response_bytes
            && self.header_bytes <= parent.header_bytes
            && self.in_flight_bytes <= parent.in_flight_bytes
            && self.header_fields <= parent.header_fields
            && self.h2_streams <= parent.h2_streams
            && self.header_timeout <= parent.header_timeout
            && self.body_timeout <= parent.body_timeout
            && self.request_timeout <= parent.request_timeout
            && self.idle_timeout <= parent.idle_timeout
            && self.drain <= parent.drain
            && match (self.maximum_requests, parent.maximum_requests) {
                (_, None) => true,
                (Some(child), Some(parent)) => child <= parent,
                (None, Some(_)) => false,
            }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpServerPolicy {
    pub listen: Vec<SocketAddr>,
    /// Every scope must allow a peer. The first is the launch policy; later ones are narrowings.
    pub peers: Vec<PeerScope>,
    pub tls: Option<TlsFiles>,
    pub limits: ServerLimits,
    pub compress: bool,
}

impl HttpServerPolicy {
    pub fn loopback(address: SocketAddr) -> Option<Self> {
        normalized(address.ip()).is_loopback().then(|| Self {
            listen: vec![address],
            peers: vec![PeerScope {
                classes: vec![AddressClass::Loopback],
                cidrs: Vec::new(),
            }],
            tls: None,
            limits: ServerLimits::default(),
            compress: true,
        })
    }

    pub fn allows_peer(&self, peer: std::net::IpAddr) -> bool {
        !self.peers.is_empty() && self.peers.iter().all(|scope| scope.allows(peer))
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.listen.is_empty()
            || self.listen.iter().enumerate().any(|(index, address)| {
                self.listen[..index].contains(address) || address.ip().is_multicast()
            })
        {
            return Err("listen");
        }
        if self.peers.is_empty() || self.peers.iter().any(PeerScope::is_empty) {
            return Err("peers");
        }
        if let Some(field) = self.limits.invalid_field() {
            return Err(field);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorthand_is_loopback_only_and_does_not_allow_private_peers() {
        for address in ["127.0.0.1:0", "[::1]:8080", "[::ffff:127.0.0.1]:0"] {
            let policy = HttpServerPolicy::loopback(address.parse().unwrap()).unwrap();
            assert!(policy.validate().is_ok());
            assert!(policy.allows_peer("127.0.0.2".parse().unwrap()));
            assert!(!policy.allows_peer("192.168.1.2".parse().unwrap()));
        }
        for address in ["0.0.0.0:80", "[::]:80", "192.168.1.2:80", "8.8.8.8:80"] {
            assert!(HttpServerPolicy::loopback(address.parse().unwrap()).is_none());
        }
    }

    #[test]
    fn narrowing_intersects_peer_scopes_without_admitting_an_address_between_them() {
        let mut policy = HttpServerPolicy::loopback("127.0.0.1:0".parse().unwrap()).unwrap();
        policy.peers.push(PeerScope {
            classes: vec![AddressClass::Private],
            cidrs: vec![Cidr::parse("127.0.0.2/32").unwrap()],
        });
        assert!(policy.allows_peer("127.0.0.2".parse().unwrap()));
        assert!(!policy.allows_peer("127.0.0.1".parse().unwrap()));
        assert!(!policy.allows_peer("192.168.1.2".parse().unwrap()));
        policy.peers.clear();
        assert!(!policy.allows_peer("127.0.0.2".parse().unwrap()));
    }

    #[test]
    fn limits_refuse_zero_overflow_and_widening() {
        let parent = ServerLimits::default();
        assert_eq!(parent.invalid_field(), None);
        let mut child = parent.clone();
        child.header_bytes = 1;
        child.maximum_requests = Some(3);
        assert!(child.within(&parent));
        assert!(!parent.within(&child));
        child.response_bytes = 0;
        assert_eq!(child.invalid_field(), Some("maximum_response_bytes"));
        child.response_bytes = usize::MAX;
        assert_eq!(child.invalid_field(), Some("maximum_response_bytes"));
        child.response_bytes = 1;
        child.drain = Duration::MAX;
        assert_eq!(child.invalid_field(), Some("drain_seconds"));
    }

    #[test]
    fn activation_requires_explicit_nonempty_scope_and_unique_addresses() {
        let mut policy = HttpServerPolicy::loopback("127.0.0.1:0".parse().unwrap()).unwrap();
        policy.listen.push(policy.listen[0]);
        assert_eq!(policy.validate(), Err("listen"));
        policy.listen.clear();
        assert_eq!(policy.validate(), Err("listen"));
        policy.listen.push("127.0.0.1:0".parse().unwrap());
        policy.peers.clear();
        assert_eq!(policy.validate(), Err("peers"));
    }
}
