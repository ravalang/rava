use super::{Server, ServerIssue, SharedLimits, StopReason, connection};
use crate::{
    Grant, Host, HostError, Kind, Persistence, Request, http_server_policy::HttpServerPolicy,
    narrowing::NarrowingIssue,
};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{Arc, Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

#[derive(Debug, Default)]
struct Activation {
    current: Option<(Grant, Arc<Server>)>,
    /// An ephemeral port is selected once per installed listener identity.
    addresses: BTreeMap<SocketAddr, SocketAddr>,
}
struct ServerGrant {
    policy: HttpServerPolicy,
    tls: Option<Arc<rustls::ServerConfig>>,
    limits: SharedLimits,
    activation: Arc<Mutex<Activation>>,
}
impl std::fmt::Debug for ServerGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerGrant")
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Debug, Default)]
pub(crate) struct HttpServers {
    grants: BTreeMap<usize, Arc<ServerGrant>>,
}
impl HttpServers {
    pub(crate) fn remove(&mut self, index: usize) {
        self.grants.remove(&index);
    }
}

impl Host {
    pub fn narrow_listener(
        &mut self,
        grant: Grant,
        narrowing: crate::http_server_policy::ServerNarrowing,
    ) -> Result<Grant, NarrowingIssue> {
        use crate::{
            http_policy::{AddressClass, Cidr},
            http_server_policy::{PeerScope, ServerLimits, ServerNarrowing},
        };
        self.entry(grant, Kind::HttpServer)
            .map_err(|_| NarrowingIssue::Denied)?;
        let mut policy = self
            .http_servers
            .grants
            .get(&grant.index)
            .ok_or(NarrowingIssue::Denied)?
            .policy
            .clone();
        match narrowing {
            ServerNarrowing::Addresses(addresses) => {
                policy.listen = addresses
                    .into_iter()
                    .map(|a| a.parse().map_err(|_| NarrowingIssue::Denied))
                    .collect::<Result<_, _>>()?;
            }
            ServerNarrowing::Peers(peers) => {
                let mut scope = PeerScope {
                    classes: Vec::new(),
                    cidrs: Vec::new(),
                };
                for peer in peers {
                    if let Some(class) = AddressClass::parse(&peer) {
                        scope.classes.push(class);
                    } else if let Some(cidr) = Cidr::parse(&peer) {
                        scope.cidrs.push(cidr);
                    } else {
                        return Err(NarrowingIssue::Denied);
                    }
                }
                policy.peers = vec![scope];
            }
            ServerNarrowing::Limit { index, value } => {
                policy
                    .limits
                    .set(
                        ServerLimits::FIELD_NAMES
                            .get(index)
                            .ok_or(NarrowingIssue::Denied)?,
                        value,
                    )
                    .map_err(|_| NarrowingIssue::Denied)?;
                // narrow_http_server appends parent peer intersections itself.
                policy.peers = vec![policy.peers[0].clone()];
            }
        }
        self.narrow_http_server(grant, policy)
    }

    pub fn http_server_grant(
        &mut self,
        name: &str,
        policy: HttpServerPolicy,
    ) -> Result<Grant, HostError> {
        policy.validate().map_err(|field| {
            HostError::request(
                name,
                field,
                "Supply explicit listener addresses, peer scope and positive representable limits.",
            )
        })?;
        let tls = connection::tls_config(&policy).map_err(|_|HostError::request(name,"tls","Supply readable PEM certificate and matching private key files, each at most 1 MiB."))?;
        let limits = SharedLimits::new(&policy);
        let grant = self.grant(Request {
            file_policy: None,
            provider: None,
            name: name.to_owned(),
            kind: Kind::HttpServer,
            root: None,
            maximum: 1,
            persistence: Persistence::Accepted,
        })?;
        if let Some(existing) = self.http_servers.grants.get(&grant.index) {
            if existing.policy != policy {
                return Err(HostError::request(
                    name,
                    "policy",
                    "An installed listener name retains its selected policy and totals.",
                ));
            }
            return Ok(grant);
        }
        self.http_servers.grants.insert(
            grant.index,
            Arc::new(ServerGrant {
                policy,
                tls,
                limits,
                activation: Arc::default(),
            }),
        );
        Ok(grant)
    }

