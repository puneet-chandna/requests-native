use std::future::{Future, pending, ready};
use std::io::Cursor;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::Method;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

use super::{
    Connector, DEFAULT_MAX_IDLE_PER_HOST, EstablishmentControl, EstablishmentStage,
    NativeRootLoader, Transport,
};
use crate::{
    BodySource, CertificateSource, ContentCodecs, Error, ErrorKind, RequestBuilder, Timeout,
    TlsConfig,
};

const SHORT_DEADLINE: Duration = Duration::from_millis(200);
const LONG_DEADLINE: Duration = Duration::from_millis(800);
const OUTER_BOUND: Duration = Duration::from_secs(2);
static NEXT_TLS_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ObservedStage {
    LoadStarted,
    LoadFinished(bool),
    Connect,
    Tls,
    Http1,
    RawShutdown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BlockedStage {
    Load,
    Tls,
    Http1,
}

struct TestEstablishmentControl {
    blocked: Option<BlockedStage>,
    stages: Mutex<Vec<ObservedStage>>,
    load_released: Mutex<bool>,
    load_release: Condvar,
    load_finished: AtomicBool,
    native_root_loader: Mutex<Option<NativeRootLoader>>,
    raw_shutdowns: AtomicUsize,
}

struct TestTlsDirectory {
    path: PathBuf,
}

impl TestTlsDirectory {
    fn new() -> Self {
        let sequence = NEXT_TLS_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock precedes Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "requests-tls-load-contract-{}-{timestamp}-{sequence}",
            std::process::id(),
        ));
        std::fs::create_dir(&path).expect("create TLS load contract directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write(&self, filename: &str, contents: &[u8]) -> PathBuf {
        let path = self.path.join(filename);
        std::fs::write(&path, contents).expect("write TLS load contract fixture");
        path
    }

    fn directory(&self, filename: &str) -> PathBuf {
        let path = self.path.join(filename);
        std::fs::create_dir(&path).expect("create portable TLS read-failure fixture");
        path
    }
}

impl Drop for TestTlsDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

impl TestEstablishmentControl {
    fn new(blocked: Option<BlockedStage>) -> Arc<Self> {
        Arc::new(Self {
            blocked,
            stages: Mutex::new(Vec::new()),
            load_released: Mutex::new(false),
            load_release: Condvar::new(),
            load_finished: AtomicBool::new(false),
            native_root_loader: Mutex::new(None),
            raw_shutdowns: AtomicUsize::new(0),
        })
    }

    fn record(&self, stage: ObservedStage) {
        self.stages
            .lock()
            .expect("establishment stage lock poisoned")
            .push(stage);
    }

    fn stages(&self) -> Vec<ObservedStage> {
        self.stages
            .lock()
            .expect("establishment stage lock poisoned")
            .clone()
    }

    fn release_load(&self) {
        *self
            .load_released
            .lock()
            .expect("load release lock poisoned") = true;
        self.load_release.notify_all();
    }

    fn inject_native_root_loader(&self, loader: NativeRootLoader) {
        *self
            .native_root_loader
            .lock()
            .expect("native-root loader lock poisoned") = Some(loader);
    }

    async fn await_released_load_completion(&self) {
        if !self
            .stages()
            .iter()
            .any(|stage| matches!(stage, ObservedStage::LoadStarted))
        {
            return;
        }
        tokio::time::timeout(OUTER_BOUND, async {
            while !self.load_finished.load(Ordering::Acquire) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("released blocking TLS loader did not finish");
    }
}

impl EstablishmentControl for TestEstablishmentControl {
    fn blocking_load_started(&self) {
        self.record(ObservedStage::LoadStarted);
        if self.blocked == Some(BlockedStage::Load) {
            let mut released = self
                .load_released
                .lock()
                .expect("load release lock poisoned");
            while !*released {
                released = self
                    .load_release
                    .wait(released)
                    .expect("load release lock poisoned while waiting");
            }
        }
    }

    fn blocking_load_finished(&self, succeeded: bool) {
        self.record(ObservedStage::LoadFinished(succeeded));
        self.load_finished.store(true, Ordering::Release);
    }

    fn native_root_loader(&self) -> Option<NativeRootLoader> {
        self.native_root_loader
            .lock()
            .expect("native-root loader lock poisoned")
            .clone()
    }

    fn checkpoint(
        &self,
        stage: EstablishmentStage,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        let observed = match stage {
            EstablishmentStage::Connect => ObservedStage::Connect,
            EstablishmentStage::Tls => ObservedStage::Tls,
            EstablishmentStage::Http1 => ObservedStage::Http1,
        };
        self.record(observed);
        let blocked = matches!(
            (self.blocked, stage),
            (Some(BlockedStage::Tls), EstablishmentStage::Tls)
                | (Some(BlockedStage::Http1), EstablishmentStage::Http1)
        );
        if blocked {
            Box::pin(pending())
        } else {
            Box::pin(ready(()))
        }
    }

    fn raw_shutdown_taken(&self) {
        self.raw_shutdowns.fetch_add(1, Ordering::AcqRel);
        self.record(ObservedStage::RawShutdown);
    }
}

#[derive(Clone, Default)]
struct FailingConnector {
    calls: Arc<AtomicUsize>,
}

impl FailingConnector {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::Acquire)
    }
}

impl Connector for FailingConnector {
    fn connect(
        &self,
        _host: &str,
        _port: u16,
        target: &str,
    ) -> Pin<Box<dyn Future<Output = crate::Result<tokio::net::TcpStream>> + Send>> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let target = target.to_owned();
        Box::pin(async move { Err(Error::connect(&target, "controlled connector failure")) })
    }
}

#[derive(Clone, Default)]
struct PendingConnector {
    calls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}

