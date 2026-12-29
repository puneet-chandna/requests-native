use std::collections::HashMap;
#[cfg(test)]
use std::collections::VecDeque;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

use http::uri::{Authority, Scheme};
use hyper::client::conn::http1::SendRequest;

use super::{ConnectionDriver, OutgoingBody};
use crate::session_runtime::{
    SessionConnectionIdentity, SessionExchangeIdentity, SessionLeaseIdentity, SessionRuntimeHarness,
};
use crate::{CertificateSource, Identity, Proxy, TlsConfig};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct ProxyKey(String);

impl ProxyKey {
    pub(super) fn from_proxy(proxy: &Proxy) -> Self {
        let dns = match proxy {
            Proxy::Socks5 { remote_dns, .. } => {
                if *remote_dns {
                    "#remote-dns"
                } else {
                    "#local-dns"
                }
            }
            _ => "",
        };
        Self(format!("{}{dns}", proxy.uri()))
    }

    #[cfg(test)]
    pub(super) fn new(value: &str) -> Self {
        Self(value.to_owned())
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) enum TlsPoolKey {
    Plain,
    Platform,
    PemBundle(PathBuf),
    PemDirectory(PathBuf),
    Disabled,
    #[cfg(test)]
    Test(String),
}

impl TlsPoolKey {
    pub(super) fn plain() -> Self {
        Self::Plain
    }

    #[cfg(test)]
    pub(super) fn platform() -> Self {
        Self::Platform
    }

    #[cfg(test)]
    pub(super) fn pem_bundle(path: &std::path::Path) -> Self {
        Self::PemBundle(path.to_path_buf())
    }

    #[cfg(test)]
    pub(super) fn pem_directory(path: &std::path::Path) -> Self {
        Self::PemDirectory(path.to_path_buf())
    }

    #[cfg(test)]
    pub(super) fn disabled() -> Self {
        Self::Disabled
    }

    pub(super) fn from_config(tls: &TlsConfig) -> Self {
        match &tls.roots {
            CertificateSource::Platform => Self::Platform,
            CertificateSource::PemBundle(path) => Self::PemBundle(path.clone()),
            CertificateSource::PemDirectory(path) => Self::PemDirectory(path.clone()),
            CertificateSource::Disabled => Self::Disabled,
        }
    }

