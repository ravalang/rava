//! The `http-client` grant of a launch policy: which origins, schemes, ports, methods, paths and
//! addresses a program may reach, with which trust and credentials, and within which totals.
//! Within one field, listed values are alternatives; different fields intersect.
use std::net::IpAddr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scheme {
    Https,
    Http,
}
impl Scheme {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "https" => Some(Self::Https),
            "http" => Some(Self::Http),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Https => "https",
            Self::Http => "http",
        }
    }
    pub fn default_port(self) -> u16 {
        match self {
            Self::Https => 443,
            Self::Http => 80,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
}
impl Method {
    pub const ALL: [Method; 7] = [
        Self::Get,
        Self::Head,
        Self::Post,
        Self::Put,
        Self::Patch,
        Self::Delete,
        Self::Options,
    ];
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|method| method.name() == text)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Options => "OPTIONS",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HttpActions {
    /// Send the request line and headers.
    pub request: bool,
    pub send_body: bool,
    pub receive_body: bool,
}

/// Disjoint classes from the pinned table `address-classes-v1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AddressClass {
    Public,
    Private,
    Loopback,
    LinkLocal,
    Shared,
}
impl AddressClass {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "public" => Some(Self::Public),
            "private" => Some(Self::Private),
            "loopback" => Some(Self::Loopback),
            "link-local" => Some(Self::LinkLocal),
            "shared" => Some(Self::Shared),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
            Self::Loopback => "loopback",
            Self::LinkLocal => "link-local",
            Self::Shared => "shared",
        }
    }
}

/// An IPv4 or IPv6 range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cidr {
    pub address: IpAddr,
    pub prefix: u8,
}
impl Cidr {
    pub fn parse(text: &str) -> Option<Self> {
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, prefix.parse::<u8>().ok()?),
            None => (text, if text.contains(':') { 128 } else { 32 }),
        };
        let address: IpAddr = address.parse().ok()?;
        let width = if address.is_ipv4() { 32 } else { 128 };
        (prefix <= width).then_some(Self { address, prefix })
    }
    pub fn contains(&self, candidate: IpAddr) -> bool {
        match (self.address, normalized(candidate)) {
            (IpAddr::V4(range), IpAddr::V4(address)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(range) & mask == u32::from(address) & mask
            }
            (IpAddr::V6(range), IpAddr::V6(address)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(range) & mask == u128::from(address) & mask
            }
            _ => false,
        }
    }
}

/// An IPv4-mapped IPv6 address is classified as the IPv4 address it carries.
pub fn normalized(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(address, IpAddr::V4),
        v4 => v4,
    }
}