#[derive(Clone)]
struct LoopbackFailingConnector {
    address: SocketAddr,
    calls: Arc<AtomicUsize>,
}

impl LoopbackFailingConnector {
    fn new(address: SocketAddr) -> Self {
        Self {
            address,
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::Acquire)
    }
}

impl Connector for LoopbackFailingConnector {
    fn connect(
        &self,
        _host: &str,
        _port: u16,
        target: &str,
    ) -> Pin<Box<dyn Future<Output = crate::Result<tokio::net::TcpStream>> + Send>> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let address = self.address;
        let target = target.to_owned();
        Box::pin(async move {
            let stream = tokio::net::TcpStream::connect(address)
                .await
                .map_err(|error| Error::connect(&target, error))?;
            drop(stream);
            Err(Error::connect(
                &target,
                "controlled post-accept connector failure",
            ))
        })
    }
}

struct PendingConnectFuture {
    drops: Arc<AtomicUsize>,
}

impl Future for PendingConnectFuture {
    type Output = crate::Result<tokio::net::TcpStream>;

    fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}

impl Drop for PendingConnectFuture {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::AcqRel);
    }
}

impl Connector for PendingConnector {
    fn connect(
        &self,
        _host: &str,
        _port: u16,
        _target: &str,
    ) -> Pin<Box<dyn Future<Output = crate::Result<tokio::net::TcpStream>> + Send>> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        Box::pin(PendingConnectFuture {
            drops: Arc::clone(&self.drops),
        })
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("build establishment contract runtime")
}

fn frozen_ca_bundle() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expired-ca.crt")
}

fn injected_native_roots() -> rustls_native_certs::CertificateResult {
    let mut result = rustls_native_certs::CertificateResult::default();
    let mut pem = Cursor::new(include_bytes!("../../tests/fixtures/expired-ca.crt"));
    result.certs = rustls_pemfile::certs(&mut pem)
        .collect::<Result<Vec<_>, _>>()
        .expect("parse deterministic injected native root");
    result
}

fn injected_native_roots_with_error() -> rustls_native_certs::CertificateResult {
    let mut result = injected_native_roots();
    result.errors.push(rustls_native_certs::Error {
        context: "controlled native-root partial failure",
        kind: rustls_native_certs::ErrorKind::Io {
            inner: std::io::Error::other("controlled native-root read failure"),
            path: PathBuf::from("controlled-native-root.pem"),
        },
    });
    result
}

fn frozen_mtls_client(filename: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mtls-client")
        .join(filename)
}

fn request(url: &str, timeout: Timeout) -> crate::Request {
    RequestBuilder::new(Method::GET, url)
        .timeout(timeout)
        .body(BodySource::Empty)
        .build()
        .expect("build establishment contract request")
}

fn transport(
    connector: Arc<dyn Connector>,
    tls: TlsConfig,
    control: Arc<TestEstablishmentControl>,
) -> Transport {
    Transport::with_configuration(
        connector,
        None,
        tls,
        Timeout::default(),
        DEFAULT_MAX_IDLE_PER_HOST,
        ContentCodecs::new(true, true),
    )
    .with_test_establishment_control(control)
}

fn assert_no_pool_entry(transport: &Transport) {
    let keys = transport.drain_derived_pool_keys();
    assert_eq!(
        keys.len(),
        1,
        "one production pool key must be derived before establishment",
    );
    let pool = transport.pool.lock().expect("transport pool lock poisoned");
    assert_eq!(pool.generation_count(), 0);
    assert!(
        pool.generation(&keys[0]).is_none(),
        "failed establishment must not create a pool generation",
    );
}

#[derive(Debug)]
struct InvalidMaterialObservation {
    name: &'static str,
    kind: String,
    message: String,
    stages: Vec<ObservedStage>,
    connector_calls: usize,
    accepts: usize,
    raw_shutdowns: usize,
    derived_keys: usize,
    pool_generations: usize,
}

async fn observe_invalid_material(
    name: &'static str,
    tls: TlsConfig,
) -> InvalidMaterialObservation {
    let control = TestEstablishmentControl::new(None);
    let listener =
        std::net::TcpListener::bind("127.0.0.1:0").expect("bind invalid-material accept sentinel");
    listener
        .set_nonblocking(true)
        .expect("make invalid-material accept sentinel nonblocking");
    let connector = LoopbackFailingConnector::new(
        listener
            .local_addr()
            .expect("read invalid-material sentinel address"),
    );
    let transport = transport(Arc::new(connector.clone()), tls, Arc::clone(&control));
    let result = tokio::time::timeout(
        OUTER_BOUND,
        transport.send(request(
            &format!("https://invalid-material.test/{name}"),
            Timeout::default(),
        )),
    )
    .await
    .expect("invalid TLS material exceeded outer bound");
    let (kind, message) = match result {
        Ok(_) => ("Success".to_owned(), String::new()),
        Err(error) => (format!("{:?}", error.kind()), error.to_string()),
    };
    let derived_keys = transport.drain_derived_pool_keys().len();
    let pool_generations = transport
        .pool
        .lock()
        .expect("transport pool lock poisoned")
        .generation_count();
    let accepts = match listener.accept() {
        Ok((stream, _)) => {
            drop(stream);
            1
        }
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => 0,
        Err(error) => panic!("inspect invalid-material accept sentinel: {error}"),
    };

    InvalidMaterialObservation {
        name,
        kind,
        message,
        stages: control.stages(),
        connector_calls: connector.calls(),
        accepts,
        raw_shutdowns: control.raw_shutdowns.load(Ordering::Acquire),
        derived_keys,
        pool_generations,
    }
}