    #[cfg(test)]
    pub(super) fn new(value: &str) -> Self {
        match value {
            "plain" => Self::Plain,
            "platform" => Self::Platform,
            "disabled" => Self::Disabled,
            value if value.starts_with("pem-bundle:") => {
                Self::PemBundle(PathBuf::from(&value["pem-bundle:".len()..]))
            }
            value if value.starts_with("pem-directory:") => {
                Self::PemDirectory(PathBuf::from(&value["pem-directory:".len()..]))
            }
            value => Self::Test(value.to_owned()),
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct IdentityKey {
    pub(super) certificate_chain: PathBuf,
    pub(super) private_key: Option<PathBuf>,
}

impl IdentityKey {
    #[cfg(test)]
    pub(super) fn from_paths(
        certificate_chain: &std::path::Path,
        private_key: Option<&std::path::Path>,
    ) -> Self {
        Self {
            certificate_chain: certificate_chain.to_path_buf(),
            private_key: private_key.map(std::path::Path::to_path_buf),
        }
    }

    pub(super) fn from_identity(identity: &Identity) -> Self {
        Self {
            certificate_chain: identity.certificate_chain.clone(),
            private_key: identity.private_key.clone(),
        }
    }

    #[cfg(test)]
    pub(super) fn new(value: &str) -> Self {
        Self {
            certificate_chain: PathBuf::from(value),
            private_key: None,
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct PoolKey {
    pub(super) scheme: Scheme,
    pub(super) authority: Authority,
    pub(super) proxy: Option<ProxyKey>,
    pub(super) tls: TlsPoolKey,
    pub(super) identity: Option<IdentityKey>,
}

impl PoolKey {
    pub(super) fn new(
        scheme: Scheme,
        mut authority: Authority,
        proxy: Option<ProxyKey>,
        tls: TlsPoolKey,
        identity: Option<IdentityKey>,
    ) -> Self {
        if authority.port_u16().is_none() {
            let default_port = if scheme == Scheme::HTTPS { 443 } else { 80 };
            authority = format!("{authority}:{default_port}")
                .parse()
                .expect("existing URI authority plus effective port remains valid");
        }
        Self {
            scheme,
            authority,
            proxy,
            tls,
            identity,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LeaseTerminal {
    Active,
    CleanEof,
    Dirty,
}

pub(super) struct IdleConnection {
    inner: IdleConnectionInner,
    session_identity: Option<SessionConnectionIdentity>,
    /// When this connection was returned to the pool. A freshly connected or
    /// just-used connection has no idle span, so callers can skip a readiness
    /// probe exactly when the connection has no chance to have gone away.
    idle_since: Option<std::time::Instant>,
}

enum IdleConnectionInner {
    Network {
        sender: SendRequest<OutgoingBody>,
        driver: ConnectionDriver,
    },
    #[cfg(test)]
    Controlled(ControlledConnection),
}

#[cfg(test)]
struct ControlledConnection {
    id: usize,
    readable: VecDeque<u8>,
    closes: Arc<AtomicUsize>,
}

#[cfg(test)]
impl Drop for ControlledConnection {
    fn drop(&mut self) {
        self.closes.fetch_add(1, Ordering::SeqCst);
    }
}

impl fmt::Debug for IdleConnection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.inner {
            IdleConnectionInner::Network { .. } => formatter.write_str("IdleConnection::Network"),
            #[cfg(test)]
            IdleConnectionInner::Controlled(connection) => formatter
                .debug_tuple("IdleConnection::Controlled")
                .field(&connection.id)
                .finish(),
        }
    }
}

impl IdleConnection {
    pub(super) fn network(
        sender: SendRequest<OutgoingBody>,
        driver: ConnectionDriver,
        session_identity: Option<SessionConnectionIdentity>,
    ) -> Self {
        Self {
            inner: IdleConnectionInner::Network { sender, driver },
            session_identity,
            idle_since: None,
        }
    }

    pub(super) fn session_identity(&self) -> Option<SessionConnectionIdentity> {
        self.session_identity
    }

    /// Time this connection has been idle in the pool, when it is pooled.
    pub(super) fn idle_for(&self) -> Option<std::time::Duration> {
        self.idle_since.map(|since| since.elapsed())
    }

    pub(super) fn mark_idle(&mut self) {
        self.idle_since = Some(std::time::Instant::now());
    }

    pub(super) fn is_live(&self) -> bool {
        match &self.inner {
            IdleConnectionInner::Network { sender, driver } => {
                !sender.is_closed() && driver.is_reusable()
            }
            #[cfg(test)]
            IdleConnectionInner::Controlled(_) => true,
        }
    }

    pub(super) fn network_parts_mut(
        &mut self,
    ) -> (&mut SendRequest<OutgoingBody>, &mut ConnectionDriver) {
        match &mut self.inner {
            IdleConnectionInner::Network { sender, driver } => (sender, driver),
            #[cfg(test)]
            IdleConnectionInner::Controlled(_) => {
                panic!("controlled connection has no network parts")
            }
        }
    }

    /// Let a connection no task was watching notice what happened while it was
    /// idle. Returns whether it can still be used.
    pub(super) fn settle_idle_exchange(&mut self) -> bool {
        match &mut self.inner {
            IdleConnectionInner::Network { driver, .. } => driver.settle_idle_exchange(),
            #[cfg(test)]
            IdleConnectionInner::Controlled(_) => true,
        }
    }

    pub(super) fn peer_is_open(&self) -> bool {
        match &self.inner {
            IdleConnectionInner::Network { driver, .. } => driver.peer_is_open(),
            #[cfg(test)]
            IdleConnectionInner::Controlled(_) => true,
        }
    }

    #[cfg(test)]
    pub(super) fn controlled(
        id: usize,
        readable: impl IntoIterator<Item = u8>,
        closes: Arc<AtomicUsize>,
    ) -> Self {
        Self {
            inner: IdleConnectionInner::Controlled(ControlledConnection {
                id,
                readable: readable.into_iter().collect(),
                closes,
            }),
            session_identity: None,
            idle_since: None,
        }
    }

    #[cfg(test)]
    pub(super) fn controlled_id(&self) -> usize {
        match &self.inner {
            IdleConnectionInner::Controlled(connection) => connection.id,
            IdleConnectionInner::Network { .. } => panic!("network connection has no test id"),
        }
    }

    #[cfg(test)]
    pub(super) fn read_controlled_byte(&mut self) -> Option<u8> {
        match &mut self.inner {
            IdleConnectionInner::Controlled(connection) => connection.readable.pop_front(),
            IdleConnectionInner::Network { .. } => {
                panic!("network connection has no controlled bytes")
            }
        }
    }
}

#[derive(Debug)]
pub(super) struct PoolGeneration {
    pub(super) number: u64,
    pub(super) idle: Vec<IdleConnection>,
}

#[derive(Debug)]
pub(super) struct ConnectionLease {
    key: Arc<PoolKey>,
    generation: u64,
    terminal: LeaseTerminal,
    dirty_identity: Option<DirtyLeaseIdentity>,
    connection: Option<IdleConnection>,
    session_lease_identity: Option<SessionLeaseIdentity>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct DirtyLeaseIdentity {
    generation: u64,
    cause: DirtyLeaseCause,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct IncompleteBodyLeaseIdentity(DirtyLeaseIdentity);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct DirtyUploadLeaseIdentity(DirtyLeaseIdentity);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DirtyLeaseCause {
    Cancellation,
    IncompleteBody,
    Upload,
}

impl ConnectionLease {
    #[cfg(test)]
    pub(super) fn new(key: PoolKey, generation: u64, connection: IdleConnection) -> Self {
        Self::new_with_session_runtime(Arc::new(key), generation, connection, None)
    }

    pub(super) fn new_with_session_runtime(
        key: Arc<PoolKey>,
        generation: u64,
        connection: IdleConnection,
        session_runtime: Option<&SessionRuntimeHarness>,
    ) -> Self {
        let session_lease_identity =
            session_runtime.map(SessionRuntimeHarness::allocate_lease_identity);
        Self::with_session_lease_identity(key, generation, connection, session_lease_identity)
    }

    pub(super) fn new_with_exchange_identity(
        key: Arc<PoolKey>,
        generation: u64,
        connection: IdleConnection,
        identity: SessionExchangeIdentity,
    ) -> Self {
        debug_assert_eq!(connection.session_identity(), Some(identity.connection));
        Self::with_session_lease_identity(key, generation, connection, Some(identity.lease))
    }

    fn with_session_lease_identity(
        key: Arc<PoolKey>,
        generation: u64,
        connection: IdleConnection,
        session_lease_identity: Option<SessionLeaseIdentity>,
    ) -> Self {
        Self {
            key,
            generation,
            terminal: LeaseTerminal::Active,
            dirty_identity: None,
            connection: Some(connection),
            session_lease_identity,
        }
    }

    pub(super) fn session_connection_identity(&self) -> Option<SessionConnectionIdentity> {
        self.connection
            .as_ref()
            .and_then(IdleConnection::session_identity)
    }

    pub(super) fn session_lease_identity(&self) -> Option<SessionLeaseIdentity> {
        self.session_lease_identity
    }

    pub(super) fn session_exchange_identity(
        &self,
        correlation: u64,
    ) -> Option<SessionExchangeIdentity> {
        Some(SessionExchangeIdentity {
            connection: self.session_connection_identity()?,
            lease: self.session_lease_identity?,
            correlation,
        })
    }

    #[cfg(test)]
    pub(super) fn key(&self) -> &PoolKey {
        &self.key
    }

    #[cfg(test)]
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    #[cfg(test)]
    pub(super) fn terminal(&self) -> LeaseTerminal {
        self.terminal
    }

    #[cfg(test)]
    pub(super) fn connection(&self) -> &IdleConnection {
        self.connection
            .as_ref()
            .expect("active lease owns one connection")
    }

    pub(super) fn connection_mut(&mut self) -> &mut IdleConnection {
        self.connection
            .as_mut()
            .expect("active lease owns one connection")
    }

    pub(super) fn is_live(&self) -> bool {
        self.connection
            .as_ref()
            .is_some_and(IdleConnection::is_live)
    }

    pub(super) fn settle_idle_exchange(&mut self) -> bool {
        self.connection
            .as_mut()
            .is_some_and(IdleConnection::settle_idle_exchange)
    }

    pub(super) fn peer_is_open(&self) -> bool {
        self.connection
            .as_ref()
            .is_some_and(IdleConnection::peer_is_open)
    }

    /// Idle span of a pooled connection, or `None` for a fresh lease.
    pub(super) fn idle_for(&self) -> Option<std::time::Duration> {
        self.connection.as_ref().and_then(IdleConnection::idle_for)
    }

    pub(super) fn complete(mut self, terminal: LeaseTerminal) -> Self {
        if self.terminal == LeaseTerminal::Active && terminal != LeaseTerminal::Active {
            self.terminal = terminal;
            if terminal == LeaseTerminal::Dirty {
                self.dirty_identity = Some(DirtyLeaseIdentity {
                    generation: self.generation,
                    cause: DirtyLeaseCause::Cancellation,
                });
            }
        }
        self
    }

    pub(super) fn complete_dirty(mut self, cause: DirtyLeaseCause) -> Self {
        let base = DirtyLeaseIdentity {
            generation: self.generation,
            cause,
        };
        let identity = match cause {
            DirtyLeaseCause::Cancellation => base,
            DirtyLeaseCause::IncompleteBody => {
                let incomplete = IncompleteBodyLeaseIdentity(base);
                incomplete.0
            }
            DirtyLeaseCause::Upload => {
                let upload = DirtyUploadLeaseIdentity(base);
                upload.0
            }
        };
        if self.terminal == LeaseTerminal::Active {
            self.terminal = LeaseTerminal::Dirty;
            self.dirty_identity = Some(identity);
        }
        self
    }
}

#[derive(Debug)]
pub(super) struct Pool {
    max_idle_per_key: usize,
    generation_number: u64,
    generations: HashMap<Arc<PoolKey>, PoolGeneration>,
    session_runtime: Option<SessionRuntimeHarness>,
}

impl Pool {
    #[cfg(test)]
    pub(super) fn new(max_idle_per_key: usize) -> Self {
        Self::new_with_session_runtime(max_idle_per_key, None)
    }

    pub(super) fn new_with_session_runtime(
        max_idle_per_key: usize,
        session_runtime: Option<SessionRuntimeHarness>,
    ) -> Self {
        Self {
            max_idle_per_key,
            generation_number: 0,
            generations: HashMap::new(),
            session_runtime,
        }
    }

    pub(super) fn generation_number(&self, _key: &PoolKey) -> u64 {
        self.generation_number
    }

    #[cfg(test)]
    pub(super) fn generation(&self, key: &PoolKey) -> Option<&PoolGeneration> {
        self.generations.get(key)
    }

    #[cfg(test)]
    pub(super) fn idle_len(&self, key: &PoolKey) -> usize {
        self.generations
            .get(key)
            .map_or(0, |generation| generation.idle.len())
    }

    #[cfg(test)]
    pub(super) fn generation_count(&self) -> usize {
        self.generations.len()
    }

    pub(super) fn acquire(&mut self, key: &Arc<PoolKey>) -> Option<ConnectionLease> {
        let generation = self.generations.get_mut(key)?;
        // The idle span stays readable on the lease: the acquirer decides
        // whether the connection has been idle long enough to re-check.
        let connection = generation.idle.pop()?;
        Some(ConnectionLease::new_with_session_runtime(
            Arc::clone(key),
            self.generation_number,
            connection,
            self.session_runtime.as_ref(),
        ))
    }

    pub(super) fn release(&mut self, mut lease: ConnectionLease) -> Option<ConnectionLease> {
        let reusable = lease.terminal == LeaseTerminal::CleanEof
            && lease.dirty_identity.is_none()
            && lease.generation == self.generation_number
            && lease.is_live();
        if !reusable {
            return Some(lease);
        }

        let generation = self
            .generations
            .entry(Arc::clone(&lease.key))
            .or_insert_with(|| PoolGeneration {
                number: self.generation_number,
                idle: Vec::new(),
            });
        if generation.number != self.generation_number
            || generation.idle.len() >= self.max_idle_per_key
        {
            return Some(lease);
        }
        let mut connection = lease.connection.take().expect("reusable lease connection");
        connection.mark_idle();
        generation.idle.push(connection);
        None
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn clear(&mut self) -> Vec<IdleConnection> {
        self.generation_number = self
            .generation_number
            .checked_add(1)
            .expect("pool generation overflow");
        let mut evicted = Vec::new();
        for generation in self.generations.values_mut() {
            generation.number = self.generation_number;
            evicted.append(&mut generation.idle);
        }
        evicted
    }
}