/// An origin: scheme, lowercase host and port, with no path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Origin {
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
}
impl Origin {
    /// `https://api.example.com` or `http://192.168.1.20:8080`; a path, a query, a fragment or
    /// user information is refused.
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let (scheme, rest) = text
            .split_once("://")
            .ok_or("an origin such as https://example.com")?;
        let scheme = Scheme::parse(scheme).ok_or("an https or http origin")?;
        if rest.contains(['/', '?', '#']) {
            return Err("an origin without a path, query or fragment");
        }
        if rest.contains('@') {
            return Err("an origin without user information");
        }
        let (host, port) = if let Some(bracketed) = rest.strip_prefix('[') {
            let (inner, after) = bracketed.split_once(']').ok_or("a closed IPv6 bracket")?;
            let port = match after.strip_prefix(':') {
                Some(port) => port.parse::<u16>().map_err(|_| "a port from 0 to 65535")?,
                None if after.is_empty() => scheme.default_port(),
                None => return Err("a port after the IPv6 address"),
            };
            (format!("[{inner}]"), port)
        } else if let Some((host, port)) = rest.rsplit_once(':') {
            let port = port.parse::<u16>().map_err(|_| "a port from 0 to 65535")?;
            (host.to_owned(), port)
        } else {
            (rest.to_owned(), scheme.default_port())
        };
        if host.is_empty() {
            return Err("an origin with a host");
        }
        Ok(Self {
            scheme,
            host: host.to_ascii_lowercase(),
            port,
        })
    }
    pub fn text(&self) -> String {
        if self.port == self.scheme.default_port() {
            format!("{}://{}", self.scheme.name(), self.host)
        } else {
            format!("{}://{}:{}", self.scheme.name(), self.host, self.port)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origins {
    Any,
    Listed(Vec<Origin>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TlsTrust {
    /// The WebPKI roots the transport pins.
    Public,
    /// A PEM file of CA certificates, read once at launch; it replaces the public roots.
    Certificates(std::path::PathBuf),
}

/// A header the host adds to requests whose origin, method and path all match. The program
/// never sees the value and cannot set that header for that origin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub origin: Origin,
    pub methods: Option<Vec<Method>>,
    pub paths: Option<Vec<String>>,
    pub header: String,
    pub prefix: String,
    pub credential_env: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpLimits {
    pub upload_total: Option<u64>,
    pub download_total: Option<u64>,
    pub buffered_response: Option<u64>,
    pub active: Option<u64>,
    pub pending: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpPolicy {
    pub origins: Origins,
    pub schemes: Vec<Scheme>,
    pub ports: Option<Vec<u16>>,
    pub methods: Vec<Method>,
    pub actions: HttpActions,
    pub paths: Option<Vec<String>>,
    pub address_classes: Vec<AddressClass>,
    pub address_cidrs: Vec<Cidr>,
    pub tls_trust: TlsTrust,
    pub credentials: Vec<Credential>,
    pub limits: HttpLimits,
    pub transport: HttpTransport,
}

/// Transport bounds apply to every exchange, including streaming bodies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpTransport {
    pub decompress: bool,
    pub encoded_response_bytes: u64,
    pub connections: usize,
    pub pool_origins: usize,
    pub idle_connections: usize,
    pub idle_seconds: u64,
    pub proxy: Option<HttpProxy>,
}
impl Default for HttpTransport {
    fn default() -> Self {
        Self {
            decompress: true,
            encoded_response_bytes: 64 * 1024 * 1024,
            connections: 64,
            pool_origins: 16,
            idle_connections: 4,
            idle_seconds: 60,
            proxy: None,
        }
    }
}
impl HttpTransport {
    pub fn valid(&self) -> bool {
        self.encoded_response_bytes > 0
            && self.connections > 0
            && self.pool_origins > 0
            && self.idle_connections <= self.connections
            && self.idle_seconds > 0
            && self.connections <= tokio::sync::Semaphore::MAX_PERMITS
            && self.pool_origins <= self.connections
            && std::time::Instant::now()
                .checked_add(std::time::Duration::from_secs(self.idle_seconds))
                .is_some()
            && self.proxy.as_ref().is_none_or(|p| {
                p.origin.scheme == Scheme::Http
                    && (!p.address_classes.is_empty() || !p.address_cidrs.is_empty())
            })
    }
}
/// Proxy authority selects only the intermediary. Target scope remains separate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpProxy {
    pub origin: Origin,
    pub address_classes: Vec<AddressClass>,
    pub address_cidrs: Vec<Cidr>,
    pub credential_env: Option<String>,
}
impl HttpProxy {
    pub fn allows_address(&self, address: IpAddr) -> bool {
        (self.address_classes.is_empty()
            || classify(normalized(address))
                .is_some_and(|class| self.address_classes.contains(&class)))
            && (self.address_cidrs.is_empty()
                || self.address_cidrs.iter().any(|cidr| cidr.contains(address)))
    }
}

/// The live bounds of `local-v1` when a policy sets none.
pub const PROFILE_ACTIVE_REQUESTS: u64 = 8;
pub const PROFILE_PENDING_REQUESTS: u64 = 32;
pub const PROFILE_BUFFERED_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;

impl HttpPolicy {
    /// The policy `--site LABEL=ORIGIN` gives: that origin with its own scheme and port, every
    /// method and action, public addresses and the public roots, no credentials and no totals.
    pub fn site(origin: Origin) -> Self {
        Self {
            schemes: vec![origin.scheme],
            ports: Some(vec![origin.port]),
            origins: Origins::Listed(vec![origin]),
            methods: Method::ALL.to_vec(),
            actions: HttpActions {
                request: true,
                send_body: true,
                receive_body: true,
            },
            paths: None,
            address_classes: vec![AddressClass::Public],
            address_cidrs: vec![],
            tls_trust: TlsTrust::Public,
            credentials: vec![],
            limits: HttpLimits::default(),
            transport: HttpTransport::default(),
        }
    }

    /// Whether a request line may be sent, before any network work: scheme, origin, port,
    /// method and path. Addresses are checked after resolution.
    pub fn allows(&self, origin: &Origin, method: Method, path: &str) -> Result<(), HttpRefusal> {
        if !self.schemes.contains(&origin.scheme) {
            return Err(HttpRefusal::SchemeNotGranted);
        }
        match &self.origins {
            Origins::Listed(origins) if !origins.contains(origin) => {
                return Err(HttpRefusal::OriginNotGranted);
            }
            _ => {}
        }
        if let Some(ports) = &self.ports
            && !ports.contains(&origin.port)
        {
            return Err(HttpRefusal::PortNotGranted);
        }
        if !self.methods.contains(&method) {
            return Err(HttpRefusal::MethodNotGranted);
        }
        if let Some(prefixes) = &self.paths
            && !prefixes.iter().any(|prefix| path_within(path, prefix))
        {
            return Err(HttpRefusal::PathNotGranted);
        }
        Ok(())
    }

    /// Whether a resolved peer address is allowed: in an allowed class, or in an allowed
    /// range, when both are given in both.
    pub fn allows_address(&self, address: IpAddr) -> bool {
        let address = normalized(address);
        let by_class = self.address_classes.is_empty()
            || classify(address).is_some_and(|class| self.address_classes.contains(&class));
        let by_range = self.address_cidrs.is_empty()
            || self
                .address_cidrs
                .iter()
                .any(|range| range.contains(address));
        by_class && by_range
    }

    /// The credential the host adds to a request, when one matches.
    pub fn credential(&self, origin: &Origin, method: Method, path: &str) -> Option<&Credential> {
        self.credentials.iter().find(|credential| {
            credential.origin == *origin
                && credential
                    .methods
                    .as_ref()
                    .is_none_or(|methods| methods.contains(&method))
                && credential
                    .paths
                    .as_ref()
                    .is_none_or(|paths| paths.iter().any(|prefix| path_within(path, prefix)))
        })
    }
}

/// Why a request was refused before it reached the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpRefusal {
    SchemeNotGranted,
    OriginNotGranted,
    PortNotGranted,
    MethodNotGranted,
    PathNotGranted,
    ActionNotGranted,
    ProtectedDestination,
    CredentialInUrl,
    ReservedHeader,
    AddressRefused,
}

/// A path prefix matches whole segments after normalization: `/v1/` allows `/v1/items` but
/// `/v1` does not allow `/v10`.
pub fn path_within(path: &str, prefix: &str) -> bool {
    let path = normalize_path(path);
    let prefix = normalize_path(prefix);
    if prefix == "/" {
        return true;
    }
    let prefix = prefix.trim_end_matches('/');
    path == prefix || path.starts_with(&format!("{prefix}/"))
}

/// Dot segments removed and repeated slashes joined; the result starts with `/`.
pub fn normalize_path(path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    let mut normalized = format!("/{}", segments.join("/"));
    if path.ends_with('/') && normalized != "/" {
        normalized.push('/');
    }
    normalized
}

/// The class of an address in `address-classes-v1`. Unspecified, multicast, broadcast and
/// documentation addresses are never peers and have no class.
pub fn classify(address: IpAddr) -> Option<AddressClass> {
    match normalized(address) {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            if v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
            {
                None
            } else if v4.is_loopback() {
                Some(AddressClass::Loopback)
            } else if v4.is_link_local() {
                Some(AddressClass::LinkLocal)
            } else if v4.is_private() {
                Some(AddressClass::Private)
            } else if octets[0] == 100 && (64..=127).contains(&octets[1]) {
                Some(AddressClass::Shared)
            } else {
                Some(AddressClass::Public)
            }
        }
        IpAddr::V6(v6) => {
            let segments = v6.segments();
            if v6.is_unspecified()
                || v6.is_multicast()
                || segments[0] == 0x2001 && segments[1] == 0x0db8
            {
                None
            } else if v6.is_loopback() {
                Some(AddressClass::Loopback)
            } else if segments[0] & 0xffc0 == 0xfe80 {
                Some(AddressClass::LinkLocal)
            } else if segments[0] & 0xfe00 == 0xfc00 {
                Some(AddressClass::Private)
            } else {
                Some(AddressClass::Public)
            }
        }
    }
}

/// The destinations no grant of a launch may reach: the host's pinned table (`protected-v1`)
/// and the launch policy's own `protected_destinations`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Protected {
    pub ranges: Vec<Cidr>,
    pub names: Vec<String>,
}
impl Protected {
    /// Whether a host name is protected, before any lookup.
    pub fn name(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        PROTECTED_NAMES.contains(&host.as_str()) || self.names.contains(&host)
    }
    /// Whether a resolved address is protected.
    pub fn address(&self, address: IpAddr) -> bool {
        let address = normalized(address);
        PROTECTED_ADDRESSES
            .iter()
            .filter_map(|text| text.parse::<IpAddr>().ok())
            .any(|pinned| pinned == address)
            || self.ranges.iter().any(|range| range.contains(address))
    }
}