fn assert_invalid_material_observations(observations: &[InvalidMaterialObservation]) {
    let failures = observations
        .iter()
        .filter_map(|observation| {
            let expected_stages = [
                ObservedStage::LoadStarted,
                ObservedStage::LoadFinished(false),
            ];
            (observation.kind != "Tls"
                || observation.stages != expected_stages
                || observation.connector_calls != 0
                || observation.accepts != 0
                || observation.raw_shutdowns != 0
                || observation.derived_keys != 1
                || observation.pool_generations != 0)
                .then(|| format!("{}: {observation:?}", observation.name))
        })
        .collect::<Vec<_>>();
    assert!(
        failures.is_empty(),
        "every invalid material case must derive one key, execute exactly one failed awaited load, \
         and produce zero connector/accept/shutdown/pool events:\n{}",
        failures.join("\n"),
    );
}

fn assert_establishment_timeout(error: &Error, source: &str) {
    assert_eq!(error.kind(), ErrorKind::ConnectTimeout);
    let message = error.to_string().to_ascii_lowercase();
    assert!(
        message.contains("connection establishment"),
        "timeout must identify the complete connection-establishment phase: {message}",
    );
    assert!(
        !message.contains("tcp connect"),
        "timeout must not describe the complete establishment future as TCP-only: {message}",
    );
    match source {
        "connect" => {
            assert!(message.contains("connect timeout"));
            assert!(!message.contains("total timeout"));
        }
        "total" => assert!(message.contains("total timeout")),
        _ => panic!("unsupported establishment timeout source: {source}"),
    }
}

fn expect_error(result: crate::Result<super::TransportResponse>, context: &str) -> Error {
    match result {
        Err(error) => error,
        Ok(_) => panic!("{context}"),
    }
}

async fn run_blocked_load(
    connect: Duration,
    total: Duration,
) -> (Error, Vec<ObservedStage>, Transport) {
    let control = TestEstablishmentControl::new(Some(BlockedStage::Load));
    let connector = FailingConnector::default();
    let transport = transport(
        Arc::new(connector.clone()),
        TlsConfig {
            roots: CertificateSource::PemBundle(frozen_ca_bundle()),
            identity: None,
        },
        Arc::clone(&control),
    );
    let result = tokio::time::timeout(
        OUTER_BOUND,
        transport.send(request(
            "https://load-stage.test/path",
            Timeout {
                connect: Some(connect),
                read: None,
                total: Some(total),
            },
        )),
    )
    .await
    .expect("blocked TLS load exceeded its outer bound");
    control.release_load();
    control.await_released_load_completion().await;
    let error = match result {
        Err(error) => error,
        Ok(_) => panic!("blocked TLS load unexpectedly returned a response"),
    };
    assert_eq!(connector.calls(), 0);
    assert_eq!(control.raw_shutdowns.load(Ordering::Acquire), 0);
    (error, control.stages(), transport)
}