    pub fn narrow_http_server(
        &mut self,
        grant: Grant,
        policy: HttpServerPolicy,
    ) -> Result<Grant, NarrowingIssue> {
        self.entry(grant, Kind::HttpServer)
            .map_err(|_| NarrowingIssue::Denied)?;
        let parent = self
            .http_servers
            .grants
            .get(&grant.index)
            .cloned()
            .ok_or(NarrowingIssue::Denied)?;
        if policy.validate().is_err()
            || !policy.limits.within(&parent.policy.limits)
            || policy
                .listen
                .iter()
                .any(|address| !parent.policy.listen.contains(address))
            || policy.tls != parent.policy.tls
            || policy.compress && !parent.policy.compress
        {
            return Err(NarrowingIssue::Denied);
        }
        let limits = parent
            .limits
            .narrowed(&policy)
            .ok_or(NarrowingIssue::Denied)?;
        let mut policy = policy;
        let mut peers = parent.policy.peers.clone();
        peers.append(&mut policy.peers);
        policy.peers = peers;
        let narrowed = self.narrowed(grant, Kind::HttpServer, |_| {})?;
        self.http_servers.grants.insert(
            narrowed.index,
            Arc::new(ServerGrant {
                policy,
                tls: parent.tls.clone(),
                limits,
                activation: parent.activation.clone(),
            }),
        );
        Ok(narrowed)
    }

    /// Activate the selected scope atomically. `restart` is the explicit ordinary-serve
    /// operation; a manual accept on a stopped listener continues to report Stopped.
    pub fn http_server(&self, grant: Grant, restart: bool) -> Result<Arc<Server>, ServerIssue> {
        let entry = self
            .entry(grant, Kind::HttpServer)
            .map_err(|_| ServerIssue::Denied)?;
        let state = self
            .http_servers
            .grants
            .get(&grant.index)
            .ok_or(ServerIssue::Denied)?;
        let mut activation = state
            .activation
            .lock()
            .map_err(|_| ServerIssue::Unavailable)?;
        if let Some((selected, server)) = &activation.current {
            if *selected == grant && (!restart || !server.shared.stop.is_cancelled()) {
                return Ok(server.clone());
            }
            if !server.is_drained() {
                return Err(ServerIssue::Busy);
            }
        }
        let mut policy = state.policy.clone();
        for address in &mut policy.listen {
            if let Some(actual) = activation.addresses.get(address) {
                *address = *actual;
            }
        }
        let server = Arc::new(Server::bind_with(
            policy,
            state.tls.clone(),
            state.limits.clone(),
        )?);
        for (selected, actual) in state.policy.listen.iter().zip(server.addresses()) {
            activation.addresses.insert(*selected, *actual);
        }
        let lineage = entry.lineage.clone();
        let lifetime = entry.deadline.map(|deadline| {
            self.monotonic()
                .and_then(|now| {
                    Instant::now().checked_add(Duration::from_nanos(deadline.saturating_sub(now)))
                })
                .unwrap_or_else(Instant::now)
        });
        let shared = server.shared.clone();
        server._executor.spawn(async move {
            loop {
                if lineage.iter().any(|live| !live.load(Ordering::Acquire))
                    || lifetime.is_some_and(|deadline| Instant::now() >= deadline)
                {
                    shared.stop(StopReason::Revoked);
                    return;
                }
                tokio::select! {
                    _ = shared.force.cancelled() => return,
                    _ = tokio::time::sleep(Duration::from_millis(20)) => (),
                }
            }
        });
        activation.current = Some((grant, server.clone()));
        Ok(server)
    }

    pub fn stop_http_server(&self, grant: Grant, reason: StopReason) -> Result<(), ServerIssue> {
        self.entry(grant, Kind::HttpServer)
            .map_err(|_| ServerIssue::Denied)?;
        let selected = self
            .http_servers
            .grants
            .get(&grant.index)
            .ok_or(ServerIssue::Denied)?;
        let activation = selected
            .activation
            .lock()
            .map_err(|_| ServerIssue::Unavailable)?;
        if let Some((owner, server)) = &activation.current {
            // A derived grant cannot stop a broader or sibling dispatcher.
            let current = self
                .http_servers
                .grants
                .get(&owner.index)
                .ok_or(ServerIssue::Denied)?;
            let caller_entry = &self.entries[grant.index];
            let owner_entry = &self.entries[owner.index];
            if !owner_entry
                .lineage
                .iter()
                .any(|active| Arc::ptr_eq(active, &caller_entry.active))
                || !Arc::ptr_eq(&selected.activation, &current.activation)
            {
                return Err(ServerIssue::Denied);
            }
            server.stop(reason);
        }
        Ok(())
    }
}