/// Destinations refused under every grant of every launch (`protected-v1`): the addresses and
/// names that hand out cloud instance and container credentials (AWS instance, ECS and EKS Pod
/// Identity; Azure WireServer; Google; Alibaba; Oracle). A launch policy may add its own; it
/// can remove none.
pub const PROTECTED_ADDRESSES: [&str; 8] = [
    "169.254.169.254",
    "fd00:ec2::254",
    "169.254.170.2",
    "169.254.170.23",
    "fd00:ec2::23",
    "168.63.129.16",
    "100.100.100.200",
    "192.0.0.192",
];
pub const PROTECTED_NAMES: [&str; 1] = ["metadata.google.internal"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_carry_their_default_ports_and_refuse_paths_and_user_information() {
        let origin = Origin::parse("https://API.Example.com").unwrap();
        assert_eq!(origin.port, 443);
        assert_eq!(origin.host, "api.example.com");
        assert_eq!(Origin::parse("http://10.0.0.2:8080").unwrap().port, 8080);
        assert!(Origin::parse("https://example.com/path").is_err());
        assert!(Origin::parse("https://user@example.com").is_err());
    }

    #[test]
    fn paths_match_whole_segments_after_normalization() {
        assert!(path_within("/v1/items", "/v1/"));
        assert!(path_within("/v1", "/v1"));
        assert!(!path_within("/v10", "/v1"));
        assert!(!path_within("/v1/../admin", "/v1/"));
    }

    #[test]
    fn addresses_are_classified_by_the_pinned_table() {
        let class = |text: &str| classify(text.parse().unwrap());
        assert_eq!(class("8.8.8.8"), Some(AddressClass::Public));
        assert_eq!(class("192.168.1.2"), Some(AddressClass::Private));
        assert_eq!(class("127.0.0.1"), Some(AddressClass::Loopback));
        assert_eq!(class("169.254.1.1"), Some(AddressClass::LinkLocal));
        assert_eq!(class("100.64.0.1"), Some(AddressClass::Shared));
        assert_eq!(class("::ffff:192.168.1.2"), Some(AddressClass::Private));
        assert_eq!(class("224.0.0.1"), None);
    }

    #[test]
    fn a_site_grant_allows_its_origin_and_nothing_else() {
        let site = HttpPolicy::site(Origin::parse("https://api.example.com").unwrap());
        let ok = Origin::parse("https://api.example.com").unwrap();
        let other = Origin::parse("https://example.com").unwrap();
        assert!(site.allows(&ok, Method::Post, "/anything").is_ok());
        assert_eq!(
            site.allows(&other, Method::Get, "/"),
            Err(HttpRefusal::OriginNotGranted)
        );
        assert!(site.allows_address("93.184.216.34".parse().unwrap()));
        assert!(!site.allows_address("10.0.0.1".parse().unwrap()));
    }
}