#[test]
fn production_https_establishment_inventory_is_ordered_and_typed() {
    let transport = include_str!("mod.rs");
    let error = include_str!("../error.rs");
    let tls = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/transport/tls.rs"),
    )
    .unwrap_or_default();
    let (production, _) = transport
        .split_once("#[cfg(test)]\nmod tests {")
        .expect("transport source keeps one final cfg(test) module");
    let (_, connection_and_after) = production
        .split_once("async fn connect_connection(")
        .expect("transport keeps one pool-miss establishment function");
    let (connection, _) = connection_and_after
        .split_once("\n}\n\nfn validate_request")
        .expect("establishment function remains bounded before validation");
    let compact = connection.split_whitespace().collect::<String>();
    let tls_production = tls
        .split_once("#[cfg(test)]\nmod tests {")
        .map_or(tls.as_str(), |(production, _)| production);
    let tls_compact = tls_production.split_whitespace().collect::<String>();
    let mut violations = Vec::new();

    let raw_shutdown_calls = production.matches(".raw_shutdown_taken()").count();
    if raw_shutdown_calls != 1 {
        violations.push("production must contain exactly one raw-shutdown observation call");
    }
    let shutdown_helper = production
        .split_once("fn shutdown_socket_once(&mut self) {")
        .and_then(|(_, helper_and_after)| {
            helper_and_after
                .split_once("\n    }\n\n    fn take_and_abort_task_once")
                .map(|(helper, _)| helper)
        });
    match shutdown_helper {
        Some(helper) => {
            let helper = helper.split_whitespace().collect::<String>();
            if helper.matches(".raw_shutdown_taken()").count() != raw_shutdown_calls {
                violations
                    .push("raw-shutdown observation must occur only inside shutdown_socket_once");
            }
            if helper.matches("self.shutdown.take()").count() != 1
                || helper.matches("stream.shutdown(Shutdown::Both)").count() != 1
            {
                violations.push(
                    "shutdown_socket_once must retain one raw Option::take and one socket shutdown",
                );
            }
            let ordered = [
                helper.find("self.shutdown.take()"),
                helper.find(".raw_shutdown_taken()"),
                helper.find("stream.shutdown(Shutdown::Both)"),
            ];
            if !matches!(
                ordered,
                [Some(take), Some(observe), Some(shutdown)]
                    if take < observe && observe < shutdown
            ) {
                violations.push(
                    "shutdown_socket_once must take the raw socket, observe that take, then shut it down",
                );
            }
        }
        None => violations.push("production must retain one bounded shutdown_socket_once helper"),
    }

    if production.matches("tokio::task::spawn_blocking").count() != 1 {
        violations.push("HTTPS establishment needs exactly one blocking load/parse task");
    }
    let tls_load = tls_compact
        .split_once("pub(super)fnload(")
        .and_then(|(_, after)| {
            after
                .split_once("fnload_platform_roots(")
                .map(|(body, _)| body)
        });
    let platform_loader =
        tls_compact
            .split_once("fnload_platform_roots(")
            .and_then(|(_, after)| {
                after
                    .split_once("fnsystem_native_roots(")
                    .map(|(body, _)| body)
            });
    let system_loader = tls_compact
        .split_once("fnsystem_native_roots(")
        .map(|(_, body)| body);
    if tls_production.contains("#[cfg(test)]") {
        violations.push("the bounded Platform/native-root helper chain must be production code");
    }
    match (tls_load, platform_loader, system_loader) {
        (Some(load), Some(platform), Some(system))
            if load.contains("native_root_loader:Option<NativeRootLoader>")
                && load.contains(
                    "CertificateSource::Platform=>load_platform_roots(native_root_loader)",
                )
                && platform.contains("native_root_loader:Option<NativeRootLoader>")
                && platform.contains(
                    "letnative_root_loader=native_root_loader\
                     .unwrap_or_else(||Arc::new(system_native_roots));",
                )
                && platform.matches("native_root_loader()").count() == 1
                && platform
                    .matches("rustls_native_certs::load_native_certs")
                    .count()
                    == 0
                && system
                    .matches("rustls_native_certs::load_native_certs()")
                    .count()
                    == 1
                && tls_compact
                    .matches("rustls_native_certs::load_native_certs()")
                    .count()
                    == 1
                && tls_compact.matches("native_root_loader()").count() == 1
                && tls_compact.matches("load_platform_roots").count() == 2
                && tls_compact.matches("system_native_roots").count() == 2 => {}
        _ => violations.push(
            "bounded Platform arm must pass its Option<NativeRootLoader> to load_platform_roots; \
             that helper must resolve None only through system_native_roots, invoke the selected \
             value once, and bind the sole native-loader call to the system helper",
        ),
    }
    if !compact.contains("spawn_blocking") || !compact.contains(".await") {
        violations.push("the one blocking loader must be awaited inside establishment");
    }
    let test_override = compact.find(
        "#[cfg(test)]letnative_root_loader=self.establishment_control.as_ref()\
         .and_then(|control|control.native_root_loader());",
    );
    let production_default = compact.find("#[cfg(not(test))]letnative_root_loader=None;");
    let blocking_load = compact.find("spawn_blocking(move||{");
    let blocking_end = blocking_load.and_then(|start| {
        compact[start..]
            .find("}).await")
            .map(|end| start + end + "}).await".len())
    });
    let blocking_body = compact
        .split_once("spawn_blocking(move||{")
        .and_then(|(_, after)| after.split_once("}).await").map(|(body, _)| body));
    let exact_load = blocking_body.is_some_and(|body| {
        body.matches("tls::load(").count() == 2
            && body.contains("tls::load(&tls,native_root_loader.clone())")
            && body.contains(
                "tls::load(&TlsConfig{roots:tls.roots.clone(),identity:None,},native_root_loader,)",
            )
            && !body.contains("letnative_root_loader=")
    });
    let exact_loader_flow = matches!(
        (test_override, blocking_end),
        (Some(start), Some(end))
            if compact[start..end].matches("native_root_loader").count() == 5
    );
    if !matches!(
        (test_override, production_default, blocking_load),
        (Some(test), Some(default), Some(blocking))
            if test < default && default < blocking
    ) || !exact_load
        || !exact_loader_flow
        || compact.matches("tls::load(").count() != 2
        || compact.matches("letnative_root_loader=").count() != 2
        || compact.matches(".native_root_loader()").count() != 1
    {
        violations.push(
            "cfg(test) must select native_root_loader from EstablishmentControl, cfg(not(test)) \
             must select None, and the sole awaited blocking stage must load target TLS plus \
             optional HTTPS-proxy TLS before connector work without client identity on the proxy",
        );
    }
    for required in [
        "blocking_load_started",
        "tls::load",
        "blocking_load_finished",
        "self.connector.connect",
        "self.dial(",
        "tls::handshake",
        "start_http1",
        "EstablishmentStage::Tls",
        "EstablishmentStage::Http1",
    ] {
        if !compact.contains(required) {
            violations.push(required);
        }
    }
    let ordered = [
        compact.find("blocking_load_started"),
        compact.find("tls::load"),
        compact.find("blocking_load_finished"),
        // `dial` is the only place that reaches the connector.
        compact.find("self.dial("),
        compact.find("EstablishmentStage::Tls"),
        compact.find("tls::handshake"),
        compact.find("EstablishmentStage::Http1"),
        compact.find("start_http1"),
    ];
    if !matches!(
        ordered,
        [
            Some(load_started),
            Some(load),
            Some(load_finished),
            Some(connect),
            Some(tls_stage),
            Some(tls),
            Some(http1_stage),
            Some(http1),
        ] if load_started < load
            && load < load_finished
            && load_finished < connect
            && connect < tls_stage
            && tls_stage < tls
            && tls < http1_stage
            && http1_stage < http1
    ) {
        violations.push("HTTPS stages must remain load -> Connector -> TLS -> HTTP/1");
    }
    let dial = compact
        .split_once("asyncfndial(")
        .and_then(|(_, after)| after.split_once("asyncfnestablish("))
        .map(|(body, _)| body);
    if compact.matches("self.dial(").count() != 1
        || compact.matches("self.connector.connect").count() != 1
        || !dial.is_some_and(|dial| dial.contains("self.connector.connect"))
    {
        violations.push("establishment must reach the Connector once, through its dial helper");
    }
    if !compact.contains("letestablishing=async{")
        || !compact.contains("result=&mutestablishing=>result")
    {
        violations.push("one deadline select must wrap the complete establishment future");
    }
    if compact.contains("read_deadline") || compact.contains("read_timeout") {
        violations.push("read timeout must not govern connection establishment");
    }
    if !production.contains("fn start_http1<")
        || production
            .matches(".handshake(TokioIo::new(stream))")
            .count()
            != 1
        || !production.contains(".map_err(Error::handshake)")
    {
        violations.push("one shared private Hyper HTTP/1 seam must retain Handshake mapping");
    }
    if !error.contains("    Tls,") || !error.contains("ErrorKind::Tls") {
        violations.push("native TLS failures need stable ErrorKind::Tls construction");
    }
    if !error.contains("connection establishment") || error.contains("TCP connect phase") {
        violations.push("connect timeout text must name connection establishment, not TCP");
    }

    assert!(
        violations.is_empty(),
        "production establishment contract violations:\n{}",
        violations.join("\n"),
    );
}

