use tokio::net::TcpStream;

use crate::session_runtime::{SessionCheckpoint, SessionRuntimeHarness};
use crate::{Error, Result};

pub(super) struct ConnectDialEntered {
    checkpoint: SessionCheckpoint,
}

pub(super) struct SessionInjectedConnectorGate {
    harness: SessionRuntimeHarness,
    entered: ConnectDialEntered,
}

impl SessionInjectedConnectorGate {
    pub(super) fn new(harness: SessionRuntimeHarness, checkpoint: SessionCheckpoint) -> Self {
        Self {
            harness,
            entered: ConnectDialEntered { checkpoint },
        }
    }

    async fn wait(self) {
        self.harness.wait(self.entered.checkpoint).await;
    }
}

pub(super) async fn connect_with_gate(
    host: &str,
    port: u16,
    target: &str,
    gate: Option<SessionInjectedConnectorGate>,
) -> Result<TcpStream> {
    if let Some(gate) = gate {
        gate.wait().await;
    }
    connect(host, port, target).await
}

pub(super) async fn connect(host: &str, port: u16, target: &str) -> Result<TcpStream> {
    let addresses = tokio::net::lookup_host((host, port))
        .await
        .map_err(|error| Error::dns_io(target, error))?;
    let mut attempted = false;
    let mut last_error = None;

    for address in addresses {
        attempted = true;
        match TcpStream::connect(address).await {
            Ok(stream) => return Ok(stream),
            Err(error) => last_error = Some(error),
        }
    }

    match (attempted, last_error) {
        (true, Some(error)) => Err(Error::connect_io(target, error)),
        _ => Err(Error::no_addresses(target)),
    }
}

/// Dial from the thread that is driving the exchange.
///
/// A nearby peer usually completes the handshake before the call returns, which
/// needs no reactor at all. Any other dial waits on the current runtime.
#[cfg(all(unix, feature = "blocking"))]
pub(super) async fn connect_on_caller(
    host: &str,
    port: u16,
    target: &str,
) -> Result<std::net::TcpStream> {
    let addresses = tokio::net::lookup_host((host, port))
        .await
        .map_err(|error| Error::dns_io(target, error))?;
    let mut last_error = None;
    for address in addresses {
        match dial_on_caller(address).await {
            Ok(stream) => return Ok(stream),
            Err(error) => last_error = Some(error),
        }
    }
    match last_error {
        Some(error) => Err(Error::connect_io(target, error)),
        None => Err(Error::no_addresses(target)),
    }
}

#[cfg(all(unix, feature = "blocking"))]
async fn dial_on_caller(address: std::net::SocketAddr) -> std::io::Result<std::net::TcpStream> {
    let socket = socket2::Socket::new(
        socket2::Domain::for_address(address),
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )?;
    socket.set_nonblocking(true)?;
    match socket.connect(&address.into()) {
        Ok(()) => return Ok(socket.into()),
        Err(error) if error.raw_os_error() == Some(libc::EINPROGRESS) => {}
        Err(error) => return Err(error),
    }
    let stream = std::net::TcpStream::from(socket);
    if stream.peer_addr().is_ok() {
        return Ok(stream);
    }
    let stream = TcpStream::from_std(stream)?;
    stream.writable().await?;
    if let Some(error) = stream.take_error()? {
        return Err(error);
    }
    stream.into_std()
}