#[test]
fn plain_http_skips_load_and_tls_before_connector_failure() {
    runtime().block_on(async {
        let control = TestEstablishmentControl::new(None);
        let connector = FailingConnector::default();
        let transport = transport(
            Arc::new(connector.clone()),
            TlsConfig {
                roots: CertificateSource::PemBundle(std::path::PathBuf::from(
                    "plain-http-must-not-read.pem",
                )),
                identity: None,
            },
            Arc::clone(&control),
        );
        let error = expect_error(
            transport
                .send(request("http://plain.test/path", Timeout::default()))
                .await,
            "controlled connector unexpectedly returned a response",
        );

        assert_eq!(error.kind(), ErrorKind::Connect);
        assert_eq!(connector.calls(), 1);
        assert_eq!(control.stages(), [ObservedStage::Connect]);
        assert_eq!(control.raw_shutdowns.load(Ordering::Acquire), 0);
        assert_no_pool_entry(&transport);
    });
}

#[test]
fn mixed_platform_root_result_is_pre_socket_tls_and_never_enters_pool() {
    runtime().block_on(async {
        let control = TestEstablishmentControl::new(None);
        let native_root_loads = Arc::new(AtomicUsize::new(0));
        control.inject_native_root_loader({
            let native_root_loads = Arc::clone(&native_root_loads);
            Arc::new(move || {
                native_root_loads.fetch_add(1, Ordering::AcqRel);
                injected_native_roots_with_error()
            })
        });
        let connector = FailingConnector::default();
        let transport = transport(
            Arc::new(connector.clone()),
            TlsConfig::default(),
            Arc::clone(&control),
        );
        let result = tokio::time::timeout(
            OUTER_BOUND,
            transport.send(request(
                "https://mixed-platform-roots.test/path",
                Timeout::default(),
            )),
        )
        .await
        .expect("mixed Platform root load exceeded outer bound");
        let error = expect_error(
            result,
            "mixed Platform root result unexpectedly returned a response",
        );

        assert_eq!(native_root_loads.load(Ordering::Acquire), 1);
        let message = error.to_string();
        assert!(
            message.contains("platform certificate store reported 1 loading error(s)"),
            "mixed native-root failure needs stable store/count context: {message}",
        );
        assert!(
            !message.contains("controlled native-root")
                && !message.contains("controlled-native-root.pem"),
            "dependency and OS error prose must remain private: {message}",
        );
        assert_eq!(format!("{:?}", error.kind()), "Tls");
        assert_eq!(
            control.stages(),
            [
                ObservedStage::LoadStarted,
                ObservedStage::LoadFinished(false),
            ],
        );
        assert_eq!(connector.calls(), 0);
        assert_eq!(control.raw_shutdowns.load(Ordering::Acquire), 0);
        assert_no_pool_entry(&transport);
    });
}

#[test]
fn default_platform_roots_use_awaited_native_loader_before_connector() {
    runtime().block_on(async {
        let tls = TlsConfig::default();
        assert_eq!(
            tls.roots,
            CertificateSource::Platform,
            "default certificate source must remain Platform",
        );
        let control = TestEstablishmentControl::new(None);
        let native_root_loads = Arc::new(AtomicUsize::new(0));
        control.inject_native_root_loader({
            let native_root_loads = Arc::clone(&native_root_loads);
            Arc::new(move || {
                native_root_loads.fetch_add(1, Ordering::AcqRel);
                injected_native_roots()
            })
        });
        let connector = FailingConnector::default();
        let transport = transport(Arc::new(connector.clone()), tls, Arc::clone(&control));
        let error = expect_error(
            tokio::time::timeout(
                OUTER_BOUND,
                transport.send(request(
                    "https://platform-loader.test/path",
                    Timeout::default(),
                )),
            )
            .await
            .expect("Platform TLS load exceeded outer bound"),
            "controlled connector unexpectedly returned a response",
        );

        assert_eq!(
            native_root_loads.load(Ordering::Acquire),
            1,
            "the actual Platform path must invoke the injected native-root loader exactly once",
        );
        assert_eq!(
            control.stages(),
            [
                ObservedStage::LoadStarted,
                ObservedStage::LoadFinished(true),
                ObservedStage::Connect,
            ],
            "default Platform roots must execute the awaited loader before connect",
        );
        assert_eq!(error.kind(), ErrorKind::Connect);
        assert_eq!(connector.calls(), 1);
        assert_eq!(control.raw_shutdowns.load(Ordering::Acquire), 0);
        assert_no_pool_entry(&transport);
    });
}

#[test]
fn every_invalid_root_bundle_uses_one_failed_load_before_downstream_work() {
    let directory = TestTlsDirectory::new();
    let missing = directory.path().join("missing-root.pem");
    let read_failure = directory.directory("unreadable-root.pem");
    let empty = directory.write("empty-root.pem", b"");
    let malformed = directory.write("malformed-root.pem", b"not a PEM certificate");
    let cases = [
        ("bundle-missing", missing),
        ("bundle-read-failure", read_failure),
        ("bundle-empty", empty),
        ("bundle-malformed", malformed),
    ];

    let observations = runtime().block_on(async {
        let mut observations = Vec::with_capacity(cases.len());
        for (name, path) in cases {
            observations.push(
                observe_invalid_material(
                    name,
                    TlsConfig {
                        roots: CertificateSource::PemBundle(path),
                        identity: None,
                    },
                )
                .await,
            );
        }
        observations
    });
    assert_invalid_material_observations(&observations);
}

#[test]
fn every_invalid_capath_uses_one_failed_load_before_downstream_work() {
    let directory = TestTlsDirectory::new();
    let missing = directory.path().join("missing-capath");
    let empty = directory.directory("empty-capath");
    let read_failure = directory.directory("read-failure-capath");
    std::fs::create_dir(read_failure.join("117adfc4.0"))
        .expect("create eligible directory-as-file read failure");
    let empty_entry = directory.directory("empty-entry-capath");
    std::fs::write(empty_entry.join("117adfc4.0"), b"").expect("write empty eligible capath entry");
    let malformed_entry = directory.directory("malformed-entry-capath");
    std::fs::write(malformed_entry.join("117adfc4.0"), b"not a PEM certificate")
        .expect("write malformed eligible capath entry");
    let cases = [
        ("capath-missing", missing),
        ("capath-empty", empty),
        ("capath-entry-read-failure", read_failure),
        ("capath-entry-empty", empty_entry),
        ("capath-entry-malformed", malformed_entry),
    ];

    let observations = runtime().block_on(async {
        let mut observations = Vec::with_capacity(cases.len());
        for (name, path) in cases {
            observations.push(
                observe_invalid_material(
                    name,
                    TlsConfig {
                        roots: CertificateSource::PemDirectory(path),
                        identity: None,
                    },
                )
                .await,
            );
        }
        observations
    });
    assert_invalid_material_observations(&observations);
}

#[test]
fn every_invalid_client_chain_uses_one_failed_load_before_downstream_work() {
    let directory = TestTlsDirectory::new();
    let missing = directory.path().join("missing-client-chain.pem");
    let read_failure = directory.directory("unreadable-client-chain.pem");
    let empty = directory.write("empty-client-chain.pem", b"");
    let malformed = directory.write("malformed-client-chain.pem", b"not a PEM certificate");
    let mut malformed_intermediate_contents =
        include_bytes!("../../tests/fixtures/mtls-client/client.pem").to_vec();
    malformed_intermediate_contents
        .extend_from_slice(b"\n-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n");
    let malformed_intermediate = directory.write(
        "malformed-intermediate-client-chain.pem",
        &malformed_intermediate_contents,
    );
    let certificate_only = frozen_mtls_client("client-chain.pem");
    let valid_key = frozen_mtls_client("client.key");
    let cases = [
        ("client-chain-missing", missing, Some(valid_key.clone())),
        (
            "client-chain-read-failure",
            read_failure,
            Some(valid_key.clone()),
        ),
        ("client-chain-empty", empty, Some(valid_key.clone())),
        ("client-chain-malformed", malformed, Some(valid_key.clone())),
        (
            "client-chain-malformed-intermediate",
            malformed_intermediate,
            Some(valid_key),
        ),
        ("client-combined-without-key", certificate_only, None),
    ];

    let observations = runtime().block_on(async {
        let mut observations = Vec::with_capacity(cases.len());
        for (name, certificate_chain, private_key) in cases {
            observations.push(
                observe_invalid_material(
                    name,
                    TlsConfig {
                        roots: CertificateSource::PemBundle(frozen_ca_bundle()),
                        identity: Some(crate::Identity {
                            certificate_chain,
                            private_key,
                        }),
                    },
                )
                .await,
            );
        }
        observations
    });
    assert_invalid_material_observations(&observations);
    let malformed_intermediate = observations
        .iter()
        .find(|observation| observation.name == "client-chain-malformed-intermediate")
        .expect("malformed intermediate observation must exist");
    assert!(
        malformed_intermediate
            .message
            .contains("invalid client certificate at index 1"),
        "identity error needs stable element context: {malformed_intermediate:?}",
    );
    assert!(
        malformed_intermediate
            .message
            .contains("malformed-intermediate-client-chain.pem"),
        "identity error needs controlled path context: {malformed_intermediate:?}",
    );
}

#[test]
fn every_invalid_client_key_uses_one_failed_load_before_downstream_work() {
    let directory = TestTlsDirectory::new();
    let missing = directory.path().join("missing-client.key");
    let read_failure = directory.directory("unreadable-client.key");
    let empty = directory.write("empty-client.key", b"");
    let malformed = directory.write("malformed-client.key", b"not a PEM private key");
    let mismatched = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/server.key");
    let certificate_chain = frozen_mtls_client("client-chain.pem");
    let cases = [
        ("client-key-missing", missing),
        ("client-key-read-failure", read_failure),
        ("client-key-empty", empty),
        ("client-key-malformed", malformed),
        ("client-key-mismatched", mismatched),
    ];

    let observations = runtime().block_on(async {
        let mut observations = Vec::with_capacity(cases.len());
        for (name, private_key) in cases {
            observations.push(
                observe_invalid_material(
                    name,
                    TlsConfig {
                        roots: CertificateSource::PemBundle(frozen_ca_bundle()),
                        identity: Some(crate::Identity {
                            certificate_chain: certificate_chain.clone(),
                            private_key: Some(private_key),
                        }),
                    },
                )
                .await,
            );
        }
        observations
    });
    assert_invalid_material_observations(&observations);
}

#[test]
fn shorter_connect_deadline_expires_during_blocking_load() {
    let (error, stages, transport) =
        runtime().block_on(run_blocked_load(SHORT_DEADLINE, LONG_DEADLINE));
    assert_establishment_timeout(&error, "connect");
    assert_eq!(
        stages,
        [
            ObservedStage::LoadStarted,
            ObservedStage::LoadFinished(true),
        ],
    );
    assert_no_pool_entry(&transport);
}

#[test]
fn shorter_total_deadline_expires_during_blocking_load() {
    let (error, stages, transport) =
        runtime().block_on(run_blocked_load(LONG_DEADLINE, SHORT_DEADLINE));
    assert_establishment_timeout(&error, "total");
    assert_eq!(
        stages,
        [
            ObservedStage::LoadStarted,
            ObservedStage::LoadFinished(true),
        ],
    );
    assert_no_pool_entry(&transport);
}

#[test]
fn equal_deadlines_during_blocking_load_prefer_connect_timeout() {
    let (error, stages, transport) =
        runtime().block_on(run_blocked_load(SHORT_DEADLINE, SHORT_DEADLINE));
    assert_establishment_timeout(&error, "connect");
    assert_eq!(
        stages,
        [
            ObservedStage::LoadStarted,
            ObservedStage::LoadFinished(true),
        ],
    );
    assert_no_pool_entry(&transport);
}

#[test]
fn connector_failure_follows_one_successful_load_and_never_enters_pool() {
    runtime().block_on(async {
        let control = TestEstablishmentControl::new(None);
        let connector = FailingConnector::default();
        let transport = transport(
            Arc::new(connector.clone()),
            TlsConfig {
                roots: CertificateSource::PemBundle(frozen_ca_bundle()),
                identity: None,
            },
            Arc::clone(&control),
        );
        let result = tokio::time::timeout(
            OUTER_BOUND,
            transport.send(request(
                "https://connector-failure.test/path",
                Timeout::default(),
            )),
        )
        .await
        .expect("connector failure exceeded outer bound");
        let error = expect_error(
            result,
            "controlled connector unexpectedly returned a response",
        );

        assert_eq!(error.kind(), ErrorKind::Connect);
        assert_eq!(connector.calls(), 1);
        assert_eq!(
            control.stages(),
            [
                ObservedStage::LoadStarted,
                ObservedStage::LoadFinished(true),
                ObservedStage::Connect,
            ],
        );
        assert_eq!(control.raw_shutdowns.load(Ordering::Acquire), 0);
        assert_no_pool_entry(&transport);
    });
}

#[test]
fn connector_timeout_follows_one_successful_load_and_is_cancellation_safe() {
    runtime().block_on(async {
        let control = TestEstablishmentControl::new(None);
        let connector = PendingConnector::default();
        let transport = transport(
            Arc::new(connector.clone()),
            TlsConfig {
                roots: CertificateSource::PemBundle(frozen_ca_bundle()),
                identity: None,
            },
            Arc::clone(&control),
        );
        let result = tokio::time::timeout(
            OUTER_BOUND,
            transport.send(request(
                "https://connector-timeout.test/path",
                Timeout {
                    connect: Some(SHORT_DEADLINE),
                    read: None,
                    total: None,
                },
            )),
        )
        .await
        .expect("connector timeout exceeded outer bound");
        let error = expect_error(result, "pending connector unexpectedly returned a response");

        assert_establishment_timeout(&error, "connect");
        assert_eq!(connector.calls.load(Ordering::Acquire), 1);
        assert_eq!(connector.drops.load(Ordering::Acquire), 1);
        assert_eq!(
            control.stages(),
            [
                ObservedStage::LoadStarted,
                ObservedStage::LoadFinished(true),
                ObservedStage::Connect,
            ],
        );
        assert_eq!(control.raw_shutdowns.load(Ordering::Acquire), 0);
        assert_no_pool_entry(&transport);
    });
}

fn tls_acceptor(certificate_chain: &'static [u8], key: &'static [u8]) -> TlsAcceptor {
    let mut certificates = Cursor::new(certificate_chain);
    let certificates = rustls_pemfile::certs(&mut certificates)
        .collect::<Result<Vec<_>, _>>()
        .expect("parse frozen server certificate chain");
    let mut private_key = Cursor::new(key);
    let private_key = rustls_pemfile::private_key(&mut private_key)
        .expect("parse frozen server private key")
        .expect("frozen server private key exists");
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certificates, private_key)
        .expect("frozen server certificate matches private key");
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    TlsAcceptor::from(Arc::new(config))
}

async fn await_one_closed_byte(mut stream: impl tokio::io::AsyncRead + Unpin) {
    let mut byte = [0_u8; 1];
    let result = tokio::time::timeout(OUTER_BOUND, stream.read(&mut byte))
        .await
        .expect("post-connect fixture did not observe bounded cleanup");
    match result {
        Ok(0) | Err(_) => {}
        Ok(_) => panic!("HTTP application bytes reached a gated establishment stage"),
    }
}

#[test]
fn red_f_tls_failure_closes_raw_socket_once_without_http_or_pool_entry() {
    runtime().block_on(async {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind TLS-failure loopback fixture");
        let address = listener.local_addr().expect("read TLS-failure address");
        let server = tokio::spawn(async move {
            let (stream, _) = tokio::time::timeout(OUTER_BOUND, listener.accept())
                .await
                .expect("TLS-failure accept timed out")
                .expect("accept TLS-failure connection");
            let acceptor = tls_acceptor(
                include_bytes!("../../tests/fixtures/wrong-host.pem"),
                include_bytes!("../../tests/fixtures/wrong-host.key"),
            );
            if let Ok(stream) = tokio::time::timeout(OUTER_BOUND, acceptor.accept(stream))
                .await
                .expect("TLS-failure server handshake timed out")
            {
                await_one_closed_byte(stream).await;
            }
        });
        let control = TestEstablishmentControl::new(None);
        let transport = Transport::configured(
            None,
            TlsConfig {
                roots: CertificateSource::PemBundle(frozen_ca_bundle()),
                identity: None,
            },
            Timeout::default(),
            DEFAULT_MAX_IDLE_PER_HOST,
            ContentCodecs::new(true, true),
        )
        .with_test_establishment_control(control.clone());
        let result = tokio::time::timeout(
            OUTER_BOUND,
            transport.send(request(
                &format!("https://127.0.0.1:{}/tls-failure", address.port()),
                Timeout::default(),
            )),
        )
        .await
        .expect("TLS failure exceeded outer bound");
        let error = expect_error(result, "invalid TLS peer unexpectedly returned a response");

        assert_eq!(format!("{:?}", error.kind()), "Tls");
        tokio::time::timeout(OUTER_BOUND, server)
            .await
            .expect("TLS-failure fixture join timed out")
            .expect("TLS-failure fixture panicked");
        assert_eq!(
            control.stages(),
            [
                ObservedStage::LoadStarted,
                ObservedStage::LoadFinished(true),
                ObservedStage::Connect,
                ObservedStage::Tls,
                ObservedStage::RawShutdown,
            ],
        );
        assert_eq!(control.raw_shutdowns.load(Ordering::Acquire), 1);
        assert_no_pool_entry(&transport);
    });
}

#[test]
fn red_f_tls_gate_timeout_closes_raw_socket_once_without_http_or_pool_entry() {
    runtime().block_on(async {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind TLS-stage loopback fixture");
        let address = listener.local_addr().expect("read TLS-stage address");
        let server = tokio::spawn(async move {
            let (stream, _) = tokio::time::timeout(OUTER_BOUND, listener.accept())
                .await
                .expect("TLS-stage accept timed out")
                .expect("accept TLS-stage connection");
            await_one_closed_byte(stream).await;
        });
        let control = TestEstablishmentControl::new(Some(BlockedStage::Tls));
        let transport = Transport::configured(
            None,
            TlsConfig {
                roots: CertificateSource::Disabled,
                identity: None,
            },
            Timeout::default(),
            DEFAULT_MAX_IDLE_PER_HOST,
            ContentCodecs::new(true, true),
        )
        .with_test_establishment_control(control.clone());
        let result = tokio::time::timeout(
            OUTER_BOUND,
            transport.send(request(
                &format!("https://127.0.0.1:{}/tls-gate", address.port()),
                Timeout {
                    connect: Some(LONG_DEADLINE),
                    read: None,
                    total: Some(SHORT_DEADLINE),
                },
            )),
        )
        .await
        .expect("TLS-stage timeout exceeded outer bound");
        let error = expect_error(result, "blocked TLS stage unexpectedly returned a response");

        assert_establishment_timeout(&error, "total");
        tokio::time::timeout(OUTER_BOUND, server)
            .await
            .expect("TLS-stage fixture join timed out")
            .expect("TLS-stage fixture panicked");
        assert_eq!(
            control.stages(),
            [
                ObservedStage::LoadStarted,
                ObservedStage::LoadFinished(true),
                ObservedStage::Connect,
                ObservedStage::Tls,
                ObservedStage::RawShutdown,
            ],
        );
        assert_eq!(control.raw_shutdowns.load(Ordering::Acquire), 1);
        assert_no_pool_entry(&transport);
    });
}

#[test]
fn red_f_http1_gate_timeout_closes_raw_socket_once_after_completed_tls() {
    runtime().block_on(async {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind HTTP/1-stage loopback fixture");
        let address = listener.local_addr().expect("read HTTP/1-stage address");
        let server = tokio::spawn(async move {
            let (stream, _) = tokio::time::timeout(OUTER_BOUND, listener.accept())
                .await
                .expect("HTTP/1-stage accept timed out")
                .expect("accept HTTP/1-stage connection");
            let acceptor = tls_acceptor(
                include_bytes!("../../tests/fixtures/server.pem"),
                include_bytes!("../../tests/fixtures/server.key"),
            );
            let stream = tokio::time::timeout(OUTER_BOUND, acceptor.accept(stream))
                .await
                .expect("HTTP/1-stage TLS handshake timed out")
                .expect("complete HTTP/1-stage TLS handshake");
            await_one_closed_byte(stream).await;
        });
        let control = TestEstablishmentControl::new(Some(BlockedStage::Http1));
        let transport = Transport::configured(
            None,
            TlsConfig {
                roots: CertificateSource::Disabled,
                identity: None,
            },
            Timeout::default(),
            DEFAULT_MAX_IDLE_PER_HOST,
            ContentCodecs::new(true, true),
        )
        .with_test_establishment_control(control.clone());
        let result = tokio::time::timeout(
            OUTER_BOUND,
            transport.send(request(
                &format!("https://127.0.0.1:{}/http1-gate", address.port()),
                Timeout {
                    connect: Some(SHORT_DEADLINE),
                    read: None,
                    total: Some(SHORT_DEADLINE),
                },
            )),
        )
        .await
        .expect("HTTP/1-stage timeout exceeded outer bound");
        let error = expect_error(
            result,
            "blocked HTTP/1 stage unexpectedly returned a response",
        );

        assert_establishment_timeout(&error, "connect");
        tokio::time::timeout(OUTER_BOUND, server)
            .await
            .expect("HTTP/1-stage fixture join timed out")
            .expect("HTTP/1-stage fixture panicked");
        assert_eq!(
            control.stages(),
            [
                ObservedStage::LoadStarted,
                ObservedStage::LoadFinished(true),
                ObservedStage::Connect,
                ObservedStage::Tls,
                ObservedStage::Http1,
                ObservedStage::RawShutdown,
            ],
        );
        assert_eq!(control.raw_shutdowns.load(Ordering::Acquire), 1);
        assert_no_pool_entry(&transport);
    });
}
