use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use bytes::Bytes;
use pyo3::PyTraverseError;
use pyo3::basic::CompareOp;
use pyo3::exceptions::{PyNameError, PyRuntimeError, PyStopIteration, PyTypeError, PyValueError};
use pyo3::gc::PyVisit;
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{
    PyAny, PyBool, PyBytes, PyDict, PyFloat, PyFrozenSet, PyInt, PyList, PyModule, PySet, PyString,
    PyTuple, PyType,
};
use pyo3::wrap_pyfunction;
use requests::adapters::{AdapterPool, AdapterResponse, AdapterResponseBody};
use requests::retry::{
    BackoffPolicy, MethodSet, RetryCount, RetryHistory, RetryPolicy, RetryReason, RetryState,
    StatusSet,
};
use requests::{
    BodySource, CertificateSource, ErrorKind, HeaderMap, HeaderName, HeaderValue, Identity, Method,
    Proxy, Timeout, TlsConfig, Uri,
};

use crate::errors::{
    exception_matches, map_decoder_error, map_typed_raw_response_error, map_typed_response_error,
};
use crate::runtime::{Start, run_exchange, signal_wins_ready_result};

#[derive(PartialEq)]
struct RetrySnapshot {
    version: String,
    policy: RetryPolicy,
    history: Vec<HistorySnapshot>,
    retry_after_max: Option<u64>,
}

fn is_stable_urllib3_126(version: &str) -> bool {
    let mut components = version.split('.');
    matches!(
        (components.next(), components.next(), components.next()),
        (Some("1"), Some("26"), Some(patch))
            if !patch.is_empty() && patch.bytes().all(|byte| byte.is_ascii_digit())
    ) && components.next().is_none()
}

#[derive(PartialEq)]
struct HistorySnapshot {
    method: String,
    url: String,
    status: Option<u16>,
    redirect_location: Option<String>,
}

struct RetryStateGuard {
    urllib3_module: Py<PyAny>,
    urllib3_version: Py<PyAny>,
    retry_type: Py<PyAny>,
    history_type: Py<PyAny>,
    retry_module: Py<PyAny>,
    class_dict: DictProof,
    module_dict: DictProof,
}

static RETRY_STATE: PyOnceLock<RetryStateGuard> = PyOnceLock::new();

#[cfg(PyPy)]
static IDENTITY_OPERATOR: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

struct AdapterState {
    adapters_module: Py<PyAny>,
    adapter_type: Py<PyAny>,
    prepared_request_type: Py<PyAny>,
    prepared_getattribute: Py<PyAny>,
    poolmanager_type: Py<PyAny>,
    poolmanager_behavior: BehaviorProof,
    manager_shape: ObjectShape,
    pools_behavior: BehaviorProof,
    pools_shape: ObjectShape,
    poolmanager_module: Py<PyAny>,
    proxy_manager_behavior: BehaviorProof,
    socks_manager_behavior: BehaviorProof,
    http_pool_classes_by_scheme: MappingProof,
    socks_pool_classes_by_scheme: Option<MappingProof>,
    key_fn_by_scheme: MappingProof,
    methods: Vec<(Py<PyString>, BehaviorProof)>,
    globals: Vec<(Py<PyString>, BehaviorProof)>,
    url_helper_dependencies: Vec<(Py<PyDict>, Py<PyString>, BehaviorProof)>,
    url_helper_sequences: Vec<(Py<PyString>, SequenceProof)>,
    send_globals: Py<PyDict>,
    send_builtins: Py<PyDict>,
    parse_globals: Py<PyDict>,
    exception_globals: Vec<AdapterGlobalProof>,
}

#[derive(Clone, Copy)]
enum GlobalLocation {
    Module,
    Builtins,
}

struct AdapterGlobalProof {
    name: Py<PyString>,
    location: GlobalLocation,
    value: Py<PyAny>,
    behavior: BehaviorProof,
}

static ADAPTER_STATE: PyOnceLock<AdapterState> = PyOnceLock::new();

struct SideEntry {
    lifecycle_epoch: u64,
    admission_revision: u64,
    proof_revision: u64,
    weak_adapter: Arc<Py<PyAny>>,
    proxy_mapping: Arc<Py<PyAny>>,
    manager: ManagerRecord,
    direct_pools: PoolRealm,
    proxy_pools: HashMap<String, PoolRealm>,
    proxy_managers: HashMap<String, ManagerRecord>,
}

#[derive(Default)]
struct PoolRealm {
    pools: HashMap<String, Arc<AdapterPool>>,
    order: VecDeque<String>,
}

type ObjectItems = Vec<(Py<PyAny>, Py<PyAny>)>;

/// The instance attributes a constructor leaves behind, with their types.
type ObjectShape = Vec<(Py<PyString>, Py<PyType>)>;

struct CallableProof {
    function: Py<PyAny>,
    code: Py<PyAny>,
    default_items: Option<SequenceProof>,
    kwdefaults: Py<PyAny>,
    kwdefault_items: Option<MappingProof>,
    #[cfg(not(PyPy))]
    closure: Py<PyAny>,
    closure_cells: Vec<ClosureCellProof>,
    attributes: MappingProof,
    annotations: MappingProof,
}

struct ClosureCellProof {
    cell: Py<PyAny>,
    contents: Option<Py<PyAny>>,
    behavior: Option<BehaviorProof>,
}

/// Proofs of a container's values, in container order.
struct Behaviors {
    proofs: Vec<BehaviorProof>,
    /// Positions the default walk descends into. Most values are functions or
    /// constants, which their container's identity comparison settles, and
    /// loading their proofs only to skip them would dominate the walk.
    nested: Vec<usize>,
}

impl From<Vec<BehaviorProof>> for Behaviors {
    fn from(proofs: Vec<BehaviorProof>) -> Self {
        let nested = proofs
            .iter()
            .enumerate()
            .filter(|(_, proof)| {
                proof
                    .details
                    .as_ref()
                    .is_some_and(|details| !details.is_settled_by_identity())
            })
            .map(|(position, _)| position)
            .collect();
        Self { proofs, nested }
    }
}

impl Behaviors {
    /// Verify the values' behavior after their container's identities matched.
    fn are_pristine(&self, py: Python<'_>) -> PyResult<bool> {
        let pristine =
            |proof: &BehaviorProof| behavior_proof_is_pristine(py, proof.object.bind(py), proof);
        if strict_admission() {
            for proof in &self.proofs {
                if !pristine(proof)? {
                    return Ok(false);
                }
            }
        } else {
            for position in &self.nested {
                if !pristine(&self.proofs[*position])? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

struct DictProof {
    /// Interned names, so a per-request lookup neither allocates nor rehashes.
    items: Vec<(Py<PyString>, Py<PyAny>)>,
    behaviors: Behaviors,
}

struct MappingProof {
    mapping: Py<PyAny>,
    items: ObjectItems,
    behaviors: Behaviors,
}

struct SequenceProof {
    #[cfg(not(PyPy))]
    sequence: Py<PyAny>,
    items: Vec<Py<PyAny>>,
    behaviors: Behaviors,
}

struct ClassProof {
    dictionary: DictProof,
    bases: SequenceProof,
}

enum BehaviorDetails {
    Function(CallableProof),
    Class(Box<ClassProof>),
    Partial {
        function: Box<BehaviorProof>,
        arguments: SequenceProof,
        keywords: Option<MappingProof>,
    },
    Descriptor(Vec<(String, BehaviorProof)>),
    Mapping(Box<MappingProof>),
}

impl BehaviorDetails {
    /// Whether only mutating the object in place could change its behavior.
    ///
    /// Replacing a function, descriptor or class attribute changes an identity
    /// the surrounding walk compares. Proving that such an object was not
    /// rewritten in place is what makes the strict walk expensive.
    fn is_settled_by_identity(&self) -> bool {
        matches!(self, Self::Function(_) | Self::Descriptor(_))
    }
}

struct BehaviorProof {
    object: Py<PyAny>,
    details: Option<BehaviorDetails>,
}

struct ManagerProof {
    manager: Py<PyAny>,
    manager_type: Py<PyAny>,
    class_behavior: Arc<BehaviorProof>,
    objects: DictProof,
    mappings: Vec<(Py<PyString>, MappingProof)>,
    pools_behavior: Arc<BehaviorProof>,
}

struct ManagerPoolsProof {
    pools: Py<PyAny>,
    pools_dict: DictProof,
    pool_container: MappingProof,
    visible_pools: Vec<(Py<PyAny>, Py<PyAny>)>,
    visible_pool_count: usize,
    route: OnceLock<PoolRoute>,
}

/// The lookup that last selected the most recently used visible pool.
///
/// Repeating it returns the same pool and leaves the container's order as it
/// is, so an unchanged container answers for `connection_from_url`.
struct PoolRoute {
    /// Scheme and authority, the only parts of the url the lookup reads.
    origin: String,
    dependencies: [Option<Py<PyAny>>; 3],
}

#[derive(Clone)]
struct ManagerRecord {
    proof: Arc<ManagerProof>,
    pools: Arc<ManagerPoolsProof>,
}

/// A manager that a parent process had registered, with its visible pools.
///
/// Weak references keep neither alive in a child that drops its adapter.
struct InheritedManager {
    identity: usize,
    manager: Py<PyAny>,
    visible_pools: Vec<Py<PyAny>>,
}

struct AdapterPoolSelection {
    pool: Arc<AdapterPool>,
    identity: usize,
    lifecycle_epoch: u64,
}

static ADAPTER_POOLS: OnceLock<Mutex<HashMap<usize, SideEntry>>> = OnceLock::new();
/// Registrations a forked child found, kept so that its adapters can register
/// again although their managers have been used.
static INHERITED_MANAGERS: Mutex<Vec<InheritedManager>> = Mutex::new(Vec::new());
static ADAPTER_PID: AtomicU64 = AtomicU64::new(0);
static NEXT_ADAPTER_LIFECYCLE_EPOCH: AtomicU64 = AtomicU64::new(1);
const MANAGER_PROOF_ATTEMPTS: usize = 8;

fn ensure_adapter_process(py: Python<'_>) -> PyResult<()> {
    let pid = u64::from(std::process::id());
    if ADAPTER_PID.load(Ordering::Acquire) == pid {
        return Ok(());
    }
    let registry = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut table = registry
        .lock()
        .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
    if ADAPTER_PID.load(Ordering::Relaxed) == pid {
        return Ok(());
    }
    let inherited = std::mem::take(&mut *table);
    NEXT_ADAPTER_LIFECYCLE_EPOCH.store(1, Ordering::Release);
    ADAPTER_PID.store(pid, Ordering::Release);
    drop(table);
    let managers = inherited
        .values()
        .map(|entry| InheritedManager::new(py, &entry.manager))
        .collect::<PyResult<Vec<_>>>();
    for entry in inherited.into_values() {
        clear_realms(entry);
    }
    let previous = std::mem::replace(&mut *inherited_managers()?, managers?);
    drop(previous);
    Ok(())
}

fn inherited_managers() -> PyResult<MutexGuard<'static, Vec<InheritedManager>>> {
    INHERITED_MANAGERS
        .lock()
        .map_err(|_| PyRuntimeError::new_err("inherited manager list lock poisoned"))
}

impl InheritedManager {
    fn new(py: Python<'_>, record: &ManagerRecord) -> PyResult<Self> {
        let weak = |value: &Py<PyAny>| weak_reference(value.bind(py));
        Ok(Self {
            identity: python_identity(py, record.proof.manager.bind(py))?,
            manager: weak(&record.proof.manager)?,
            visible_pools: record
                .pools
                .visible_pools
                .iter()
                .map(|(_, pool)| weak(pool))
                .collect::<PyResult<_>>()?,
        })
    }

    fn describes(
        &self,
        manager: &Bound<'_, PyAny>,
        visible_pools: &[(Py<PyAny>, Py<PyAny>)],
    ) -> PyResult<bool> {
        let py = manager.py();
        if !self.manager.bind(py).call0()?.is(manager)
            || self.visible_pools.len() != visible_pools.len()
        {
            return Ok(false);
        }
        for (expected, (_, current)) in self.visible_pools.iter().zip(visible_pools) {
            if !expected.bind(py).call0()?.is(current.bind(py)) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn weak_reference(value: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    Ok(PyModule::import(value.py(), "weakref")?
        .getattr("ref")?
        .call1((value,))?
        .unbind())
}

#[pyfunction]
fn _adapter_fork_reset_trial(py: Python<'_>) -> PyResult<()> {
    ensure_adapter_process(py)
}

// Python GC may drop these owned, Send + Sync fields on any attached thread.
// API access stays on the creator thread so decoder callbacks cannot migrate.
//
// PyPy never frees an instance of a native class that carries its own `__dict__`,
// which would keep every response and its connection alive. There the class is a
// base, and `new_native_raw` instantiates a Python subclass that PyPy collects.
#[cfg_attr(not(PyPy), pyclass(dict, module = "requests._requests_rust"))]
#[cfg_attr(PyPy, pyclass(subclass, module = "requests._requests_rust"))]
struct NativeAdapterRaw {
    origin_thread: std::thread::ThreadId,
    // The body is Send, not Sync; this wrapper is never locked. Exclusive
    // get_mut/into_inner access provides Sync without a guard across callbacks/awaits.
    body: Option<Mutex<AdapterResponseBody>>,
    pool: Py<PyAny>,
    content_encoding: Option<String>,
    decoder: Option<Py<PyAny>>,
    decoded: Vec<u8>,
    decoded_offset: usize,
    decoder_eof: bool,
    decode_started: bool,
    decode_failed: bool,
    status: u16,
    reason: String,
    headers: Py<PyAny>,
    original_response: Py<PyAny>,
    overflowing_content_length: Option<String>,
    closed: bool,
    // The error that ended the body, kept so a later read raises it again
    // instead of looking like a clean, empty body.
    terminal_error: Option<Py<PyAny>>,
}

#[cfg(PyPy)]
static NATIVE_RAW_TYPE: PyOnceLock<Py<PyType>> = PyOnceLock::new();

#[cfg(PyPy)]
thread_local! {
    /// State handed to `NativeAdapterRaw.__new__` by `new_native_raw`.
    static PENDING_RAW: RefCell<Option<NativeAdapterRaw>> = const { RefCell::new(None) };
}

#[cfg(PyPy)]
fn native_raw_type(py: Python<'_>) -> PyResult<&Bound<'_, PyType>> {
    Ok(NATIVE_RAW_TYPE
        .get_or_try_init(py, || -> PyResult<Py<PyType>> {
            let namespace = PyDict::new(py);
            namespace.set_item("__module__", "requests._requests_rust")?;
            Ok(py
                .get_type::<PyType>()
                .call1((
                    "NativeAdapterRaw",
                    (py.get_type::<NativeAdapterRaw>(),),
                    namespace,
                ))?
                .cast_into::<PyType>()?
                .unbind())
        })?
        .bind(py))
}

#[cfg(not(PyPy))]
fn new_native_raw(py: Python<'_>, state: NativeAdapterRaw) -> PyResult<Bound<'_, PyAny>> {
    Ok(Bound::new(py, state)?.into_any())
}

#[cfg(PyPy)]
fn new_native_raw(py: Python<'_>, state: NativeAdapterRaw) -> PyResult<Bound<'_, PyAny>> {
    let class = native_raw_type(py)?;
    PENDING_RAW.with_borrow_mut(|pending| *pending = Some(state));
    let raw = class.call0();
    // A failed call may leave the state behind; do not keep its connection open.
    drop(PENDING_RAW.with_borrow_mut(Option::take));
    raw
}

fn joined_bytes(py: Python<'_>, frames: &[Bytes]) -> PyResult<Py<PyAny>> {
    if let [frame] = frames {
        return Ok(PyBytes::new(py, frame).into_any().unbind());
    }
    let length = frames.iter().map(Bytes::len).sum();
    let joined = PyBytes::new_with(py, length, |mut space| {
        for frame in frames {
            let (head, tail) = space.split_at_mut(frame.len());
            head.copy_from_slice(frame);
            space = tail;
        }
        Ok(())
    })?;
    Ok(joined.into_any().unbind())
}

/// Whether the caller joins all chunks, so that nobody sees their sizes.
///
/// `Response.content` says so with a chunk size of its own type. A replaced
/// method on the raw response has to see the usual reads.
fn asks_for_whole_body(
    amount: &Bound<'_, PyAny>,
    raw: &Bound<'_, NativeAdapterRaw>,
) -> PyResult<bool> {
    let py = raw.py();
    if amount.is_exact_instance_of::<PyInt>()
        || amount
            .get_type()
            .getattr_opt(intern!(py, "_requests_joins_chunks"))?
            .is_none()
    {
        return Ok(false);
    }
    let attributes = raw.getattr(intern!(py, "__dict__"))?;
    Ok(
        !attributes.contains(intern!(py, "read"))?
            && !attributes.contains(intern!(py, "stream"))?,
    )
}

#[pyclass(module = "requests._requests_rust")]
struct NativeAdapterStream {
    // Decoder callbacks can access this stream while raw is already borrowed.
    origin_thread: std::thread::ThreadId,
    raw: Option<Py<NativeAdapterRaw>>,
    amount: Option<Py<PyAny>>,
    decode_content: Option<Py<PyAny>>,
    started: bool,
    executing: bool,
    done: bool,
}

#[pyfunction]
fn _select_proxy_trial(
    py: Python<'_>,
    url: &str,
    proxies: &Bound<'_, PyAny>,
    trust_env: bool,
) -> PyResult<Py<PyAny>> {
    let utils = PyModule::import(py, "requests.utils")?;
    let request = PyModule::import(py, "requests.models")?
        .getattr("PreparedRequest")?
        .call0()?;
    request.setattr("url", url)?;
    let resolved = utils
        .getattr("resolve_proxies")?
        .call1((&request, proxies, trust_env))?;
    let selected = utils.getattr("select_proxy")?.call1((url, &resolved))?;
    Ok(PyTuple::new(py, [resolved, selected])?.into_any().unbind())
}

#[pyfunction]
fn _retry_policy_snapshot_trial(py: Python<'_>, retry: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let record = PyDict::new(py);
    let snapshot = match retry_snapshot(py, retry)? {
        Ok(snapshot) => snapshot,
        Err(reason) => {
            record.set_item("eligible", false)?;
            record.set_item("reason", reason)?;
            return Ok(record.into_any().unbind());
        }
    };
    record.set_item("eligible", true)?;
    record.set_item("version", &snapshot.version)?;
    record.set_item("total", counter_value(py, snapshot.policy.total)?)?;
    record.set_item("connect", counter_value(py, snapshot.policy.connect)?)?;
    record.set_item("read", counter_value(py, snapshot.policy.read)?)?;
    record.set_item("status", counter_value(py, snapshot.policy.status)?)?;
    record.set_item("redirect", counter_value(py, snapshot.policy.redirect)?)?;
    record.set_item("other", counter_value(py, snapshot.policy.other)?)?;
    match &snapshot.policy.allowed_methods {
        Some(methods) => {
            let mut values = methods_for_record(methods);
            values.sort();
            record.set_item("allowed_methods", values)?;
        }
        None => record.set_item("allowed_methods", py.None())?,
    }
    let mut statuses = statuses_for_record(&snapshot.policy.status_forcelist);
    statuses.sort_unstable();
    record.set_item("status_forcelist", statuses)?;
    record.set_item("backoff_factor", snapshot.policy.backoff.factor)?;
    record.set_item("backoff_max", snapshot.policy.backoff.maximum)?;
    record.set_item("backoff_jitter", snapshot.policy.backoff.jitter)?;
    record.set_item(
        "respect_retry_after_header",
        snapshot.policy.respect_retry_after,
    )?;
    record.set_item("raise_on_status", snapshot.policy.raise_on_status)?;
    record.set_item("raise_on_redirect", snapshot.policy.raise_on_redirect)?;
    record.set_item("retry_after_max", snapshot.retry_after_max)?;
    let history = PyList::empty(py);
    for item in &snapshot.history {
        let row = PyDict::new(py);
        row.set_item("method", &item.method)?;
        row.set_item("url", &item.url)?;
        row.set_item("status", item.status)?;
        row.set_item("redirect_location", &item.redirect_location)?;
        history.append(row)?;
    }
    record.set_item("history", history)?;
    Ok(record.into_any().unbind())
}

fn retry_snapshot(
    py: Python<'_>,
    retry: &Bound<'_, PyAny>,
) -> PyResult<Result<Arc<RetrySnapshot>, String>> {
    let guard = retry_state(py)?;
    let retry_module = guard.retry_module.bind(py);
    let urllib3_module = guard.urllib3_module.bind(py);
    let retry_type = guard.retry_type.bind(py);
    if !module_is_current(py, intern!(py, "urllib3"), &guard.urllib3_module)?
        || !urllib3_module
            .getattr(intern!(py, "__version__"))?
            .is(guard.urllib3_version.bind(py))
        || !module_is_current(py, intern!(py, "urllib3.util.retry"), &guard.retry_module)?
        || !retry_module.getattr(intern!(py, "Retry"))?.is(retry_type)
        || !retry.get_type().as_any().is(retry_type)
        || !dict_proof_is_pristine(
            py,
            &retry_type.getattr(intern!(py, "__dict__"))?,
            &guard.class_dict,
        )?
        || !dict_proof_is_pristine(
            py,
            &retry_module.getattr(intern!(py, "__dict__"))?,
            &guard.module_dict,
        )?
    {
        return Ok(Err(
            "Retry must have the exact urllib3.util.retry.Retry type".to_owned(),
        ));
    }
    let instance_dict = retry.getattr(intern!(py, "__dict__"))?;
    let instance_dict = match instance_dict.cast::<PyDict>() {
        Ok(value) => value,
        Err(_) => return Ok(Err("Retry instance dictionary is unsupported".to_owned())),
    };
    if guard
        .class_dict
        .items
        .iter()
        .any(|(name, _)| instance_dict.contains(name).unwrap_or(true))
    {
        return Ok(Err(
            "Retry instance shadows a guarded method or constant".to_owned()
        ));
    }
    let settings = retry_settings(instance_dict);
    if let Some(settings) = &settings
        && let Some(snapshot) = remembered_retry(py, settings)?
    {
        return Ok(Ok(snapshot));
    }
    let version = guard.urllib3_version.bind(py).extract::<String>()?;
    let Some(total) = retry_count(retry, "total")? else {
        return Ok(Err(
            "total is not None, bool, or a nonnegative int".to_owned()
        ));
    };
    let Some(connect) = retry_count(retry, "connect")? else {
        return Ok(Err(
            "connect is not None, bool, or a nonnegative int".to_owned()
        ));
    };
    let Some(read) = retry_count(retry, "read")? else {
        return Ok(Err(
            "read is not None, bool, or a nonnegative int".to_owned()
        ));
    };
    let Some(status) = retry_count(retry, "status")? else {
        return Ok(Err(
            "status is not None, bool, or a nonnegative int".to_owned()
        ));
    };
    let Some(redirect) = retry_count(retry, "redirect")? else {
        return Ok(Err(
            "redirect is not None, bool, or a nonnegative int".to_owned()
        ));
    };
    let Some(other) = retry_count(retry, "other")? else {
        return Ok(Err(
            "other is not None, bool, or a nonnegative int".to_owned()
        ));
    };
    let (methods_name, methods_value) =
        if version.starts_with("1.26.") && instance_dict.contains("method_whitelist")? {
            (
                "method_whitelist",
                instance_dict
                    .get_item(intern!(py, "method_whitelist"))?
                    .expect("contains checked"),
            )
        } else {
            (
                "allowed_methods",
                retry.getattr(intern!(py, "allowed_methods"))?,
            )
        };
    let Some(allowed_methods) = string_set(methods_value)? else {
        return Ok(Err(format!(
            "{methods_name} is not None or an iterable of exact strings"
        )));
    };
    let Some(status_forcelist) = status_set(retry.getattr(intern!(py, "status_forcelist"))?)?
    else {
        return Ok(Err(
            "status_forcelist is not an iterable of status integers".to_owned(),
        ));
    };
    let Some(backoff_factor) = nonnegative_float(retry.getattr(intern!(py, "backoff_factor"))?)?
    else {
        return Ok(Err("backoff_factor is not a nonnegative number".to_owned()));
    };
    let backoff_max = if retry.hasattr(intern!(py, "backoff_max"))? {
        nonnegative_float(retry.getattr(intern!(py, "backoff_max"))?)?
    } else {
        nonnegative_float(retry_type.getattr(intern!(py, "DEFAULT_BACKOFF_MAX"))?)?
    };
    let Some(backoff_max) = backoff_max else {
        return Ok(Err("backoff_max is not a nonnegative number".to_owned()));
    };
    let backoff_jitter = if retry.hasattr(intern!(py, "backoff_jitter"))? {
        let Some(jitter) = nonnegative_float(retry.getattr(intern!(py, "backoff_jitter"))?)? else {
            return Ok(Err("backoff_jitter is not a nonnegative number".to_owned()));
        };
        jitter
    } else {
        0.0
    };
    let Some(respect_retry_after) =
        exact_bool(retry.getattr(intern!(py, "respect_retry_after_header"))?)?
    else {
        return Ok(Err(
            "respect_retry_after_header is not an exact bool".to_owned()
        ));
    };
    let Some(raise_on_status) = exact_bool(retry.getattr(intern!(py, "raise_on_status"))?)? else {
        return Ok(Err("raise_on_status is not an exact bool".to_owned()));
    };
    let Some(raise_on_redirect) = exact_bool(retry.getattr(intern!(py, "raise_on_redirect"))?)?
    else {
        return Ok(Err("raise_on_redirect is not an exact bool".to_owned()));
    };
    let retry_after_max = if retry.hasattr(intern!(py, "retry_after_max"))? {
        let value = retry.getattr(intern!(py, "retry_after_max"))?;
        if !value.is_exact_instance_of::<PyInt>() || value.is_exact_instance_of::<PyBool>() {
            return Ok(Err("retry_after_max is not a nonnegative int".to_owned()));
        }
        match value.extract::<i64>() {
            Ok(value) if value >= 0 => Some(value as u64),
            _ => return Ok(Err("retry_after_max is not a nonnegative int".to_owned())),
        }
    } else {
        None
    };
    let history = match history_snapshot(
        retry.getattr(intern!(py, "history"))?,
        guard.history_type.bind(py),
    )? {
        Ok(history) => history,
        Err(reason) => return Ok(Err(reason)),
    };

    let snapshot = Arc::new(RetrySnapshot {
        version,
        policy: RetryPolicy {
            total,
            connect,
            read,
            status,
            redirect,
            other,
            allowed_methods: allowed_methods.map(MethodSet::new),
            status_forcelist: StatusSet::new(status_forcelist),
            backoff: BackoffPolicy {
                factor: backoff_factor,
                maximum: Some(backoff_max),
                jitter: backoff_jitter,
            },
            respect_retry_after,
            raise_on_status,
            raise_on_redirect,
        },
        history,
        retry_after_max,
    });
    if let Some(settings) = settings {
        remember_retry(settings, &snapshot)?;
    }
    Ok(Ok(snapshot))
}

/// The attributes of a `Retry` whose values cannot change in place.
type RetrySettings = Vec<(Py<PyAny>, Py<PyAny>)>;

/// The policy read last, with the attribute values it was read from.
static LAST_RETRY: Mutex<Option<Arc<RememberedRetry>>> = Mutex::new(None);

struct RememberedRetry {
    settings: RetrySettings,
    snapshot: Arc<RetrySnapshot>,
}

fn is_empty_set(value: &Bound<'_, PyAny>) -> bool {
    value
        .cast_exact::<PySet>()
        .is_ok_and(|value| value.is_empty())
}

/// Copy the attributes, or return `None` when a value could change unnoticed.
///
/// Every new adapter gets a new, usually empty, `status_forcelist` set. An empty
/// set is compared by content, so it needs no identity.
fn retry_settings(attributes: &Bound<'_, PyDict>) -> Option<RetrySettings> {
    attributes
        .iter()
        .map(|(name, value)| {
            let fixed = value.is_none()
                || value.is_exact_instance_of::<PyBool>()
                || value.is_exact_instance_of::<PyInt>()
                || value.is_exact_instance_of::<PyFloat>()
                || value.cast_exact::<PyFrozenSet>().is_ok_and(|value| {
                    value
                        .iter()
                        .all(|item| item.is_exact_instance_of::<PyString>())
                })
                || value
                    .cast_exact::<PyTuple>()
                    .is_ok_and(|value| value.is_empty())
                || is_empty_set(&value);
            fixed.then(|| (name.unbind(), value.unbind()))
        })
        .collect()
}

fn last_retry() -> PyResult<MutexGuard<'static, Option<Arc<RememberedRetry>>>> {
    LAST_RETRY
        .lock()
        .map_err(|_| PyRuntimeError::new_err("retry policy lock poisoned"))
}

fn remembered_retry(
    py: Python<'_>,
    settings: &RetrySettings,
) -> PyResult<Option<Arc<RetrySnapshot>>> {
    let Some(remembered) = last_retry()?.clone() else {
        return Ok(None);
    };
    let unchanged = remembered.settings.len() == settings.len()
        && remembered.settings.iter().zip(settings).all(
            |((old_name, old_value), (name, value))| {
                let (old_value, value) = (old_value.bind(py), value.bind(py));
                old_name.is(name)
                    && (old_value.is(value) || (is_empty_set(old_value) && is_empty_set(value)))
            },
        );
    Ok(unchanged.then(|| Arc::clone(&remembered.snapshot)))
}

fn remember_retry(settings: RetrySettings, snapshot: &Arc<RetrySnapshot>) -> PyResult<()> {
    let remembered = Arc::new(RememberedRetry {
        settings,
        snapshot: Arc::clone(snapshot),
    });
    let previous = last_retry()?.replace(remembered);
    // Dropping Python objects can run finalizers, so it waits for the lock.
    drop(previous);
    Ok(())
}

fn initialize_retry_state(py: Python<'_>) -> PyResult<RetryStateGuard> {
    let urllib3_module = PyModule::import(py, "urllib3")?;
    let retry_module = PyModule::import(py, "urllib3.util.retry")?;
    let retry_type = retry_module.getattr("Retry")?;
    // Pickle lazily caches this standard-library metadata on slotted classes.
    // Materialize it before freezing the class dictionary so a later pickle
    // round-trip does not look like user mutation.
    PyModule::import(py, "copyreg")?
        .getattr("_slotnames")?
        .call1((&retry_type,))?;
    let class_dict = dict_proof(py, &retry_type.getattr("__dict__")?)?;
    let module_dict = dict_proof(py, retry_module.dict().as_any())?;
    Ok(RetryStateGuard {
        urllib3_version: urllib3_module.getattr("__version__")?.unbind(),
        urllib3_module: urllib3_module.into_any().unbind(),
        retry_type: retry_type.unbind(),
        history_type: retry_module.getattr("RequestHistory")?.unbind(),
        retry_module: retry_module.into_any().unbind(),
        class_dict,
        module_dict,
    })
}

fn dict_snapshot(value: &Bound<'_, PyAny>) -> PyResult<Vec<(Py<PyString>, Py<PyAny>)>> {
    // An exact dictionary iterates without building a Python view and tuples.
    if let Ok(dictionary) = value.cast_exact::<PyDict>() {
        return dictionary
            .iter()
            .map(|(name, value)| Ok((name.cast_into::<PyString>()?.unbind(), value.unbind())))
            .collect();
    }
    value
        .call_method0("items")?
        .try_iter()?
        .map(|item| {
            let item = item?;
            let pair = item.cast::<PyTuple>()?;
            let name = pair.get_item(0)?.extract::<String>()?;
            Ok((
                PyString::intern(value.py(), &name).unbind(),
                pair.get_item(1)?.unbind(),
            ))
        })
        .collect()
}

/// Whether `sys.modules` still maps `name` to the recorded module.
///
/// An import statement would answer the same question through the whole import
/// machinery, which costs more than the comparison it feeds.
fn module_is_current(
    py: Python<'_>,
    name: &Bound<'_, PyString>,
    expected: &Py<PyAny>,
) -> PyResult<bool> {
    static MODULES: PyOnceLock<Py<PyDict>> = PyOnceLock::new();
    let modules = MODULES.get_or_try_init(py, || -> PyResult<Py<PyDict>> {
        Ok(PyModule::import(py, "sys")?
            .getattr("modules")?
            .cast_into::<PyDict>()?
            .unbind())
    })?;
    Ok(modules
        .bind(py)
        .get_item(name)?
        .is_some_and(|current| current.is(expected.bind(py))))
}

fn exact_dict_snapshot(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    expected: &[(Py<PyString>, Py<PyAny>)],
) -> PyResult<bool> {
    if value.len()? != expected.len() {
        return Ok(false);
    }
    for (name, original) in expected {
        let Ok(current) = value.get_item(name) else {
            return Ok(false);
        };
        if !same_object(py, &current, original.bind(py))? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn object_identity(value: &Bound<'_, PyAny>) -> usize {
    value.as_ptr() as usize
}

#[cfg(not(PyPy))]
fn same_object(
    _py: Python<'_>,
    value: &Bound<'_, PyAny>,
    expected: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    Ok(value.is(expected))
}

#[cfg(PyPy)]
fn same_object(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    expected: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    IDENTITY_OPERATOR
        .get_or_try_init(py, || -> PyResult<Py<PyAny>> {
            Ok(PyModule::import(py, "operator")?.getattr("is_")?.unbind())
        })?
        .bind(py)
        .call1((value, expected))?
        .extract()
}

fn callable_proof(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    visited: &mut HashSet<usize>,
) -> PyResult<CallableProof> {
    let closure = value.getattr("__closure__")?;
    let mut closure_cells = Vec::new();
    if !closure.is_none() {
        for cell in closure.try_iter()? {
            let cell = cell?;
            let contents = cell.getattr("cell_contents").ok().map(Bound::unbind);
            let behavior = contents
                .as_ref()
                .map(|contents| behavior_proof_inner(py, contents.bind(py), visited))
                .transpose()?;
            closure_cells.push(ClosureCellProof {
                cell: cell.unbind(),
                contents,
                behavior,
            });
        }
    }
    let defaults = value.getattr("__defaults__")?;
    let default_items = if defaults.is_none() {
        None
    } else {
        Some(sequence_proof_inner(py, &defaults, visited)?)
    };
    let kwdefaults = value.getattr("__kwdefaults__")?;
    let kwdefault_items = if kwdefaults.is_none() {
        None
    } else {
        Some(mapping_proof_inner(py, &kwdefaults, visited)?)
    };
    Ok(CallableProof {
        function: value.clone().unbind(),
        code: value.getattr("__code__")?.unbind(),
        default_items,
        kwdefaults: kwdefaults.unbind(),
        kwdefault_items,
        #[cfg(not(PyPy))]
        closure: closure.unbind(),
        closure_cells,
        attributes: mapping_proof_inner(py, &value.getattr("__dict__")?, visited)?,
        annotations: mapping_proof_inner(py, &value.getattr("__annotations__")?, visited)?,
    })
}

fn callable_proof_is_pristine(py: Python<'_>, proof: &CallableProof) -> PyResult<bool> {
    let function = proof.function.bind(py);
    if !same_object(py, &function.getattr("__code__")?, proof.code.bind(py))? {
        return Ok(false);
    }
    let defaults = function.getattr("__defaults__")?;
    if !same_object(
        py,
        &function.getattr("__kwdefaults__")?,
        proof.kwdefaults.bind(py),
    )? {
        return Ok(false);
    }
    #[cfg(not(PyPy))]
    if !same_object(
        py,
        &function.getattr("__closure__")?,
        proof.closure.bind(py),
    )? {
        return Ok(false);
    }
    if !mapping_proof_is_pristine(py, &function.getattr("__dict__")?, &proof.attributes)? {
        return Ok(false);
    }
    if !mapping_proof_is_pristine(
        py,
        &function.getattr("__annotations__")?,
        &proof.annotations,
    )? {
        return Ok(false);
    }
    if let Some(expected) = &proof.kwdefault_items
        && !mapping_proof_is_pristine(py, &function.getattr("__kwdefaults__")?, expected)?
    {
        return Ok(false);
    }
    match &proof.default_items {
        Some(expected) if !sequence_attribute_is_pristine(py, &defaults, expected)? => {
            return Ok(false);
        }
        None if !defaults.is_none() => return Ok(false),
        _ => {}
    }
    let closure = function.getattr("__closure__")?;
    if closure.is_none() {
        return Ok(proof.closure_cells.is_empty());
    }
    let current = closure.try_iter()?.collect::<PyResult<Vec<_>>>()?;
    if current.len() != proof.closure_cells.len() {
        return Ok(false);
    }
    for (cell, expected) in current.iter().zip(&proof.closure_cells) {
        if !same_object(py, cell, expected.cell.bind(py))? {
            return Ok(false);
        }
        let contents = cell.getattr("cell_contents").ok();
        match (contents, &expected.contents) {
            (None, None) => {}
            (Some(contents), Some(expected)) if same_object(py, &contents, expected.bind(py))? => {}
            _ => return Ok(false),
        }
        if let Some(behavior) = &expected.behavior
            && !behavior_proof_is_pristine(py, behavior.object.bind(py), behavior)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn dict_proof_inner(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    visited: &mut HashSet<usize>,
) -> PyResult<DictProof> {
    let items = dict_snapshot(value)?;
    let behaviors = items
        .iter()
        .map(|(_, item)| behavior_proof_inner(py, item.bind(py), visited))
        .collect::<PyResult<Vec<_>>>()?;
    Ok(DictProof {
        items,
        behaviors: behaviors.into(),
    })
}

fn dict_proof(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<DictProof> {
    dict_proof_inner(py, value, &mut HashSet::new())
}

fn dict_proof_is_pristine(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    proof: &DictProof,
) -> PyResult<bool> {
    if !exact_dict_snapshot(py, value, &proof.items)? {
        return Ok(false);
    }
    proof.behaviors.are_pristine(py)
}

fn class_dict_proof_is_pristine(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    proof: &DictProof,
) -> PyResult<bool> {
    // CPython may memoize an empty `__slotnames__` or `__annotations__`
    // cache on an otherwise unchanged class. Neither carries callable
    // authority, but any non-empty value remains a failed admission. PyPy's
    // ABC caches also mutate during ordinary `isinstance` checks.
    let length = value.len()?;
    if length != proof.items.len() && length != proof.items.len() + 1 {
        return Ok(false);
    }
    if length == proof.items.len() + 1 {
        let records = |expected: &str| {
            proof
                .items
                .iter()
                .any(|(name, _)| name.bind(py).to_str().is_ok_and(|name| name == expected))
        };
        let proof_has_slotnames = records("__slotnames__");
        let proof_has_annotations = records("__annotations__");
        let extra_cache_is_pristine = !proof_has_slotnames
            && match value.get_item("__slotnames__") {
                Ok(slotnames)
                    if slotnames
                        .cast_exact::<PyList>()
                        .is_ok_and(|items| items.is_empty()) =>
                {
                    true
                }
                _ => false,
            }
            || !proof_has_annotations
                && match value.get_item("__annotations__") {
                    Ok(annotations)
                        if annotations
                            .cast_exact::<PyDict>()
                            .is_ok_and(|items| items.is_empty()) =>
                    {
                        true
                    }
                    _ => false,
                };
        if !extra_cache_is_pristine {
            return Ok(false);
        }
    }
    for (name, original) in &proof.items {
        let Ok(current) = value.get_item(name) else {
            return Ok(false);
        };
        if cfg!(PyPy)
            && matches!(
                name.bind(py).to_str()?,
                "_abc_cache" | "_abc_negative_cache" | "_abc_negative_cache_version"
            )
        {
            continue;
        }
        if !same_object(py, &current, original.bind(py))? {
            return Ok(false);
        }
    }
    proof.behaviors.are_pristine(py)
}

fn sequence_proof_inner(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    visited: &mut HashSet<usize>,
) -> PyResult<SequenceProof> {
    let items = value
        .try_iter()?
        .map(|item| item.map(Bound::unbind))
        .collect::<PyResult<Vec<_>>>()?;
    let behaviors = items
        .iter()
        .map(|item| behavior_proof_inner(py, item.bind(py), visited))
        .collect::<PyResult<Vec<_>>>()?;
    Ok(SequenceProof {
        #[cfg(not(PyPy))]
        sequence: value.clone().unbind(),
        items,
        behaviors: behaviors.into(),
    })
}

/// Whether `value` is a built-in constant or container without attributes that
/// could change what it does.
fn is_plain_value(value: &Bound<'_, PyAny>) -> bool {
    value.is_none()
        || value.is_exact_instance_of::<PyString>()
        || value.is_exact_instance_of::<PyInt>()
        || value.is_exact_instance_of::<PyBool>()
        || value.is_exact_instance_of::<PyDict>()
        || value.is_exact_instance_of::<PyTuple>()
}

/// Whether `value` is a type whose attributes cannot be rebound: a static type,
/// or a heap type carrying `Py_TPFLAGS_IMMUTABLETYPE`.
fn is_immutable_type(value: &Bound<'_, PyAny>) -> bool {
    let py = value.py();
    const IMMUTABLE_TYPE: u64 = 1 << 8;
    const HEAP_TYPE: u64 = 1 << 9;
    value.cast::<PyType>().is_ok_and(|class| {
        class
            .getattr(intern!(py, "__flags__"))
            .and_then(|flags| flags.extract::<u64>())
            .is_ok_and(|flags| flags & IMMUTABLE_TYPE != 0 || flags & HEAP_TYPE == 0)
    })
}

/// Classes already verified by the admission walk running on this thread.
///
/// Many recorded proofs share base classes. The walk only reads dictionaries,
/// so no Python code can run and rebind an attribute between two visits; one
/// visit per walk is as strong as many.
struct WalkMemo;

type IdentitySet = HashSet<usize, BuildHasherDefault<IdentityHasher>>;

/// Spreads an object's address, which no caller chooses.
#[derive(Default)]
struct IdentityHasher(u64);

impl Hasher for IdentityHasher {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_usize(usize::from(*byte));
        }
    }

    fn write_usize(&mut self, value: usize) {
        self.0 = (self.0 ^ value as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 ^= self.0 >> 32;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

thread_local! {
    static WALKED_CLASSES: RefCell<Option<IdentitySet>> = const { RefCell::new(None) };
}

impl WalkMemo {
    /// Start a walk, or do nothing in strict mode, which revisits every proof.
    fn begin() -> Self {
        WALKED_CLASSES.with_borrow_mut(|walked| {
            *walked = (!strict_admission())
                .then(|| IdentitySet::with_capacity_and_hasher(64, Default::default()));
        });
        Self
    }

    /// Whether `class` still needs a visit in the current walk.
    fn needs_visit(class: &Bound<'_, PyAny>) -> bool {
        WALKED_CLASSES.with_borrow_mut(|walked| {
            walked
                .as_mut()
                .is_none_or(|walked| walked.insert(object_identity(class)))
        })
    }
}

impl Drop for WalkMemo {
    fn drop(&mut self) {
        WALKED_CLASSES.with_borrow_mut(|walked| *walked = None);
    }
}

fn behavior_proof_inner(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    visited: &mut HashSet<usize>,
) -> PyResult<BehaviorProof> {
    if is_plain_value(value) {
        // It has no members to record, and its container compares its identity.
        return Ok(BehaviorProof {
            object: value.clone().unbind(),
            details: None,
        });
    }
    if !visited.insert(object_identity(value)) {
        return Ok(BehaviorProof {
            object: value.clone().unbind(),
            details: None,
        });
    }
    static PROOF_TYPES: PyOnceLock<(Py<PyAny>, Py<PyAny>)> = PyOnceLock::new();
    let (function_type, partial_type) =
        PROOF_TYPES.get_or_try_init(py, || -> PyResult<(Py<PyAny>, Py<PyAny>)> {
            Ok((
                PyModule::import(py, "types")?
                    .getattr(intern!(py, "FunctionType"))?
                    .unbind(),
                PyModule::import(py, "functools")?
                    .getattr(intern!(py, "partial"))?
                    .unbind(),
            ))
        })?;
    let details = if is_immutable_type(value) {
        // Its attributes cannot be rebound, so the identity proves everything.
        None
    } else if value.is_instance(function_type.bind(py))? {
        Some(BehaviorDetails::Function(callable_proof(
            py, value, visited,
        )?))
    } else if value.is_instance(partial_type.bind(py))? {
        let function = Box::new(behavior_proof_inner(
            py,
            &value.getattr(intern!(py, "func"))?,
            visited,
        )?);
        let arguments = sequence_proof_inner(py, &value.getattr(intern!(py, "args"))?, visited)?;
        let keywords = value.getattr(intern!(py, "keywords"))?;
        let keywords = (!keywords.is_none())
            .then(|| mapping_proof_inner(py, &keywords, visited))
            .transpose()?;
        Some(BehaviorDetails::Partial {
            function,
            arguments,
            keywords,
        })
    } else if value.is_instance_of::<PyType>() {
        let bases = sequence_proof_inner(py, &value.getattr(intern!(py, "__bases__"))?, visited)?;
        let dictionary = dict_proof_inner(py, &value.getattr(intern!(py, "__dict__"))?, visited)?;
        Some(BehaviorDetails::Class(Box::new(ClassProof {
            dictionary,
            bases,
        })))
    } else {
        let mut members = Vec::new();
        for name in ["__func__", "fget", "fset", "fdel"] {
            // Most values have none of these, and raising for each is slow.
            if let Ok(Some(member)) = value.getattr_opt(name)
                && !member.is_none()
            {
                members.push((name.to_owned(), behavior_proof_inner(py, &member, visited)?));
            }
        }
        if !members.is_empty() {
            Some(BehaviorDetails::Descriptor(members))
        } else {
            None
        }
    };
    Ok(BehaviorProof {
        object: value.clone().unbind(),
        details,
    })
}

fn behavior_proof(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<BehaviorProof> {
    behavior_proof_inner(py, value, &mut HashSet::new())
}

/// Prove a manager's or container's class, reusing an earlier proof that still
/// holds.
///
/// Every adapter brings a new manager of the same classes. Recording a class
/// visits everything it can reach; checking the record costs a fraction of that
/// and establishes the same facts.
fn shared_class_behavior(py: Python<'_>, class: &Bound<'_, PyAny>) -> PyResult<Arc<BehaviorProof>> {
    static SHARED: Mutex<Vec<Arc<BehaviorProof>>> = Mutex::new(Vec::new());
    const LIMIT: usize = 8;
    let lock = || {
        SHARED
            .lock()
            .map_err(|_| PyRuntimeError::new_err("class proof table lock poisoned"))
    };
    let recorded = lock()?
        .iter()
        .find(|proof| proof.object.bind(py).is(class))
        .map(Arc::clone);
    if let Some(recorded) = &recorded
        && behavior_proof_is_pristine(py, class, recorded)?
    {
        return Ok(Arc::clone(recorded));
    }
    let proof = Arc::new(behavior_proof(py, class)?);
    let retired = {
        let mut shared = lock()?;
        let mut retired = shared
            .extract_if(.., |known| known.object.bind(py).is(class))
            .collect::<Vec<_>>();
        if shared.len() >= LIMIT {
            retired.push(shared.remove(0));
        }
        shared.push(Arc::clone(&proof));
        retired
    };
    // Dropping a proof can run Python finalizers, so it waits for the lock.
    drop(retired);
    Ok(proof)
}

fn sequence_contents_are_pristine(
    py: Python<'_>,
    sequence: &Bound<'_, PyAny>,
    proof: &SequenceProof,
) -> PyResult<bool> {
    // The caller compared the sequence itself, and a tuple cannot change.
    if cfg!(PyPy) || !sequence.is_exact_instance_of::<PyTuple>() {
        let items = sequence.try_iter()?.collect::<PyResult<Vec<_>>>()?;
        if items.len() != proof.items.len() {
            return Ok(false);
        }
        for (item, expected) in items.iter().zip(&proof.items) {
            if !same_object(py, item, expected.bind(py))? {
                return Ok(false);
            }
        }
    }
    proof.behaviors.are_pristine(py)
}

fn sequence_attribute_is_pristine(
    py: Python<'_>,
    sequence: &Bound<'_, PyAny>,
    proof: &SequenceProof,
) -> PyResult<bool> {
    #[cfg(not(PyPy))]
    if !same_object(py, sequence, proof.sequence.bind(py))? {
        return Ok(false);
    }
    sequence_contents_are_pristine(py, sequence, proof)
}

fn behavior_proof_is_pristine(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    proof: &BehaviorProof,
) -> PyResult<bool> {
    if !same_object(py, value, proof.object.bind(py))? {
        return Ok(false);
    }
    match &proof.details {
        Some(details) if details.is_settled_by_identity() && !strict_admission() => Ok(true),
        Some(BehaviorDetails::Function(callable)) => callable_proof_is_pristine(py, callable),
        Some(BehaviorDetails::Class(_)) if !WalkMemo::needs_visit(value) => Ok(true),
        Some(BehaviorDetails::Class(class_proof)) => {
            if !sequence_attribute_is_pristine(
                py,
                &value.getattr(intern!(py, "__bases__"))?,
                &class_proof.bases,
            )? {
                return Ok(false);
            }
            if !class_dict_proof_is_pristine(
                py,
                &value.getattr(intern!(py, "__dict__"))?,
                &class_proof.dictionary,
            )? {
                return Ok(false);
            }
            Ok(true)
        }
        Some(BehaviorDetails::Partial {
            function,
            arguments,
            keywords,
        }) => {
            if !behavior_proof_is_pristine(py, &value.getattr(intern!(py, "func"))?, function)?
                || !sequence_attribute_is_pristine(
                    py,
                    &value.getattr(intern!(py, "args"))?,
                    arguments,
                )?
            {
                return Ok(false);
            }
            let current = value.getattr(intern!(py, "keywords"))?;
            match keywords {
                Some(keywords) => mapping_proof_is_pristine(py, &current, keywords),
                None => Ok(current.is_none()),
            }
        }
        Some(BehaviorDetails::Descriptor(members)) => {
            for (name, behavior) in members {
                if !behavior_proof_is_pristine(py, &value.getattr(name.as_str())?, behavior)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Some(BehaviorDetails::Mapping(mapping)) => mapping_proof_is_pristine(py, value, mapping),
        None => Ok(true),
    }
}

fn retry_state(py: Python<'_>) -> PyResult<&RetryStateGuard> {
    RETRY_STATE.get_or_try_init(py, || initialize_retry_state(py))
}

fn retry_count(retry: &Bound<'_, PyAny>, name: &str) -> PyResult<Option<RetryCount>> {
    let value = retry.getattr(name)?;
    if value.is_none() {
        return Ok(Some(RetryCount::Unlimited));
    }
    if value.is_exact_instance_of::<PyBool>() {
        return value.extract::<bool>().map(RetryCount::Boolean).map(Some);
    }
    if !value.is_exact_instance_of::<PyInt>() {
        return Ok(None);
    }
    Ok(match value.extract::<i64>() {
        Ok(value) if value >= 0 => u32::try_from(value).ok().map(RetryCount::Limited),
        _ => None,
    })
}

fn exact_bool(value: Bound<'_, PyAny>) -> PyResult<Option<bool>> {
    if !value.is_exact_instance_of::<PyBool>() {
        return Ok(None);
    }
    value.extract::<bool>().map(Some)
}

fn nonnegative_float(value: Bound<'_, PyAny>) -> PyResult<Option<f64>> {
    if value.is_exact_instance_of::<PyBool>() {
        return Ok(None);
    }
    let Ok(value) = value.extract::<f64>() else {
        return Ok(None);
    };
    Ok((value.is_finite() && value >= 0.0).then_some(value))
}

fn string_set(value: Bound<'_, PyAny>) -> PyResult<Option<Option<Vec<String>>>> {
    if value.is_none() {
        return Ok(Some(None));
    }
    if !value.is_exact_instance_of::<PyTuple>()
        && !value.is_exact_instance_of::<PyList>()
        && !value.is_exact_instance_of::<PySet>()
        && !value.is_exact_instance_of::<PyFrozenSet>()
    {
        return Ok(None);
    }
    let Ok(iterator) = value.try_iter() else {
        return Ok(None);
    };
    let mut methods = Vec::new();
    for item in iterator {
        let item = item?;
        if !item.is_exact_instance_of::<PyString>() {
            return Ok(None);
        }
        methods.push(item.extract::<String>()?);
    }
    Ok(Some(Some(methods)))
}

fn status_set(value: Bound<'_, PyAny>) -> PyResult<Option<Vec<u16>>> {
    if !value.is_exact_instance_of::<PyTuple>()
        && !value.is_exact_instance_of::<PyList>()
        && !value.is_exact_instance_of::<PySet>()
        && !value.is_exact_instance_of::<PyFrozenSet>()
    {
        return Ok(None);
    }
    let Ok(iterator) = value.try_iter() else {
        return Ok(None);
    };
    let mut statuses = Vec::new();
    for item in iterator {
        let item = item?;
        if !item.is_exact_instance_of::<PyInt>() || item.is_exact_instance_of::<PyBool>() {
            return Ok(None);
        }
        let Ok(status) = item.extract::<u16>() else {
            return Ok(None);
        };
        statuses.push(status);
    }
    Ok(Some(statuses))
}

fn history_snapshot(
    value: Bound<'_, PyAny>,
    history_type: &Bound<'_, PyAny>,
) -> PyResult<Result<Vec<HistorySnapshot>, String>> {
    let py = value.py();
    if !value.is_exact_instance_of::<PyTuple>() {
        return Ok(Err("history is not an exact tuple".to_owned()));
    }
    let iterator = value.try_iter()?;
    let mut history = Vec::new();
    for item in iterator {
        let item = item?;
        if !item.get_type().as_any().is(history_type) {
            return Ok(Err("history contains an unsupported row".to_owned()));
        }
        let Ok(error) = item.getattr(intern!(py, "error")) else {
            return Ok(Err("history row has an unsupported shape".to_owned()));
        };
        if !error.is_none() {
            return Ok(Err("history contains a Python error object".to_owned()));
        }
        let Ok(method) = item
            .getattr(intern!(py, "method"))
            .and_then(|value| value.extract::<String>())
        else {
            return Ok(Err("history row method is unsupported".to_owned()));
        };
        let Ok(url) = item
            .getattr(intern!(py, "url"))
            .and_then(|value| value.extract::<String>())
        else {
            return Ok(Err("history row URL is unsupported".to_owned()));
        };
        let Ok(status) = item.getattr(intern!(py, "status")) else {
            return Ok(Err("history row status is unsupported".to_owned()));
        };
        let status = if status.is_none() {
            None
        } else {
            let Ok(status) = status.extract::<u16>() else {
                return Ok(Err("history row status is unsupported".to_owned()));
            };
            Some(status)
        };
        let Ok(redirect) = item.getattr(intern!(py, "redirect_location")) else {
            return Ok(Err("history row redirect is unsupported".to_owned()));
        };
        let redirect_location = if redirect.is_none() {
            None
        } else {
            let Ok(redirect) = redirect.extract::<String>() else {
                return Ok(Err("history row redirect is unsupported".to_owned()));
            };
            Some(redirect)
        };
        history.push(HistorySnapshot {
            method,
            url,
            status,
            redirect_location,
        });
    }
    Ok(Ok(history))
}

fn counter_value(py: Python<'_>, count: RetryCount) -> PyResult<Py<PyAny>> {
    match count {
        RetryCount::Unlimited => Ok(py.None()),
        RetryCount::Boolean(value) => Ok(value.into_pyobject(py)?.to_owned().into_any().unbind()),
        RetryCount::Limited(value) => Ok(value.into_pyobject(py)?.into_any().unbind()),
    }
}

fn methods_for_record(methods: &MethodSet) -> Vec<String> {
    methods.iter().map(str::to_owned).collect()
}

fn statuses_for_record(statuses: &StatusSet) -> Vec<u16> {
    statuses.iter().collect()
}

struct NativeSendInput {
    method: Method,
    method_name: String,
    url: String,
    urllib3_url: String,
    headers: HeaderMap,
    header_names: Vec<String>,
    body: Option<Vec<u8>>,
    timeout: Timeout,
    tls: TlsConfig,
    proxy: Option<Proxy>,
    selected_proxy: Option<String>,
    pool_key: String,
    pool_maxsize: usize,
    pool_connections: usize,
    pool_block: bool,
    retry: Arc<RetrySnapshot>,
}

#[derive(Clone, Copy)]
struct ProxyManagerConfiguration {
    pool_connections: usize,
    pool_maxsize: usize,
    pool_block: bool,
}

impl From<&NativeSendInput> for ProxyManagerConfiguration {
    fn from(input: &NativeSendInput) -> Self {
        Self {
            pool_connections: input.pool_connections,
            pool_maxsize: input.pool_maxsize,
            pool_block: input.pool_block,
        }
    }
}

fn initialize_adapter_state(py: Python<'_>) -> PyResult<AdapterState> {
    let adapters = PyModule::import(py, "requests.adapters")?;
    let adapter_type = adapters.getattr("HTTPAdapter")?;
    let send = adapter_type.getattr("send")?;
    let send_globals = send.getattr("__globals__")?.cast_into::<PyDict>()?;
    let send_builtins = crate::function_builtins_dict(&send)?;
    let prepared_request_type =
        PyModule::import(py, "requests.models")?.getattr("PreparedRequest")?;
    let methods = [
        "__getattribute__",
        "__setstate__",
        "send",
        "close",
        "build_response",
        "get_connection_with_tls_context",
        "cert_verify",
        "request_url",
        "add_headers",
        "proxy_headers",
        "proxy_manager_for",
        "build_connection_pool_key_attributes",
    ]
    .into_iter()
    .map(|name| {
        adapter_type.getattr(name).and_then(|value| {
            behavior_proof(py, &value).map(|proof| (PyString::intern(py, name).unbind(), proof))
        })
    })
    .collect::<PyResult<Vec<_>>>()?;
    let globals = [
        "PoolManager",
        "proxy_from_url",
        "TimeoutSauce",
        "parse_url",
        "Retry",
        "_basic_auth_str",
        "extract_cookies_to_jar",
        "Response",
        "CaseInsensitiveDict",
        "get_auth_from_url",
        "get_encoding_from_headers",
        "prepend_scheme_if_needed",
        "select_proxy",
        "urldefragauth",
        "DEFAULT_CA_BUNDLE_PATH",
        "SOCKSProxyManager",
    ]
    .into_iter()
    .map(|name| {
        adapters.getattr(name).and_then(|value| {
            behavior_proof(py, &value).map(|proof| (PyString::intern(py, name).unbind(), proof))
        })
    })
    .collect::<PyResult<Vec<_>>>()?;
    let utils_globals = adapters
        .getattr("urldefragauth")?
        .getattr("__globals__")?
        .cast_into::<PyDict>()?;
    let parse_globals = PyModule::import(py, "urllib.parse")?.dict();
    let mut url_helper_dependencies = Vec::new();
    for (dictionary, names) in [
        (&utils_globals, &["urlparse", "urlunparse"][..]),
        (
            &parse_globals,
            &[
                "urlparse",
                "urlunparse",
                "urlsplit",
                "urlunsplit",
                "_urlparse",
                "_urlsplit",
                "_urlunsplit",
                "_coerce_args",
                "_splitparams",
                "_splitnetloc",
                "_checknetloc",
                "_check_bracketed_netloc",
                "_check_bracketed_host",
                "_noop",
                "_decode_args",
                "_encode_result",
                "ParseResult",
                "SplitResult",
                "scheme_chars",
                "_WHATWG_C0_CONTROL_OR_SPACE",
            ][..],
        ),
    ] {
        for &name in names {
            if let Some(value) = dictionary.get_item(name)? {
                url_helper_dependencies.push((
                    dictionary.clone().unbind(),
                    PyString::intern(py, name).unbind(),
                    behavior_proof(py, &value)?,
                ));
            }
        }
    }
    if let Some(split) = parse_globals.get_item("urlsplit")?
        && let Ok(dictionary) = split
            .getattr("__dict__")
            .and_then(|value| value.cast_into::<PyDict>().map_err(Into::into))
        && let Some(wrapped) = dictionary.get_item("__wrapped__")?
    {
        url_helper_dependencies.push((
            dictionary.unbind(),
            intern!(py, "__wrapped__").clone().unbind(),
            behavior_proof(py, &wrapped)?,
        ));
    }
    let mut url_helper_sequences = Vec::new();
    for name in ["uses_params", "uses_netloc", "_UNSAFE_URL_BYTES_TO_REMOVE"] {
        if let Some(value) = parse_globals.get_item(name)? {
            url_helper_sequences.push((
                PyString::intern(py, name).unbind(),
                sequence_proof_inner(py, &value, &mut HashSet::new())?,
            ));
        }
    }
    let poolmanager_type = adapters.getattr("PoolManager")?;
    let poolmanager_module = PyModule::import(py, "urllib3.poolmanager")?;
    let poolmanager_behavior = behavior_proof(py, &poolmanager_type)?;
    let construction = PyDict::new(py);
    construction.set_item("num_pools", 1)?;
    construction.set_item("maxsize", 1)?;
    construction.set_item("block", false)?;
    let built_manager = poolmanager_type.call((), Some(&construction))?;
    let built_pools = built_manager.getattr("pools")?;
    let manager_shape = object_shape(&built_manager)?;
    let pools_behavior = behavior_proof(py, built_pools.get_type().as_any())?;
    let pools_shape = object_shape(&built_pools)?;
    let proxy_manager_behavior = behavior_proof(py, &poolmanager_module.getattr("ProxyManager")?)?;
    let socks_manager = adapters.getattr("SOCKSProxyManager")?;
    let socks_manager_behavior = behavior_proof(py, &socks_manager)?;
    let http_pool_classes_by_scheme =
        routing_mapping_proof(&poolmanager_module.getattr("pool_classes_by_scheme")?)?;
    let socks_pool_classes_by_scheme = socks_manager
        .getattr("pool_classes_by_scheme")
        .ok()
        .map(|mapping| routing_mapping_proof(&mapping))
        .transpose()?;
    let key_fn_by_scheme = routing_mapping_proof(&poolmanager_module.getattr("key_fn_by_scheme")?)?;
    let prepared_getattribute = prepared_request_type.getattr("__getattribute__")?.unbind();
    let exception_globals = [
        "LocationValueError",
        "InvalidURL",
        "ProtocolError",
        "OSError",
        "MaxRetryError",
        "ConnectTimeoutError",
        "NewConnectionError",
        "ConnectTimeout",
        "ResponseError",
        "RetryError",
        "_ProxyError",
        "ProxyError",
        "_SSLError",
        "SSLError",
        "ClosedPoolError",
        "_HTTPError",
        "ReadTimeoutError",
        "ReadTimeout",
        "_InvalidHeader",
        "InvalidHeader",
        "ConnectionError",
        "isinstance",
    ]
    .into_iter()
    .map(|name| {
        let (location, value) = match send_globals.get_item(name)? {
            Some(value) => (GlobalLocation::Module, value),
            None => (
                GlobalLocation::Builtins,
                send_builtins
                    .get_item(name)?
                    .ok_or_else(|| PyNameError::new_err(format!("name '{name}' is not defined")))?,
            ),
        };
        Ok(AdapterGlobalProof {
            name: PyString::intern(py, name).unbind(),
            location,
            behavior: behavior_proof(py, &value)?,
            value: value.unbind(),
        })
    })
    .collect::<PyResult<Vec<_>>>()?;
    Ok(AdapterState {
        adapters_module: adapters.into_any().unbind(),
        adapter_type: adapter_type.unbind(),
        prepared_request_type: prepared_request_type.unbind(),
        prepared_getattribute,
        poolmanager_type: poolmanager_type.unbind(),
        poolmanager_behavior,
        manager_shape,
        pools_behavior,
        pools_shape,
        poolmanager_module: poolmanager_module.into_any().unbind(),
        proxy_manager_behavior,
        socks_manager_behavior,
        http_pool_classes_by_scheme,
        socks_pool_classes_by_scheme,
        key_fn_by_scheme,
        methods,
        globals,
        url_helper_dependencies,
        url_helper_sequences,
        send_globals: send_globals.unbind(),
        send_builtins: send_builtins.unbind(),
        parse_globals: parse_globals.unbind(),
        exception_globals,
    })
}

fn adapter_state(py: Python<'_>) -> PyResult<&AdapterState> {
    ADAPTER_STATE.get_or_try_init(py, || initialize_adapter_state(py))
}

/// Environment switch selecting the exhaustive per-request admission walk.
pub(crate) const STRICT_ADMISSION_ENV: &str = "REQUESTS_NATIVE_STRICT_ADMISSION";

static STRICT_ADMISSION: AtomicBool = AtomicBool::new(false);
static STRICT_ADMISSION_READY: AtomicBool = AtomicBool::new(false);

/// Whether each native send also re-proves the internals of every function it
/// depends on.
///
/// Both modes compare the identity of every class attribute, module global,
/// mapping entry and instance attribute the native path depends on. The strict
/// mode additionally proves that no function or descriptor among them was
/// mutated in place (`__code__`, defaults, closure cells, annotations), and
/// repeats the walk at the start of admission. It is selected by
/// `REQUESTS_NATIVE_STRICT_ADMISSION` or the private
/// `_set_strict_admission_trial` switch.
pub(crate) fn strict_admission() -> bool {
    if !STRICT_ADMISSION_READY.load(Ordering::Acquire) {
        let enabled = std::env::var_os(STRICT_ADMISSION_ENV).is_some_and(|value| {
            matches!(
                value.to_string_lossy().as_ref(),
                "1" | "true" | "TRUE" | "True" | "yes" | "on"
            )
        });
        STRICT_ADMISSION.store(enabled, Ordering::Release);
        STRICT_ADMISSION_READY.store(true, Ordering::Release);
    }
    STRICT_ADMISSION.load(Ordering::Acquire)
}

/// Private admission-mode probe for compatibility tests.
#[pyfunction]
fn _strict_admission_trial() -> bool {
    strict_admission()
}

/// Private admission-mode switch for compatibility tests.
#[pyfunction]
fn _set_strict_admission_trial(enabled: bool) {
    STRICT_ADMISSION.store(enabled, Ordering::Release);
    STRICT_ADMISSION_READY.store(true, Ordering::Release);
}

fn adapter_types_are_exact(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    request: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    let state = adapter_state(py)?;
    let request_type = state.prepared_request_type.bind(py);
    Ok(adapter.get_type().as_any().is(state.adapter_type.bind(py))
        && request.get_type().as_any().is(request_type)
        && request_type
            .getattr("__getattribute__")?
            .is(state.prepared_getattribute.bind(py)))
}

fn adapter_identity_is_pristine(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    request: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    let state = adapter_state(py)?;
    for (dictionary, name, proof) in &state.url_helper_dependencies {
        let Some(current) = dictionary.bind(py).get_item(name)? else {
            return Ok(false);
        };
        if !behavior_proof_is_pristine(py, &current, proof)? {
            return Ok(false);
        }
    }
    let parse_globals = state.parse_globals.bind(py);
    for (name, proof) in &state.url_helper_sequences {
        let Some(current) = parse_globals.get_item(name)? else {
            return Ok(false);
        };
        if !(current.is_exact_instance_of::<PyList>() || current.is_exact_instance_of::<PyTuple>())
            || !sequence_attribute_is_pristine(py, &current, proof)?
        {
            return Ok(false);
        }
    }
    let adapter_type = state.adapter_type.bind(py);
    if !adapter.get_type().as_any().is(adapter_type)
        || !request
            .get_type()
            .as_any()
            .is(state.prepared_request_type.bind(py))
    {
        return Ok(false);
    }
    let adapter_dict = adapter.getattr(intern!(py, "__dict__"))?;
    let Ok(adapter_dict) = adapter_dict.cast::<PyDict>() else {
        return Ok(false);
    };
    if state
        .methods
        .iter()
        .any(|(name, _)| adapter_dict.contains(name).unwrap_or(true))
    {
        return Ok(false);
    }
    let request_type = state.prepared_request_type.bind(py);
    if !request_type
        .getattr(intern!(py, "__getattribute__"))?
        .is(state.prepared_getattribute.bind(py))
    {
        return Ok(false);
    }
    for (name, proof) in &state.methods {
        if !behavior_proof_is_pristine(py, &adapter_type.getattr(name)?, proof)? {
            return Ok(false);
        }
    }
    let module = state.adapters_module.bind(py);
    let socks_name = intern!(py, "SOCKSProxyManager");
    for (name, proof) in &state.globals {
        let current = match module.getattr(name) {
            Ok(current) => current,
            Err(_) if name.is(socks_name) => return Ok(false),
            Err(error) => return Err(error),
        };
        if name.is(socks_name) {
            if !matches!(behavior_proof_is_pristine(py, &current, proof), Ok(true)) {
                return Ok(false);
            }
        } else if !behavior_proof_is_pristine(py, &current, proof)? {
            return Ok(false);
        }
    }
    let send = adapter_type.getattr(intern!(py, "send"))?;
    if !send
        .getattr(intern!(py, "__globals__"))?
        .is(state.send_globals.bind(py))
        || !crate::function_builtins_dict(&send)?.is(state.send_builtins.bind(py))
    {
        return Ok(false);
    }
    let module_dictionary = state.send_globals.bind(py);
    let builtins = state.send_builtins.bind(py);
    for proof in &state.exception_globals {
        let current = match proof.location {
            GlobalLocation::Module => module_dictionary.get_item(&proof.name)?,
            GlobalLocation::Builtins if module_dictionary.contains(&proof.name)? => {
                return Ok(false);
            }
            GlobalLocation::Builtins => builtins.get_item(&proof.name)?,
        };
        let Some(current) = current else {
            return Ok(false);
        };
        if !current.is(proof.value.bind(py))
            || !behavior_proof_is_pristine(py, &current, &proof.behavior)?
        {
            return Ok(false);
        }
    }
    let poolmanager_module = state.poolmanager_module.bind(py);
    if !module_is_current(
        py,
        intern!(py, "urllib3.poolmanager"),
        &state.poolmanager_module,
    )? || !behavior_proof_is_pristine(
        py,
        &poolmanager_module.getattr(intern!(py, "ProxyManager"))?,
        &state.proxy_manager_behavior,
    )? {
        return Ok(false);
    }
    let Ok(socks_manager) = module.getattr(socks_name) else {
        return Ok(false);
    };
    if !matches!(
        behavior_proof_is_pristine(py, &socks_manager, &state.socks_manager_behavior),
        Ok(true)
    ) {
        return Ok(false);
    }
    canonical_routing_sources_are_pristine(py, state, poolmanager_module, module)
}

fn exact_usize(value: Bound<'_, PyAny>) -> Option<usize> {
    if !value.is_exact_instance_of::<PyInt>() || value.is_exact_instance_of::<PyBool>() {
        return None;
    }
    value.extract::<usize>().ok()
}

fn duration_value(value: &Bound<'_, PyAny>) -> PyResult<Option<Option<Duration>>> {
    if value.is_none() {
        return Ok(Some(None));
    }
    if value.is_exact_instance_of::<PyBool>()
        || (!value.is_exact_instance_of::<PyInt>() && !value.is_exact_instance_of::<PyFloat>())
    {
        return Ok(None);
    }
    let Ok(seconds) = value.extract::<f64>() else {
        return Ok(None);
    };
    if !seconds.is_finite() || seconds <= 0.0 {
        return Ok(None);
    }
    Ok(Duration::try_from_secs_f64(seconds).ok().map(Some))
}

fn timeout_value(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<Option<Timeout>> {
    if value.is_none()
        || value.is_exact_instance_of::<PyInt>()
        || value.is_exact_instance_of::<PyFloat>()
    {
        let Some(duration) = duration_value(value)? else {
            return Ok(None);
        };
        return Ok(Some(Timeout {
            connect: duration,
            read: duration,
            total: None,
        }));
    }
    if value.is_exact_instance_of::<PyTuple>() {
        let tuple = value.cast::<PyTuple>()?;
        if tuple.len() != 2 {
            return Ok(None);
        }
        let Some(connect) = duration_value(&tuple.get_item(0)?)? else {
            return Ok(None);
        };
        let Some(read) = duration_value(&tuple.get_item(1)?)? else {
            return Ok(None);
        };
        return Ok(Some(Timeout {
            connect,
            read,
            total: None,
        }));
    }
    let timeout_type = adapter_state(py)?
        .adapters_module
        .bind(py)
        .getattr(intern!(py, "TimeoutSauce"))?;
    if !value.get_type().as_any().is(&timeout_type) {
        return Ok(None);
    }
    if !value.getattr(intern!(py, "total"))?.is_none() {
        return Ok(None);
    }
    let connect = value.getattr(intern!(py, "connect_timeout"))?;
    let read = value.getattr(intern!(py, "read_timeout"))?;
    let Some(connect) = duration_value(&connect)? else {
        return Ok(None);
    };
    let Some(read) = duration_value(&read)? else {
        return Ok(None);
    };
    Ok(Some(Timeout {
        connect,
        read,
        total: None,
    }))
}

fn tls_value(
    py: Python<'_>,
    verify: &Bound<'_, PyAny>,
    cert: &Bound<'_, PyAny>,
) -> PyResult<Option<TlsConfig>> {
    let roots = if verify.is_exact_instance_of::<PyBool>() {
        if verify.extract::<bool>()? {
            let bundle = adapter_state(py)?
                .adapters_module
                .bind(py)
                .getattr(intern!(py, "DEFAULT_CA_BUNDLE_PATH"))?;
            if !bundle.is_exact_instance_of::<PyString>() {
                return Ok(None);
            }
            CertificateSource::PemBundle(PathBuf::from(bundle.extract::<String>()?))
        } else {
            CertificateSource::Disabled
        }
    } else if verify.is_exact_instance_of::<PyString>() {
        let path = PathBuf::from(verify.extract::<String>()?);
        if path.is_dir() {
            CertificateSource::PemDirectory(path)
        } else if path.is_file() {
            CertificateSource::PemBundle(path)
        } else {
            return Ok(None);
        }
    } else {
        return Ok(None);
    };
    let identity = if cert.is_none() {
        None
    } else if cert.is_exact_instance_of::<PyString>() {
        let certificate_chain = PathBuf::from(cert.extract::<String>()?);
        if !certificate_chain.is_file() {
            return Ok(None);
        }
        Some(Identity {
            certificate_chain,
            private_key: None,
        })
    } else if cert.is_exact_instance_of::<PyTuple>() {
        let tuple = cert.cast::<PyTuple>()?;
        if tuple.len() != 2
            || !tuple.get_item(0)?.is_exact_instance_of::<PyString>()
            || !tuple.get_item(1)?.is_exact_instance_of::<PyString>()
        {
            return Ok(None);
        }
        let certificate_chain = PathBuf::from(tuple.get_item(0)?.extract::<String>()?);
        let private_key = PathBuf::from(tuple.get_item(1)?.extract::<String>()?);
        if !certificate_chain.is_file() || !private_key.is_file() {
            return Ok(None);
        }
        Some(Identity {
            certificate_chain,
            private_key: Some(private_key),
        })
    } else {
        return Ok(None);
    };
    Ok(Some(TlsConfig { roots, identity }))
}

fn proxy_value(
    py: Python<'_>,
    request_url: &str,
    proxies: &Bound<'_, PyAny>,
) -> PyResult<Option<(Option<Proxy>, Option<String>)>> {
    if !proxies.is_none() && !proxies.is_exact_instance_of::<PyDict>() {
        return Ok(None);
    }
    if let Ok(dictionary) = proxies.cast::<PyDict>()
        && dictionary.is_empty()
    {
        return Ok(Some((None, None)));
    }
    let module = adapter_state(py)?.adapters_module.bind(py);
    let selected = module
        .getattr(intern!(py, "select_proxy"))?
        .call1((request_url, proxies))?;
    if selected.is_none() {
        return Ok(Some((None, None)));
    }
    if !selected.is_exact_instance_of::<PyString>() {
        return Ok(None);
    }
    let selected = module
        .getattr(intern!(py, "prepend_scheme_if_needed"))?
        .call1((selected, "http"))?
        .extract::<String>()?;
    let uri = match Uri::from_str(&selected) {
        Ok(uri) => uri,
        Err(_) => return Ok(None),
    };
    let Some(scheme) = uri.scheme_str().map(str::to_ascii_lowercase) else {
        return Ok(None);
    };
    let proxy = match scheme.as_str() {
        "http" => Proxy::Http(uri),
        "https" => Proxy::Https(uri),
        "socks4" | "socks4a" => Proxy::Socks4(uri),
        "socks5" => Proxy::Socks5 {
            uri,
            remote_dns: false,
        },
        "socks5h" => Proxy::Socks5 {
            uri,
            remote_dns: true,
        },
        _ => return Ok(None),
    };
    Ok(Some((Some(proxy), Some(selected))))
}

fn request_headers(
    py: Python<'_>,
    request: &Bound<'_, PyAny>,
) -> PyResult<Option<(HeaderMap, Vec<String>)>> {
    let headers = request.getattr(intern!(py, "headers"))?;
    let header_type = adapter_state(py)?
        .adapters_module
        .bind(py)
        .getattr(intern!(py, "CaseInsensitiveDict"))?;
    if !headers.get_type().as_any().is(&header_type) {
        return Ok(None);
    }
    let store = headers.getattr(intern!(py, "_store"))?;
    let ordered_dict = PyModule::import(py, "collections")?.getattr(intern!(py, "OrderedDict"))?;
    if !store.get_type().as_any().is(&ordered_dict) {
        return Ok(None);
    }
    let items = store.call_method0(intern!(py, "values"))?;
    let mut native = HeaderMap::new();
    let mut names = Vec::new();
    for item in items.try_iter()? {
        let item = item?;
        let pair = item.cast::<PyTuple>()?;
        if pair.len() != 2
            || !pair.get_item(0)?.is_exact_instance_of::<PyString>()
            || !pair.get_item(1)?.is_exact_instance_of::<PyString>()
        {
            return Ok(None);
        }
        let spelling = pair.get_item(0)?.extract::<String>()?;
        let name = match HeaderName::from_bytes(spelling.as_bytes()) {
            Ok(name) => name,
            Err(_) => return Ok(None),
        };
        let value = match HeaderValue::from_str(&pair.get_item(1)?.extract::<String>()?) {
            Ok(value) => value,
            Err(_) => return Ok(None),
        };
        native.append(name, value);
        names.push(spelling);
    }
    Ok(Some((native, names)))
}

fn request_body_is_supported(request: &Bound<'_, PyAny>) -> PyResult<bool> {
    let py = request.py();
    let body = request.getattr(intern!(py, "body"))?;
    Ok(body.is_none() || body.is_exact_instance_of::<PyBytes>())
}

fn request_body(request: &Bound<'_, PyAny>) -> PyResult<Option<Option<Vec<u8>>>> {
    let py = request.py();
    let body = request.getattr(intern!(py, "body"))?;
    if body.is_none() {
        return Ok(Some(None));
    }
    if body.is_exact_instance_of::<PyBytes>() {
        return Ok(Some(Some(body.cast::<PyBytes>()?.as_bytes().to_vec())));
    }
    Ok(None)
}

// Admission has already proved an HTTP URI with a scheme and authority.
// Match urllib3's host and numeric port normalization without rewriting the path.
fn proxy_request_url(url: &str, request_uri: &Uri) -> Option<String> {
    let authority = request_uri.authority()?;
    let host = authority.host();
    // Scoped IPv6 needs urllib3's separate zone-ID normalization.
    if host.contains('%') {
        return None;
    }
    let port = authority.port_u16();
    let port_suffix = authority.as_str().rsplit('@').next()?.strip_prefix(host)?;
    // Uri accepts lexical ports that urllib3 rejects. Do not erase them.
    if !matches!(port_suffix, "" | ":")
        && (port.is_none()
            || !port_suffix
                .strip_prefix(':')?
                .bytes()
                .all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    let authority = match port {
        Some(port) => format!("{}:{port}", host.to_ascii_lowercase()),
        None => host.to_ascii_lowercase(),
    };
    let url = url.split_once('#').map_or(url, |(head, _)| head);
    let Some((scheme, rest)) = url.split_once("://") else {
        return None;
    };
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let tail = &rest[end..];
    let (path, query) = tail
        .split_once('?')
        .map_or((tail, ""), |(path, query)| (path, query));
    let last_segment = path.rsplit('/').next().unwrap_or(path);
    let path = if last_segment.find(';') == Some(last_segment.len().saturating_sub(1)) {
        path.strip_suffix(';').unwrap_or(path)
    } else {
        path
    };
    let mut result = format!("{}://{authority}{path}", scheme.to_ascii_lowercase());
    if !query.is_empty() {
        result.push('?');
        result.push_str(query);
    }
    Some(result)
}

fn native_send_input(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    request: &Bound<'_, PyAny>,
    timeout: &Bound<'_, PyAny>,
    verify: &Bound<'_, PyAny>,
    cert: &Bound<'_, PyAny>,
    proxies: &Bound<'_, PyAny>,
) -> PyResult<Result<NativeSendInput, String>> {
    // Without the exact built-in types nothing below may read an attribute. The
    // authoritative walk runs right before commitment. Proxy selection calls
    // Python helpers before that, so it needs them proven here as well.
    let selects_proxy = proxies
        .cast_exact::<PyDict>()
        .is_ok_and(|proxies| !proxies.is_empty());
    if !adapter_types_are_exact(py, adapter, request)?
        || ((strict_admission() || selects_proxy) && {
            let _walk = WalkMemo::begin();
            !adapter_identity_is_pristine(py, adapter, request)?
        })
    {
        return Ok(Err("adapter identities are not pristine".to_owned()));
    }
    let config = adapter.getattr(intern!(py, "config"))?;
    if !config.is_exact_instance_of::<PyDict>() || !config.is_empty()? {
        return Ok(Err("adapter config is not an empty exact dict".to_owned()));
    }
    let Some(pool_maxsize) = exact_usize(adapter.getattr(intern!(py, "_pool_maxsize"))?) else {
        return Ok(Err("pool maximum is unsupported".to_owned()));
    };
    if pool_maxsize == 0 {
        return Ok(Err("zero-sized native pools are unsupported".to_owned()));
    }
    let Some(pool_connections) = exact_usize(adapter.getattr(intern!(py, "_pool_connections"))?)
    else {
        return Ok(Err("pool settings are unsupported".to_owned()));
    };
    let Some(pool_block) = exact_bool(adapter.getattr(intern!(py, "_pool_block"))?)? else {
        return Ok(Err("pool settings are unsupported".to_owned()));
    };
    let method_value = request.getattr(intern!(py, "method"))?;
    if !method_value.is_exact_instance_of::<PyString>() {
        return Ok(Err("request method is unsupported".to_owned()));
    }
    let method_name = method_value.extract::<String>()?;
    let method = match Method::from_bytes(method_name.as_bytes()) {
        Ok(method) => method,
        Err(_) => return Ok(Err("request method is unsupported".to_owned())),
    };
    let url_value = request.getattr(intern!(py, "url"))?;
    if !url_value.is_exact_instance_of::<PyString>() {
        return Ok(Err("request URL is unsupported".to_owned()));
    }
    let url = url_value.extract::<String>()?;
    let request_uri = match Uri::from_str(&url) {
        Ok(uri) => uri,
        Err(_) => return Ok(Err("request URL is unsupported".to_owned())),
    };
    let Some(scheme) = request_uri.scheme_str() else {
        return Ok(Err("request URL is unsupported".to_owned()));
    };
    let Some(authority) = request_uri.authority() else {
        return Ok(Err("request URL is unsupported".to_owned()));
    };
    if authority.host().is_empty() {
        return Ok(Err("request URL is unsupported".to_owned()));
    }
    let Some((headers, header_names)) = request_headers(py, request)? else {
        return Ok(Err("request headers are unsupported".to_owned()));
    };
    if !request_body_is_supported(request)? {
        return Ok(Err("request body is not proven replayable".to_owned()));
    }
    let Some(timeout) = timeout_value(py, timeout)? else {
        return Ok(Err("timeout is unsupported".to_owned()));
    };
    let Some(tls) = tls_value(py, verify, cert)? else {
        return Ok(Err("TLS settings are unsupported".to_owned()));
    };
    let Some((proxy, selected_proxy)) = proxy_value(py, &url, proxies)? else {
        return Ok(Err("proxy settings are unsupported".to_owned()));
    };
    let urllib3_url = if !scheme.eq_ignore_ascii_case("https")
        && matches!(proxy.as_ref(), Some(Proxy::Http(_) | Proxy::Https(_)))
    {
        let Some(url) = proxy_request_url(&url, &request_uri) else {
            return Ok(Err("request URL is unsupported".to_owned()));
        };
        url
    } else {
        let path_url = request.getattr(intern!(py, "path_url"))?;
        if !path_url.is_exact_instance_of::<PyString>() {
            return Ok(Err("request path URL is unsupported".to_owned()));
        }
        path_url.extract::<String>()?
    };
    let walk = WalkMemo::begin();
    let retry_object = adapter.getattr(intern!(py, "max_retries"))?;
    let retry = match retry_snapshot(py, &retry_object)? {
        Ok(retry) => retry,
        Err(reason) => return Ok(Err(reason)),
    };
    let pristine = adapter_identity_is_pristine(py, adapter, request)?
        && registered_adapter_pristine(py, adapter)?;
    drop(walk);
    if !pristine {
        return Ok(Err("adapter identities changed during admission".to_owned()));
    }
    if strict_admission() {
        let revalidated_retry =
            match retry_snapshot(py, &adapter.getattr(intern!(py, "max_retries"))?)? {
                Ok(retry) => retry,
                Err(reason) => return Ok(Err(reason)),
            };
        if revalidated_retry != retry {
            return Ok(Err("Retry state changed during admission".to_owned()));
        }
    }
    let normalized_scheme = scheme.to_ascii_lowercase();
    if is_stable_urllib3_126(&retry.version)
        && (normalized_scheme == "https" || matches!(proxy.as_ref(), Some(Proxy::Https(_))))
    {
        return Ok(Err(
            "urllib3 1.26 TLS requires the compatibility transport".to_owned()
        ));
    }
    let Some(body) = request_body(request)? else {
        return Ok(Err("request body is not proven replayable".to_owned()));
    };
    let normalized_host = request_uri
        .host()
        .unwrap_or(authority.host())
        .to_ascii_lowercase();
    let explicit_port = request_uri.port_u16();
    let effective_port = explicit_port.or(match normalized_scheme.as_str() {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    });
    let pool_key = format!(
        "{normalized_scheme}://{normalized_host}:{}|{proxy:?}|{tls:?}|{pool_maxsize}",
        effective_port.map_or_else(String::new, |port| port.to_string())
    );
    Ok(Ok(NativeSendInput {
        method,
        method_name,
        url,
        urllib3_url,
        headers,
        header_names,
        body,
        timeout,
        tls,
        proxy,
        selected_proxy,
        pool_key,
        pool_maxsize,
        pool_connections,
        pool_block,
        retry,
    }))
}

fn python_identity(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<usize> {
    if cfg!(not(PyPy)) {
        return Ok(object_identity(value));
    }
    PyModule::import(py, "builtins")?
        .getattr("id")?
        .call1((value,))?
        .extract()
}

fn manager_pool_count(manager: &Bound<'_, PyAny>) -> PyResult<usize> {
    let py = manager.py();
    manager.getattr(intern!(py, "pools"))?.len()
}

fn next_adapter_lifecycle_epoch() -> u64 {
    NEXT_ADAPTER_LIFECYCLE_EPOCH.fetch_add(1, Ordering::Relaxed)
}

fn manager_pools_proof(manager: &Bound<'_, PyAny>) -> PyResult<ManagerPoolsProof> {
    let py = manager.py();
    let pools = manager.getattr(intern!(py, "pools"))?;
    let pool_container = mapping_proof(&pools.getattr(intern!(py, "_container"))?)?;
    let visible_pools = pool_container
        .items
        .iter()
        .map(|(key, value)| (key.clone_ref(py), value.clone_ref(py)))
        .collect::<Vec<_>>();
    let visible_pool_count = visible_pools.len();
    Ok(ManagerPoolsProof {
        pools: pools.clone().unbind(),
        pools_dict: dict_proof(py, &pools.getattr(intern!(py, "__dict__"))?)?,
        pool_container,
        visible_pools,
        visible_pool_count,
        route: OnceLock::new(),
    })
}

fn url_origin(url: &str) -> Option<&str> {
    let authority = url.find("://")? + 3;
    let end = url[authority..]
        .find(['/', '?', '#', '\\'])
        .map_or(url.len(), |index| authority + index);
    Some(&url[..end])
}

/// Module state `connection_from_url` reads that admission does not cover.
fn route_dependencies(py: Python<'_>, origin: &str) -> PyResult<[Option<Py<PyAny>>; 3]> {
    let globals = py.import(intern!(py, "urllib3.poolmanager"))?.dict();
    let ports = globals.get_item(intern!(py, "port_by_scheme"))?;
    let scheme = if origin
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https:"))
    {
        intern!(py, "https")
    } else {
        intern!(py, "http")
    };
    let port = ports
        .as_ref()
        .and_then(|ports| ports.cast_exact::<PyDict>().ok())
        .map(|ports| ports.get_item(scheme))
        .transpose()?
        .flatten();
    Ok([
        globals
            .get_item(intern!(py, "parse_url"))?
            .map(Bound::unbind),
        ports.map(Bound::unbind),
        port.map(Bound::unbind),
    ])
}

fn route_matches(py: Python<'_>, route: &PoolRoute, origin: &str) -> PyResult<bool> {
    if route.origin != origin {
        return Ok(false);
    }
    let current = route_dependencies(py, origin)?;
    Ok(current
        .iter()
        .zip(&route.dependencies)
        .all(|pair| match pair {
            (Some(current), Some(recorded)) => current.is(recorded),
            _ => false,
        }))
}

/// Return the pool `connection_from_url` would, when the recorded container
/// proves that calling it again could not change anything.
fn routed_direct_pool<'py>(
    identity: usize,
    expected_lifecycle_epoch: u64,
    manager: &Bound<'py, PyAny>,
    url: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let py = manager.py();
    let Some(origin) = url_origin(url) else {
        return Ok(None);
    };
    let registry = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    let recorded = {
        let table = registry
            .lock()
            .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
        match table.get(&identity) {
            Some(entry)
                if entry.lifecycle_epoch == expected_lifecycle_epoch
                    && entry.manager.proof.manager.as_ptr() == manager.as_ptr() =>
            {
                Arc::clone(&entry.manager.pools)
            }
            _ => return Ok(None),
        }
    };
    let (Some(route), Some((_, pool))) = (recorded.route.get(), recorded.visible_pools.last())
    else {
        return Ok(None);
    };
    if !route_matches(py, route, origin)?
        || !manager_pools_proof_is_pristine(py, manager, recorded.as_ref())?
    {
        return Ok(None);
    }
    Ok(Some(pool.bind(py).clone()))
}

fn record_direct_route(
    identity: usize,
    manager: &Bound<'_, PyAny>,
    url: &str,
    pool: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let py = manager.py();
    let Some(origin) = url_origin(url) else {
        return Ok(());
    };
    let registry = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    let recorded = {
        let table = registry
            .lock()
            .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
        match table.get(&identity) {
            Some(entry) if entry.manager.proof.manager.as_ptr() == manager.as_ptr() => {
                Arc::clone(&entry.manager.pools)
            }
            _ => return Ok(()),
        }
    };
    if recorded
        .visible_pools
        .last()
        .is_some_and(|(_, last)| last.bind(py).is(pool))
    {
        // Another origin that selects the same pool, such as one with
        // credentials, takes the full lookup.
        let _ = recorded.route.set(PoolRoute {
            origin: origin.to_owned(),
            dependencies: route_dependencies(py, origin)?,
        });
    }
    Ok(())
}

fn stable_manager_pools_proof(
    manager: &Bound<'_, PyAny>,
) -> PyResult<Option<Arc<ManagerPoolsProof>>> {
    for _ in 0..MANAGER_PROOF_ATTEMPTS {
        let proof = Arc::new(manager_pools_proof(manager)?);
        if manager_pools_proof_is_pristine(manager.py(), manager, proof.as_ref())? {
            return Ok(Some(proof));
        }
    }
    Ok(None)
}

fn manager_proof(
    manager: &Bound<'_, PyAny>,
    pool_classes_by_scheme: &MappingProof,
    key_fn_by_scheme: &MappingProof,
) -> PyResult<Option<ManagerRecord>> {
    let py = manager.py();
    for _ in 0..MANAGER_PROOF_ATTEMPTS {
        let Some(record) = manager_record(manager, pool_classes_by_scheme, key_fn_by_scheme)?
        else {
            return Ok(None);
        };
        if manager_proof_is_pristine(py, manager, &record)? {
            return Ok(Some(record));
        }
    }
    Ok(None)
}

/// Record a manager without checking that it stayed as it was meanwhile.
fn manager_record(
    manager: &Bound<'_, PyAny>,
    pool_classes_by_scheme: &MappingProof,
    key_fn_by_scheme: &MappingProof,
) -> PyResult<Option<ManagerRecord>> {
    let py = manager.py();
    let mut mappings = Vec::with_capacity(5);
    for (name, canonical) in [
        (intern!(py, "headers"), None),
        (intern!(py, "connection_pool_kw"), None),
        (
            intern!(py, "pool_classes_by_scheme"),
            Some(pool_classes_by_scheme),
        ),
        (intern!(py, "key_fn_by_scheme"), Some(key_fn_by_scheme)),
        (intern!(py, "proxy_headers"), None),
    ] {
        let mapping = manager.getattr_opt(name).ok().flatten();
        let proof = match (mapping, canonical) {
            (Some(mapping), Some(canonical)) => {
                let Some(proof) = routing_mapping_snapshot(&mapping)? else {
                    return Ok(None);
                };
                if !routing_mapping_matches_canonical(py, &proof, canonical)? {
                    return Ok(None);
                }
                proof
            }
            (Some(mapping), None) => mapping_proof(&mapping)?,
            (None, Some(_)) => return Ok(None),
            (None, None) => continue,
        };
        mappings.push((name.clone().unbind(), proof));
    }
    let pools = manager.getattr(intern!(py, "pools"))?;
    let proof = Arc::new(ManagerProof {
        manager: manager.clone().unbind(),
        manager_type: manager.get_type().into_any().unbind(),
        class_behavior: shared_class_behavior(py, manager.get_type().as_any())?,
        objects: dict_proof(py, &manager.getattr(intern!(py, "__dict__"))?)?,
        mappings,
        pools_behavior: shared_class_behavior(py, pools.get_type().as_any())?,
    });
    let pools = Arc::new(manager_pools_proof(manager)?);
    Ok(Some(ManagerRecord { proof, pools }))
}

fn object_items(value: &Bound<'_, PyAny>) -> PyResult<ObjectItems> {
    // An exact dictionary iterates without building a Python view and tuples.
    if let Ok(dictionary) = value.cast_exact::<PyDict>() {
        return Ok(dictionary
            .iter()
            .map(|(key, value)| (key.unbind(), value.unbind()))
            .collect());
    }
    value
        .call_method0("items")?
        .try_iter()?
        .map(|item| {
            let item = item?;
            let pair = item.cast::<PyTuple>()?;
            Ok((pair.get_item(0)?.unbind(), pair.get_item(1)?.unbind()))
        })
        .collect()
}

fn mapping_proof_inner(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    visited: &mut HashSet<usize>,
) -> PyResult<MappingProof> {
    let items = object_items(value)?;
    let mut behaviors = Vec::new();
    for (_, item) in &items {
        let item = item.bind(py);
        if item.getattr_opt(intern!(py, "items"))?.is_some()
            && visited.insert(object_identity(item))
        {
            behaviors.push(BehaviorProof {
                object: item.clone().unbind(),
                details: Some(BehaviorDetails::Mapping(Box::new(mapping_proof_inner(
                    py, item, visited,
                )?))),
            });
        } else {
            behaviors.push(behavior_proof_inner(py, item, visited)?);
        }
    }
    Ok(MappingProof {
        mapping: value.clone().unbind(),
        items,
        behaviors: behaviors.into(),
    })
}

fn mapping_proof(value: &Bound<'_, PyAny>) -> PyResult<MappingProof> {
    mapping_proof_inner(value.py(), value, &mut HashSet::new())
}

fn routing_mapping_proof(value: &Bound<'_, PyAny>) -> PyResult<MappingProof> {
    let dictionary = value.cast_exact::<PyDict>()?;
    if dictionary
        .iter()
        .any(|(key, _)| !key.is_exact_instance_of::<PyString>())
    {
        return Err(PyTypeError::new_err(
            "canonical routing mapping requires exact string keys",
        ));
    }
    mapping_proof(value)
}

fn routing_mapping_snapshot(value: &Bound<'_, PyAny>) -> PyResult<Option<MappingProof>> {
    let Ok(dictionary) = value.cast_exact::<PyDict>() else {
        return Ok(None);
    };
    let mut items = Vec::with_capacity(dictionary.len());
    for (key, value) in dictionary.iter() {
        if !key.is_exact_instance_of::<PyString>() {
            return Ok(None);
        }
        items.push((key.unbind(), value.unbind()));
    }
    Ok(Some(MappingProof {
        mapping: dictionary.clone().into_any().unbind(),
        items,
        behaviors: Vec::new().into(),
    }))
}

fn routing_mapping_proof_is_pristine(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    proof: &MappingProof,
) -> PyResult<bool> {
    if !same_object(py, value, proof.mapping.bind(py))? {
        return Ok(false);
    }
    let Ok(dictionary) = value.cast_exact::<PyDict>() else {
        return Ok(false);
    };
    if dictionary
        .iter()
        .any(|(key, _)| !key.is_exact_instance_of::<PyString>())
    {
        return Ok(false);
    }
    mapping_proof_is_pristine(py, value, proof)
}

fn routing_mapping_matches_canonical(
    py: Python<'_>,
    candidate: &MappingProof,
    canonical: &MappingProof,
) -> PyResult<bool> {
    if !routing_mapping_proof_is_pristine(py, canonical.mapping.bind(py), canonical)?
        || !routing_mapping_proof_is_pristine(py, candidate.mapping.bind(py), candidate)?
        || candidate.items.len() != canonical.items.len()
    {
        return Ok(false);
    }
    for ((key, value), (expected_key, expected_value)) in
        candidate.items.iter().zip(&canonical.items)
    {
        if !same_object(py, key.bind(py), expected_key.bind(py))?
            || !same_object(py, value.bind(py), expected_value.bind(py))?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn mapping_proof_is_pristine(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    proof: &MappingProof,
) -> PyResult<bool> {
    if !same_object(py, value, proof.mapping.bind(py))? {
        return Ok(false);
    }
    let current = object_items(value)?;
    if current.len() != proof.items.len() {
        return Ok(false);
    }
    for ((key, value), (expected_key, expected_value)) in current.iter().zip(&proof.items) {
        if !same_object(py, key.bind(py), expected_key.bind(py))? {
            return Ok(false);
        }
        if !same_object(py, value.bind(py), expected_value.bind(py))? {
            return Ok(false);
        }
    }
    proof.behaviors.are_pristine(py)
}

fn manager_immutable_proof_is_pristine(
    py: Python<'_>,
    manager: &Bound<'_, PyAny>,
    proof: &ManagerProof,
) -> PyResult<bool> {
    if !manager.is(proof.manager.bind(py))
        || !manager.get_type().as_any().is(proof.manager_type.bind(py))
        || !behavior_proof_is_pristine(py, manager.get_type().as_any(), &proof.class_behavior)?
        || !dict_proof_is_pristine(
            py,
            &manager.getattr(intern!(py, "__dict__"))?,
            &proof.objects,
        )?
    {
        return Ok(false);
    }
    for (name, expected) in &proof.mappings {
        if !mapping_proof_is_pristine(py, &manager.getattr(name.bind(py))?, expected)? {
            return Ok(false);
        }
    }
    let pools = manager.getattr(intern!(py, "pools"))?;
    behavior_proof_is_pristine(py, pools.get_type().as_any(), &proof.pools_behavior)
}

fn manager_proof_is_pristine(
    py: Python<'_>,
    manager: &Bound<'_, PyAny>,
    record: &ManagerRecord,
) -> PyResult<bool> {
    if !manager_immutable_proof_is_pristine(py, manager, record.proof.as_ref())? {
        return Ok(false);
    }
    manager_pools_proof_is_pristine(py, manager, record.pools.as_ref())
}

fn manager_pools_proof_is_pristine(
    py: Python<'_>,
    manager: &Bound<'_, PyAny>,
    proof: &ManagerPoolsProof,
) -> PyResult<bool> {
    let pools = manager.getattr(intern!(py, "pools"))?;
    if !pools.is(proof.pools.bind(py))
        || !dict_proof_is_pristine(
            py,
            &pools.getattr(intern!(py, "__dict__"))?,
            &proof.pools_dict,
        )?
        || !mapping_proof_is_pristine(
            py,
            &pools.getattr(intern!(py, "_container"))?,
            &proof.pool_container,
        )?
    {
        return Ok(false);
    }
    let pools = visible_pools(manager)?;
    Ok(pools.len() == proof.visible_pools.len()
        && pools.iter().zip(&proof.visible_pools).all(
            |((key, value), (expected_key, expected_value))| {
                key.bind(py).is(expected_key.bind(py)) && value.bind(py).is(expected_value.bind(py))
            },
        )
        && manager_pool_count(manager)? == proof.visible_pool_count)
}

fn frozen_adapter_method<'py>(
    py: Python<'py>,
    state: &'py AdapterState,
    name: &str,
) -> PyResult<Bound<'py, PyAny>> {
    state
        .methods
        .iter()
        .find(|(candidate, _)| candidate.bind(py) == name)
        .map(|(_, proof)| proof.object.bind(py).clone())
        .ok_or_else(|| PyNameError::new_err(format!("name '{name}' is not defined")))
}

fn frozen_adapter_global<'py>(
    py: Python<'py>,
    state: &'py AdapterState,
    name: &str,
) -> PyResult<Bound<'py, PyAny>> {
    state
        .globals
        .iter()
        .find(|(candidate, _)| candidate.bind(py) == name)
        .map(|(_, proof)| proof.object.bind(py).clone())
        .ok_or_else(|| PyNameError::new_err(format!("name '{name}' is not defined")))
}

fn exact_dict_has_keys(dictionary: &Bound<'_, PyDict>, expected: &[&str]) -> PyResult<bool> {
    if dictionary.len() != expected.len() {
        return Ok(false);
    }
    for (key, _) in dictionary.iter() {
        if !key.is_exact_instance_of::<PyString>() {
            return Ok(false);
        }
        let key = key.extract::<String>()?;
        if !expected.iter().any(|expected| *expected == key) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn exact_python_value_equal(left: &Bound<'_, PyAny>, right: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(left.get_type().as_any().is(right.get_type().as_any()) && left.eq(right)?)
}

fn exact_string_dict_equal(left: &Bound<'_, PyAny>, right: &Bound<'_, PyAny>) -> PyResult<bool> {
    let Ok(left) = left.cast_exact::<PyDict>() else {
        return Ok(false);
    };
    let Ok(right) = right.cast_exact::<PyDict>() else {
        return Ok(false);
    };
    if left.len() != right.len() {
        return Ok(false);
    }
    for (key, expected) in right.iter() {
        if !key.is_exact_instance_of::<PyString>() || !expected.is_exact_instance_of::<PyString>() {
            return Ok(false);
        }
        let Some(current) = left.get_item(&key)? else {
            return Ok(false);
        };
        if !current.is_exact_instance_of::<PyString>() || !current.eq(&expected)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn canonical_manager_pool_configuration(
    manager: &Bound<'_, PyAny>,
    configuration: ProxyManagerConfiguration,
) -> PyResult<bool> {
    let headers = manager.getattr("headers")?;
    let Ok(headers) = headers.cast_exact::<PyDict>() else {
        return Ok(false);
    };
    if !headers.is_empty() {
        return Ok(false);
    }
    let kwargs = manager.getattr("connection_pool_kw")?;
    let Ok(kwargs) = kwargs.cast_exact::<PyDict>() else {
        return Ok(false);
    };
    let Some(maxsize) = kwargs.get_item("maxsize")? else {
        return Ok(false);
    };
    let Some(block) = kwargs.get_item("block")? else {
        return Ok(false);
    };
    if exact_usize(maxsize) != Some(configuration.pool_maxsize)
        || exact_bool(block)? != Some(configuration.pool_block)
    {
        return Ok(false);
    }
    let pools = manager.getattr("pools")?;
    Ok(
        exact_usize(pools.getattr("_maxsize")?) == Some(configuration.pool_connections)
            && pools.getattr("dispose_func")?.is_none(),
    )
}

fn canonical_routing_mapping_is_pristine(
    py: Python<'_>,
    current: &Bound<'_, PyAny>,
    canonical: &MappingProof,
) -> PyResult<bool> {
    let Some(current) = routing_mapping_snapshot(current)? else {
        return Ok(false);
    };
    routing_mapping_matches_canonical(py, &current, canonical)
}

fn canonical_routing_sources_are_pristine(
    py: Python<'_>,
    state: &AdapterState,
    poolmanager_module: &Bound<'_, PyAny>,
    adapters_module: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    let Ok(http_pool_classes) = poolmanager_module.getattr(intern!(py, "pool_classes_by_scheme"))
    else {
        return Ok(false);
    };
    if !matches!(
        routing_mapping_proof_is_pristine(
            py,
            &http_pool_classes,
            &state.http_pool_classes_by_scheme
        ),
        Ok(true)
    ) {
        return Ok(false);
    }
    let Ok(key_functions) = poolmanager_module.getattr(intern!(py, "key_fn_by_scheme")) else {
        return Ok(false);
    };
    if !matches!(
        routing_mapping_proof_is_pristine(py, &key_functions, &state.key_fn_by_scheme),
        Ok(true)
    ) {
        return Ok(false);
    }
    let Some(socks_pool_classes) = &state.socks_pool_classes_by_scheme else {
        return Ok(true);
    };
    let Ok(socks_manager) = adapters_module.getattr(intern!(py, "SOCKSProxyManager")) else {
        return Ok(false);
    };
    let Ok(socks_pool_classes_source) =
        socks_manager.getattr(intern!(py, "pool_classes_by_scheme"))
    else {
        return Ok(false);
    };
    Ok(matches!(
        routing_mapping_proof_is_pristine(py, &socks_pool_classes_source, socks_pool_classes),
        Ok(true)
    ))
}

fn canonical_http_proxy_manager_is_pristine(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    proxy_url: &Bound<'_, PyAny>,
    manager: &Bound<'_, PyAny>,
    configuration: ProxyManagerConfiguration,
) -> PyResult<bool> {
    let state = adapter_state(py)?;
    if !manager
        .get_type()
        .as_any()
        .is(state.proxy_manager_behavior.object.bind(py))
        || !canonical_routing_mapping_is_pristine(
            py,
            &manager.getattr("pool_classes_by_scheme")?,
            &state.http_pool_classes_by_scheme,
        )?
        || !canonical_routing_mapping_is_pristine(
            py,
            &manager.getattr("key_fn_by_scheme")?,
            &state.key_fn_by_scheme,
        )?
        || !canonical_manager_pool_configuration(manager, configuration)?
    {
        return Ok(false);
    }
    let proxy = manager.getattr("proxy")?;
    let expected = frozen_adapter_global(py, state, "parse_url")?.call1((proxy_url,))?;
    if !proxy.get_type().as_any().is(expected.get_type().as_any()) {
        return Ok(false);
    }
    for name in ["scheme", "auth", "host", "path", "query", "fragment"] {
        if !exact_python_value_equal(&proxy.getattr(name)?, &expected.getattr(name)?)? {
            return Ok(false);
        }
    }
    let expected_scheme = expected.getattr("scheme")?;
    if !expected_scheme.is_exact_instance_of::<PyString>() {
        return Ok(false);
    }
    let expected_port = expected.getattr("port")?;
    let expected_port = if expected_port.is_none() {
        match expected_scheme
            .extract::<String>()?
            .to_ascii_lowercase()
            .as_str()
        {
            "http" => Some(80),
            "https" => Some(443),
            _ => None,
        }
    } else {
        exact_usize(expected_port)
    };
    if exact_usize(proxy.getattr("port")?) != expected_port {
        return Ok(false);
    }

    let proxy_headers = manager.getattr("proxy_headers")?;
    let expected_headers =
        frozen_adapter_method(py, state, "proxy_headers")?.call1((adapter, proxy_url))?;
    if !exact_string_dict_equal(&proxy_headers, &expected_headers)? {
        return Ok(false);
    }
    let kwargs = manager.getattr("connection_pool_kw")?;
    let Ok(kwargs) = kwargs.cast_exact::<PyDict>() else {
        return Ok(false);
    };
    if !exact_dict_has_keys(
        kwargs,
        &[
            "maxsize",
            "block",
            "_proxy",
            "_proxy_headers",
            "_proxy_config",
        ],
    )? {
        return Ok(false);
    }
    let Some(kw_proxy) = kwargs.get_item("_proxy")? else {
        return Ok(false);
    };
    let Some(kw_headers) = kwargs.get_item("_proxy_headers")? else {
        return Ok(false);
    };
    let Some(kw_config) = kwargs.get_item("_proxy_config")? else {
        return Ok(false);
    };
    let proxy_config = manager.getattr("proxy_config")?;
    if !kw_proxy.is(&proxy)
        || !kw_headers.is(&proxy_headers)
        || !kw_config.is(&proxy_config)
        || !manager.getattr("proxy_ssl_context")?.is_none()
        || !proxy_config.getattr("ssl_context")?.is_none()
        || exact_bool(proxy_config.getattr("use_forwarding_for_https")?)? != Some(false)
    {
        return Ok(false);
    }
    for name in ["assert_hostname", "assert_fingerprint"] {
        if proxy_config.hasattr(name)? && !proxy_config.getattr(name)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn canonical_socks_proxy_manager_is_pristine(
    py: Python<'_>,
    proxy_url: &Bound<'_, PyAny>,
    manager: &Bound<'_, PyAny>,
    configuration: ProxyManagerConfiguration,
) -> PyResult<bool> {
    let state = adapter_state(py)?;
    let Some(pool_classes_by_scheme) = &state.socks_pool_classes_by_scheme else {
        return Ok(false);
    };
    if !manager
        .get_type()
        .as_any()
        .is(state.socks_manager_behavior.object.bind(py))
        || !canonical_routing_mapping_is_pristine(
            py,
            &manager.getattr("pool_classes_by_scheme")?,
            pool_classes_by_scheme,
        )?
        || !canonical_routing_mapping_is_pristine(
            py,
            &manager.getattr("key_fn_by_scheme")?,
            &state.key_fn_by_scheme,
        )?
        || !same_object(py, &manager.getattr("proxy_url")?, proxy_url)?
        || !canonical_manager_pool_configuration(manager, configuration)?
    {
        return Ok(false);
    }
    let parsed = frozen_adapter_global(py, state, "parse_url")?.call1((proxy_url,))?;
    let scheme = parsed.getattr("scheme")?;
    if !scheme.is_exact_instance_of::<PyString>() {
        return Ok(false);
    }
    let (socks_version, rdns) = match scheme.extract::<String>()?.to_ascii_lowercase().as_str() {
        "socks4" => (1, false),
        "socks4a" => (1, true),
        "socks5" => (2, false),
        "socks5h" => (2, true),
        _ => return Ok(false),
    };
    let authentication =
        frozen_adapter_global(py, state, "get_auth_from_url")?.call1((proxy_url,))?;
    let authentication = authentication.cast::<PyTuple>()?;
    if authentication.len() != 2
        || !authentication
            .get_item(0)?
            .is_exact_instance_of::<PyString>()
        || !authentication
            .get_item(1)?
            .is_exact_instance_of::<PyString>()
    {
        return Ok(false);
    }

    let kwargs = manager.getattr("connection_pool_kw")?;
    let Ok(kwargs) = kwargs.cast_exact::<PyDict>() else {
        return Ok(false);
    };
    if !exact_dict_has_keys(kwargs, &["maxsize", "block", "_socks_options"])? {
        return Ok(false);
    }
    let Some(options) = kwargs.get_item("_socks_options")? else {
        return Ok(false);
    };
    let Ok(options) = options.cast_exact::<PyDict>() else {
        return Ok(false);
    };
    if !exact_dict_has_keys(
        options,
        &[
            "socks_version",
            "proxy_host",
            "proxy_port",
            "username",
            "password",
            "rdns",
        ],
    )? {
        return Ok(false);
    }
    let Some(version) = options.get_item("socks_version")? else {
        return Ok(false);
    };
    let Some(host) = options.get_item("proxy_host")? else {
        return Ok(false);
    };
    let Some(port) = options.get_item("proxy_port")? else {
        return Ok(false);
    };
    let Some(username) = options.get_item("username")? else {
        return Ok(false);
    };
    let Some(password) = options.get_item("password")? else {
        return Ok(false);
    };
    let Some(current_rdns) = options.get_item("rdns")? else {
        return Ok(false);
    };
    let parsed_host = parsed.getattr("host")?;
    let parsed_port = parsed.getattr("port")?;
    Ok(exact_usize(version) == Some(socks_version)
        && host.is_exact_instance_of::<PyString>()
        && exact_python_value_equal(&host, &parsed_host)?
        && ((port.is_none() && parsed_port.is_none())
            || (exact_usize(port.clone()).is_some()
                && exact_python_value_equal(&port, &parsed_port)?))
        && username.is_exact_instance_of::<PyString>()
        && password.is_exact_instance_of::<PyString>()
        && username.eq(&authentication.get_item(0)?)?
        && password.eq(&authentication.get_item(1)?)?
        && exact_bool(current_rdns)? == Some(rdns))
}

fn canonical_proxy_manager_is_pristine(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    proxy_url: &Bound<'_, PyAny>,
    manager: &Bound<'_, PyAny>,
    configuration: ProxyManagerConfiguration,
) -> PyResult<bool> {
    if !proxy_url.is_exact_instance_of::<PyString>() {
        return Ok(false);
    }
    let proxy_url_text = proxy_url.extract::<String>()?;
    if proxy_url_text.to_ascii_lowercase().starts_with("socks") {
        canonical_socks_proxy_manager_is_pristine(py, proxy_url, manager, configuration)
    } else {
        canonical_http_proxy_manager_is_pristine(py, adapter, proxy_url, manager, configuration)
    }
}

fn visible_pools(manager: &Bound<'_, PyAny>) -> PyResult<Vec<(Py<PyAny>, Py<PyAny>)>> {
    let py = manager.py();
    manager
        .getattr(intern!(py, "pools"))?
        .getattr(intern!(py, "_container"))?
        .call_method0(intern!(py, "items"))?
        .try_iter()?
        .map(|item| {
            let item = item?;
            let pair = item.cast::<PyTuple>()?;
            Ok((pair.get_item(0)?.unbind(), pair.get_item(1)?.unbind()))
        })
        .collect()
}

fn manager_identity_is_pristine(py: Python<'_>, manager: &Bound<'_, PyAny>) -> PyResult<bool> {
    let state = adapter_state(py)?;
    let manager_type = state.poolmanager_type.bind(py);
    if !manager.get_type().as_any().is(manager_type) {
        return Ok(false);
    }
    if !behavior_proof_is_pristine(py, manager_type, &state.poolmanager_behavior)? {
        return Ok(false);
    }
    let dictionary = manager.getattr(intern!(py, "__dict__"))?;
    let Ok(_dictionary) = dictionary.cast::<PyDict>() else {
        return Ok(false);
    };
    Ok(true)
}

fn object_shape(value: &Bound<'_, PyAny>) -> PyResult<ObjectShape> {
    value
        .getattr("__dict__")?
        .cast_into::<PyDict>()?
        .iter()
        .map(|(name, value)| {
            Ok((
                name.cast_into::<PyString>()?.unbind(),
                value.get_type().unbind(),
            ))
        })
        .collect()
}

fn object_has_shape(value: &Bound<'_, PyAny>, shape: &ObjectShape) -> PyResult<bool> {
    let py = value.py();
    let dictionary = value.getattr(intern!(py, "__dict__"))?;
    let Ok(dictionary) = dictionary.cast_exact::<PyDict>() else {
        return Ok(false);
    };
    if dictionary.len() != shape.len() {
        return Ok(false);
    }
    for (name, expected) in shape {
        let Some(current) = dictionary.get_item(name)? else {
            return Ok(false);
        };
        if !current.get_type().is(expected.bind(py)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether nobody has touched `manager` since its constructor returned.
///
/// An adapter registers on its first send. User code can reach the manager
/// before that, so anything the constructor did not leave there, including a
/// visible pool, keeps the adapter on the Python transport. The remaining values
/// are compared by `manager_configuration_is_pristine` and `manager_proof`.
fn manager_is_as_built(py: Python<'_>, manager: &Bound<'_, PyAny>) -> PyResult<bool> {
    let state = adapter_state(py)?;
    if !object_has_shape(manager, &state.manager_shape)? {
        return Ok(false);
    }
    let pools = manager.getattr(intern!(py, "pools"))?;
    if !pools
        .get_type()
        .as_any()
        .is(state.pools_behavior.object.bind(py))
        || !behavior_proof_is_pristine(py, pools.get_type().as_any(), &state.pools_behavior)?
        || !object_has_shape(&pools, &state.pools_shape)?
    {
        return Ok(false);
    }
    let visible_pools = visible_pools(manager)?;
    if visible_pools.is_empty() {
        return Ok(true);
    }
    // A child process finds the pools that its parent opened.
    let identity = python_identity(py, manager)?;
    let candidates = inherited_managers()?
        .extract_if(.., |candidate| candidate.identity == identity)
        .collect::<Vec<_>>();
    for candidate in candidates {
        if candidate.describes(manager, &visible_pools)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn manager_configuration_is_pristine(
    adapter: &Bound<'_, PyAny>,
    manager: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    let py = adapter.py();
    let kwargs = manager.getattr(intern!(py, "connection_pool_kw"))?;
    let Ok(kwargs) = kwargs.cast::<PyDict>() else {
        return Ok(false);
    };
    if kwargs.len() != 2 {
        return Ok(false);
    }
    let Some(maxsize) = kwargs.get_item(intern!(py, "maxsize"))? else {
        return Ok(false);
    };
    let Some(block) = kwargs.get_item(intern!(py, "block"))? else {
        return Ok(false);
    };
    let configured_block = exact_bool(block)?;
    if exact_usize(maxsize) != exact_usize(adapter.getattr(intern!(py, "_pool_maxsize"))?)
        || configured_block.is_none()
        || configured_block != exact_bool(adapter.getattr(intern!(py, "_pool_block"))?)?
    {
        return Ok(false);
    }
    let headers = manager.getattr(intern!(py, "headers"))?;
    if !headers.is_exact_instance_of::<PyDict>() || !headers.is_empty()? {
        return Ok(false);
    }
    let pools = manager.getattr(intern!(py, "pools"))?;
    let Some(maximum_pools) = exact_usize(pools.getattr(intern!(py, "_maxsize"))?) else {
        return Ok(false);
    };
    Ok(maximum_pools
        == exact_usize(adapter.getattr(intern!(py, "_pool_connections"))?).unwrap_or(usize::MAX)
        && pools.getattr(intern!(py, "dispose_func"))?.is_none())
}

fn exact_dict_snapshot_is_current(
    snapshot: &Bound<'_, PyDict>,
    current: &Bound<'_, PyDict>,
) -> PyResult<bool> {
    if snapshot.len() != current.len() {
        return Ok(false);
    }
    for (key, value) in snapshot.iter() {
        if !key.is_exact_instance_of::<PyString>() {
            return Ok(false);
        }
        let Some(current_value) = current.get_item(&key)? else {
            return Ok(false);
        };
        if !current_value.is(&value) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn registered_adapter_pristine(py: Python<'_>, adapter: &Bound<'_, PyAny>) -> PyResult<bool> {
    ensure_adapter_process(py)?;
    let identity = python_identity(py, adapter)?;
    let registry = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    for _ in 0..MANAGER_PROOF_ATTEMPTS {
        let (
            lifecycle_epoch,
            proof_revision,
            weak_adapter,
            proxy_mapping,
            direct_manager,
            proxy_proofs,
        ) = {
            let table = registry
                .lock()
                .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
            let Some(entry) = table.get(&identity) else {
                return Ok(false);
            };
            (
                entry.lifecycle_epoch,
                entry.proof_revision,
                Arc::clone(&entry.weak_adapter),
                Arc::clone(&entry.proxy_mapping),
                entry.manager.clone(),
                entry.proxy_managers.clone(),
            )
        };
        let pristine = (|| -> PyResult<Option<bool>> {
            let referent = weak_adapter.bind(py).call0()?;
            let manager = adapter.getattr(intern!(py, "poolmanager"))?;
            let proxy_managers = adapter.getattr(intern!(py, "proxy_manager"))?;
            let Ok(proxy_managers) = proxy_managers.cast_exact::<PyDict>() else {
                return Ok(Some(false));
            };
            if !proxy_managers.as_any().is(proxy_mapping.bind(py)) {
                return Ok(Some(false));
            }
            let snapshot = proxy_managers.copy()?;
            if snapshot.len() != proxy_proofs.len() {
                return Ok(Some(false));
            }
            for (url, current) in snapshot.iter() {
                if !url.is_exact_instance_of::<PyString>() {
                    return Ok(Some(false));
                }
                let url_text = url.extract::<String>()?;
                let Some(expected) = proxy_proofs.get(&url_text) else {
                    return Ok(Some(false));
                };
                if !manager_proof_is_pristine(py, &current, expected)? {
                    return Ok(Some(false));
                }
            }
            if !manager_proof_is_pristine(py, &manager, &direct_manager)? {
                return Ok(Some(false));
            }
            let current_proxy_managers = adapter.getattr(intern!(py, "proxy_manager"))?;
            let Ok(current_proxy_managers) = current_proxy_managers.cast_exact::<PyDict>() else {
                return Ok(Some(false));
            };
            if !current_proxy_managers.as_any().is(proxy_mapping.bind(py)) {
                return Ok(Some(false));
            }
            let current_snapshot = current_proxy_managers.copy()?;
            if !exact_dict_snapshot_is_current(&snapshot, &current_snapshot)? {
                return Ok(None);
            }
            Ok(Some(
                referent.is(adapter)
                    && direct_manager.proof.manager.bind(py).is(&manager)
                    && manager_identity_is_pristine(py, &manager)?
                    && manager_configuration_is_pristine(adapter, &manager)?
                    && manager_pool_count(&manager)? == direct_manager.pools.visible_pool_count,
            ))
        })()?;
        let Some(pristine) = pristine else {
            continue;
        };
        let table = registry
            .lock()
            .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
        let Some(entry) = table.get(&identity) else {
            return Ok(false);
        };
        if entry.lifecycle_epoch != lifecycle_epoch {
            return Ok(false);
        }
        if entry.proof_revision != proof_revision {
            drop(table);
            continue;
        }
        if entry.proxy_mapping.as_ptr() != proxy_mapping.as_ptr() {
            return Ok(false);
        }
        drop(table);
        return Ok(pristine);
    }
    Ok(false)
}

#[pyfunction]
fn _adapter_register_trial(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    callback: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    ensure_adapter_process(py)?;
    if !adapter
        .get_type()
        .as_any()
        .is(adapter_state(py)?.adapter_type.bind(py))
    {
        return Ok(false);
    }
    let identity = python_identity(py, adapter)?;
    let table = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    let existing_reference = {
        let table = table
            .lock()
            .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
        table
            .get(&identity)
            .map(|entry| Arc::clone(&entry.weak_adapter))
    };
    if let Some(existing_reference) = existing_reference
        && existing_reference.bind(py).call0()?.is(adapter)
    {
        return registered_adapter_pristine(py, adapter);
    }
    let _walk = WalkMemo::begin();
    let manager = adapter.getattr(intern!(py, "poolmanager"))?;
    if !manager_identity_is_pristine(py, &manager)? {
        return Ok(false);
    }
    let proxy_managers = adapter.getattr(intern!(py, "proxy_manager"))?;
    let Ok(proxy_managers) = proxy_managers.cast_exact::<PyDict>() else {
        return Ok(false);
    };
    if !proxy_managers.is_empty() {
        return Ok(false);
    }
    let proxy_mapping = Arc::new(proxy_managers.clone().into_any().unbind());
    let weak_adapter = PyModule::import(py, "weakref")?
        .getattr(intern!(py, "ref"))?
        .call1((adapter, callback))?
        .unbind();
    let state = adapter_state(py)?;
    let Some(manager_proof) = manager_record(
        &manager,
        &state.http_pool_classes_by_scheme,
        &state.key_fn_by_scheme,
    )?
    else {
        return Ok(false);
    };
    // Every send compares the manager with this record. Checking the manager
    // after recording it therefore also covers a change made in between.
    if !manager_configuration_is_pristine(adapter, &manager)? || !manager_is_as_built(py, &manager)?
    {
        return Ok(false);
    }
    let mut table = table
        .lock()
        .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
    let previous = table.insert(
        identity,
        SideEntry {
            lifecycle_epoch: next_adapter_lifecycle_epoch(),
            admission_revision: 0,
            proof_revision: 0,
            weak_adapter: Arc::new(weak_adapter),
            proxy_mapping,
            manager: manager_proof,
            direct_pools: PoolRealm::default(),
            proxy_pools: HashMap::new(),
            proxy_managers: HashMap::new(),
        },
    );
    drop(table);
    if let Some(previous) = previous {
        clear_realms(previous);
    }
    Ok(true)
}

#[pyfunction]
fn _adapter_reference_trial(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
) -> PyResult<Option<Py<PyAny>>> {
    ensure_adapter_process(py)?;
    if !adapter
        .get_type()
        .as_any()
        .is(adapter_state(py)?.adapter_type.bind(py))
    {
        return Ok(None);
    }
    let identity = python_identity(py, adapter)?;
    let weak_adapter = {
        let table = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
        let table = table
            .lock()
            .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
        table
            .get(&identity)
            .map(|entry| Arc::clone(&entry.weak_adapter))
    };
    let Some(weak_adapter) = weak_adapter else {
        return Ok(None);
    };
    if !weak_adapter.bind(py).call0()?.is(adapter) {
        return Ok(None);
    }
    Ok(Some(weak_adapter.as_ref().clone_ref(py)))
}

fn record_visible_proxy_manager(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    proxy_url: &str,
    expected_lifecycle_epoch: u64,
    configuration: ProxyManagerConfiguration,
) -> PyResult<bool> {
    let identity = python_identity(py, adapter)?;
    let registry = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    for _ in 0..MANAGER_PROOF_ATTEMPTS {
        let (proof_revision, proxy_mapping, expected_managers) = {
            let table = registry
                .lock()
                .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
            let Some(entry) = table.get(&identity) else {
                return Ok(false);
            };
            if entry.lifecycle_epoch != expected_lifecycle_epoch {
                return Ok(false);
            }
            (
                entry.proof_revision,
                Arc::clone(&entry.proxy_mapping),
                entry.proxy_managers.clone(),
            )
        };
        let proxy_managers = adapter.getattr("proxy_manager")?;
        let Ok(proxy_managers) = proxy_managers.cast_exact::<PyDict>() else {
            return Ok(false);
        };
        if !proxy_managers.as_any().is(proxy_mapping.bind(py)) {
            return Ok(false);
        }
        let visible_snapshot = proxy_managers.copy()?;
        let mut target_manager_address = None;
        let mut visible_managers = HashMap::with_capacity(visible_snapshot.len());
        for (url, manager) in visible_snapshot.iter() {
            if !url.is_exact_instance_of::<PyString>() {
                return Ok(false);
            }
            let url_text = url.extract::<String>()?;
            if url_text == proxy_url {
                target_manager_address = Some(manager.as_ptr());
            }
            let record = if let Some(expected) = expected_managers.get(&url_text) {
                if expected.proof.manager.as_ptr() != manager.as_ptr()
                    || !manager_immutable_proof_is_pristine(py, &manager, expected.proof.as_ref())?
                {
                    return Ok(false);
                }
                let Some(pools) = stable_manager_pools_proof(&manager)? else {
                    return Ok(false);
                };
                ManagerRecord {
                    proof: Arc::clone(&expected.proof),
                    pools,
                }
            } else {
                if !canonical_proxy_manager_is_pristine(py, adapter, &url, &manager, configuration)?
                {
                    return Ok(false);
                }
                let state = adapter_state(py)?;
                let pool_classes_by_scheme = if url_text.to_ascii_lowercase().starts_with("socks") {
                    let Some(proof) = &state.socks_pool_classes_by_scheme else {
                        return Ok(false);
                    };
                    proof
                } else {
                    &state.http_pool_classes_by_scheme
                };
                let Some(record) =
                    manager_proof(&manager, pool_classes_by_scheme, &state.key_fn_by_scheme)?
                else {
                    return Ok(false);
                };
                record
            };
            visible_managers.insert(url_text, record);
        }
        if target_manager_address.is_none()
            || visible_managers.get(proxy_url).is_none_or(|manager| {
                Some(manager.proof.manager.as_ptr()) != target_manager_address
            })
        {
            return Ok(false);
        }
        if expected_managers.iter().any(|(url, expected)| {
            visible_managers.get(url).is_none_or(|manager| {
                manager.proof.manager.as_ptr() != expected.proof.manager.as_ptr()
            })
        }) {
            return Ok(false);
        }
        for (url, record) in &visible_managers {
            let Some(manager) = visible_snapshot.get_item(url)? else {
                return Ok(false);
            };
            if !manager_immutable_proof_is_pristine(py, &manager, record.proof.as_ref())? {
                return Ok(false);
            }
            if !manager_proof_is_pristine(py, &manager, record)? {
                return Ok(false);
            }
        }
        let current_proxy_managers = adapter.getattr("proxy_manager")?;
        let Ok(current_proxy_managers) = current_proxy_managers.cast_exact::<PyDict>() else {
            return Ok(false);
        };
        if !current_proxy_managers.as_any().is(proxy_mapping.bind(py)) {
            return Ok(false);
        }
        let current_snapshot = current_proxy_managers.copy()?;
        if !exact_dict_snapshot_is_current(&visible_snapshot, &current_snapshot)? {
            continue;
        }
        let mut table = registry
            .lock()
            .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
        let Some(entry) = table.get_mut(&identity) else {
            return Ok(false);
        };
        if entry.lifecycle_epoch != expected_lifecycle_epoch {
            return Ok(false);
        }
        if entry.proof_revision != proof_revision {
            drop(table);
            drop(visible_managers);
            continue;
        }
        if entry.proxy_mapping.as_ptr() != proxy_mapping.as_ptr() {
            return Ok(false);
        }
        if entry.proxy_managers.len() != expected_managers.len()
            || entry.proxy_managers.iter().any(|(url, current)| {
                expected_managers.get(url).is_none_or(|expected| {
                    current.proof.manager.as_ptr() != expected.proof.manager.as_ptr()
                })
            })
        {
            return Ok(false);
        }
        let previous = std::mem::replace(&mut entry.proxy_managers, visible_managers);
        entry.proof_revision = entry.proof_revision.wrapping_add(1);
        drop(table);
        drop(previous);
        return Ok(true);
    }
    Ok(false)
}

fn record_visible_direct_manager(
    identity: usize,
    expected_lifecycle_epoch: u64,
    manager: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    let registry = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    for _ in 0..MANAGER_PROOF_ATTEMPTS {
        let (proof_revision, recorded) = {
            let table = registry
                .lock()
                .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
            let Some(entry) = table.get(&identity) else {
                return Ok(false);
            };
            if entry.lifecycle_epoch != expected_lifecycle_epoch
                || entry.manager.proof.manager.as_ptr() != manager.as_ptr()
            {
                return Ok(false);
            }
            (entry.proof_revision, Arc::clone(&entry.manager.pools))
        };
        // A reused pool leaves the visible container as it was recorded, and a
        // record that still describes it needs no replacement.
        if manager_pools_proof_is_pristine(manager.py(), manager, recorded.as_ref())? {
            return Ok(true);
        }
        let Some(pools) = stable_manager_pools_proof(manager)? else {
            return Ok(false);
        };
        let mut table = registry
            .lock()
            .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
        let Some(entry) = table.get_mut(&identity) else {
            return Ok(false);
        };
        if entry.lifecycle_epoch != expected_lifecycle_epoch
            || entry.manager.proof.manager.as_ptr() != manager.as_ptr()
        {
            return Ok(false);
        }
        if entry.proof_revision != proof_revision {
            drop(table);
            drop(pools);
            continue;
        }
        let previous = std::mem::replace(&mut entry.manager.pools, pools);
        entry.proof_revision = entry.proof_revision.wrapping_add(1);
        drop(table);
        drop(previous);
        return Ok(true);
    }
    Ok(false)
}

#[pyfunction]
fn _adapter_drop_trial(py: Python<'_>, identity: usize) -> PyResult<usize> {
    ensure_adapter_process(py)?;
    let table = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut table = table
        .lock()
        .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
    let Some(entry) = table.remove(&identity) else {
        return Ok(0);
    };
    let count = realm_pool_count(&entry);
    drop(table);
    clear_realms(entry);
    Ok(count)
}

#[pyfunction]
fn _adapter_drop_reference_trial(
    py: Python<'_>,
    identity: usize,
    reference: &Bound<'_, PyAny>,
) -> PyResult<usize> {
    ensure_adapter_process(py)?;
    let table = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut table = table
        .lock()
        .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
    let matches = table
        .get(&identity)
        .is_some_and(|entry| entry.weak_adapter.bind(py).is(reference));
    if !matches {
        return Ok(0);
    }
    let Some(entry) = table.remove(&identity) else {
        return Ok(0);
    };
    let count = realm_pool_count(&entry);
    drop(table);
    clear_realms(entry);
    Ok(count)
}

fn realm_pool_count(entry: &SideEntry) -> usize {
    entry.direct_pools.pools.len()
        + entry
            .proxy_pools
            .values()
            .map(|realm| realm.pools.len())
            .sum::<usize>()
}

fn clear_realms(entry: SideEntry) {
    clear_realm(entry.direct_pools);
    for realm in entry.proxy_pools.into_values() {
        clear_realm(realm);
    }
}

fn clear_realm(realm: PoolRealm) {
    for pool in realm.pools.values() {
        pool.clear();
    }
}

fn reap_adapter_pools(py: Python<'_>) -> PyResult<()> {
    ensure_adapter_process(py)?;
    let registry = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    let candidates = {
        let table = registry
            .lock()
            .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
        table
            .iter()
            .map(|(identity, entry)| {
                (
                    *identity,
                    entry.lifecycle_epoch,
                    Arc::clone(&entry.weak_adapter),
                )
            })
            .collect::<Vec<_>>()
    };
    let mut dead = Vec::new();
    for (identity, lifecycle_epoch, weak_adapter) in candidates {
        if weak_adapter.bind(py).call0()?.is_none() {
            dead.push((identity, lifecycle_epoch));
        }
    }
    let mut removed = Vec::new();
    let mut table = registry
        .lock()
        .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
    for (identity, lifecycle_epoch) in dead {
        if table
            .get(&identity)
            .is_some_and(|entry| entry.lifecycle_epoch == lifecycle_epoch)
            && let Some(entry) = table.remove(&identity)
        {
            removed.push(entry);
        }
    }
    drop(table);
    for entry in removed {
        clear_realms(entry);
    }
    Ok(())
}

fn adapter_pool(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    input: &NativeSendInput,
) -> PyResult<Result<AdapterPoolSelection, String>> {
    ensure_adapter_process(py)?;
    reap_adapter_pools(py)?;
    let identity = python_identity(py, adapter)?;
    let poolmanager = adapter.getattr(intern!(py, "poolmanager"))?;
    let registry = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    let (lifecycle_epoch, weak_adapter, manager_address, has_pool) = {
        let table = registry
            .lock()
            .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
        let Some(entry) = table.get(&identity) else {
            return Ok(Err(
                "adapter was not registered at initialization".to_owned()
            ));
        };
        let realm = match input.selected_proxy.as_deref() {
            Some(proxy) => entry.proxy_pools.get(proxy),
            None => Some(&entry.direct_pools),
        };
        (
            entry.lifecycle_epoch,
            Arc::clone(&entry.weak_adapter),
            entry.manager.proof.manager.as_ptr(),
            realm.is_some_and(|realm| realm.pools.contains_key(&input.pool_key)),
        )
    };
    let referent = weak_adapter.bind(py).call0()?;
    if !referent.is(adapter) || manager_address != poolmanager.as_ptr() {
        return Ok(Err("visible pool manager identity changed".to_owned()));
    }
    let candidate = if has_pool {
        None
    } else {
        Some(Arc::new(
            AdapterPool::new(
                input.pool_maxsize,
                input.pool_block,
                input.proxy.clone(),
                input.tls.clone(),
                input.timeout,
            )
            .map_err(|error| PyRuntimeError::new_err(error.to_string()))?,
        ))
    };
    let mut evicted = Vec::new();
    let mut table = registry
        .lock()
        .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
    let Some(entry) = table.get_mut(&identity) else {
        return Ok(Err(
            "adapter pool state disappeared during admission".to_owned()
        ));
    };
    if entry.lifecycle_epoch != lifecycle_epoch
        || entry.manager.proof.manager.as_ptr() != manager_address
    {
        return Ok(Err("adapter pool state changed during admission".to_owned()));
    }
    let realm = match input.selected_proxy.as_deref() {
        Some(proxy) => entry.proxy_pools.entry(proxy.to_owned()).or_default(),
        None => &mut entry.direct_pools,
    };
    let pool = if let Some(pool) = realm.pools.get(&input.pool_key) {
        Arc::clone(pool)
    } else {
        let pool = candidate.expect("missing adapter pool candidate");
        while realm.pools.len() >= input.pool_connections && input.pool_connections > 0 {
            let Some(evicted_key) = realm.order.pop_front() else {
                break;
            };
            if let Some(pool) = realm.pools.remove(&evicted_key) {
                evicted.push(pool);
            }
        }
        if input.pool_connections > 0 {
            realm
                .pools
                .insert(input.pool_key.clone(), Arc::clone(&pool));
        }
        pool
    };
    realm.order.retain(|key| key != &input.pool_key);
    if input.pool_connections > 0 {
        realm.order.push_back(input.pool_key.clone());
    }
    entry.admission_revision = entry.admission_revision.wrapping_add(1);
    drop(table);
    for pool in evicted {
        pool.clear();
    }
    Ok(Ok(AdapterPoolSelection {
        pool,
        identity,
        lifecycle_epoch,
    }))
}

fn core_history(snapshot: &[HistorySnapshot]) -> Vec<RetryHistory> {
    snapshot
        .iter()
        .map(|item| RetryHistory {
            reason: match (item.status, item.redirect_location.as_ref()) {
                (Some(status), Some(_)) => RetryReason::Redirect { status },
                (Some(status), None) => RetryReason::Status { status },
                (None, _) => RetryReason::Other,
            },
            method: item.method.clone(),
            url: item.url.clone(),
            redirect_location: item.redirect_location.clone(),
        })
        .collect()
}

/// Python classes the response bridge constructs for every send, resolved once
/// per interpreter instead of imported per request.
struct ResponseHelperState {
    header_dict: Py<PyAny>,
    http_message: Py<PyAny>,
    simple_namespace: Py<PyAny>,
}

static RESPONSE_HELPERS: PyOnceLock<ResponseHelperState> = PyOnceLock::new();

fn response_helpers(py: Python<'_>) -> PyResult<&ResponseHelperState> {
    RESPONSE_HELPERS.get_or_try_init(py, || {
        Ok(ResponseHelperState {
            header_dict: PyModule::import(py, "urllib3._collections")?
                .getattr(intern!(py, "HTTPHeaderDict"))?
                .unbind(),
            http_message: PyModule::import(py, "http.client")?
                .getattr(intern!(py, "HTTPMessage"))?
                .unbind(),
            simple_namespace: PyModule::import(py, "types")?
                .getattr(intern!(py, "SimpleNamespace"))?
                .unbind(),
        })
    })
}

/// Decode one header byte string the way `http.client` does: every byte maps to
/// the code point with the same value.
fn header_text(value: &[u8]) -> String {
    let mut text = String::with_capacity(value.len());
    for byte in value {
        text.push(char::from(*byte));
    }
    text
}

fn response_headers(py: Python<'_>, headers: &[(String, Vec<u8>)]) -> PyResult<Py<PyAny>> {
    let result = response_helpers(py)?.header_dict.bind(py).call0()?;
    for (name, value) in headers {
        result.call_method1(intern!(py, "add"), (name, header_text(value)))?;
    }
    Ok(result.unbind())
}

fn normalized_response_headers(py: Python<'_>, headers: &HeaderMap) -> PyResult<Py<PyAny>> {
    let raw = headers
        .iter()
        .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
        .collect::<Vec<_>>();
    response_headers(py, &raw)
}

fn original_response(py: Python<'_>, headers: &[(String, Vec<u8>)]) -> PyResult<Py<PyAny>> {
    let helpers = response_helpers(py)?;
    let message = helpers.http_message.bind(py).call0()?;
    for (name, value) in headers {
        message.call_method1(intern!(py, "set_raw"), (name, header_text(value)))?;
    }
    let kwargs = PyDict::new(py);
    kwargs.set_item(intern!(py, "msg"), message)?;
    Ok(helpers
        .simple_namespace
        .bind(py)
        .call((), Some(&kwargs))?
        .unbind())
}

fn retry_after(py: Python<'_>, retry: &Bound<'_, PyAny>, headers: &HeaderMap) -> PyResult<f64> {
    if !headers.contains_key("retry-after") {
        return Ok(0.0);
    }
    let kwargs = PyDict::new(py);
    kwargs.set_item("headers", normalized_response_headers(py, headers)?)?;
    let response = response_helpers(py)?
        .simple_namespace
        .bind(py)
        .call((), Some(&kwargs))?;
    let value = retry.call_method1("get_retry_after", (response,))?;
    if value.is_none() {
        Ok(0.0)
    } else {
        value.extract::<f64>()
    }
}

fn sleep_before_retry(py: Python<'_>, state: &RetryState, retry_after: f64) -> PyResult<()> {
    if retry_after > 0.0 {
        PyModule::import(py, "time")?
            .getattr("sleep")?
            .call1((retry_after,))?;
        return Ok(());
    }
    let random_unit = if state.should_observe_random() {
        PyModule::import(py, "random")?
            .getattr("random")?
            .call0()?
            .extract::<f64>()?
    } else {
        0.0
    };
    let backoff = state.backoff(random_unit);
    let delay = backoff;
    if delay > 0.0 {
        PyModule::import(py, "time")?
            .getattr("sleep")?
            .call1((delay,))?;
    }
    Ok(())
}

fn drain_response(py: Python<'_>, response: AdapterResponse) -> PyResult<()> {
    let body = response.into_raw_body();
    let drained = run_exchange(
        py,
        async move { body.read_async(None, true).await },
        Start::MayBeReady,
    )?;
    let _ = drained;
    Ok(())
}

fn redirect_location(status: u16, headers: &HeaderMap) -> Option<String> {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    headers
        .get("location")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn canonical_adapter_global<'py>(
    py: Python<'py>,
    state: &AdapterState,
    name: &str,
) -> PyResult<Bound<'py, PyAny>> {
    state
        .exception_globals
        .iter()
        .find(|proof| proof.name.bind(py) == name)
        .map(|proof| proof.value.bind(py).clone())
        .ok_or_else(|| PyNameError::new_err(format!("name '{name}' is not defined")))
}

fn live_adapter_global<'py>(
    py: Python<'py>,
    state: &AdapterState,
    name: &str,
) -> PyResult<Bound<'py, PyAny>> {
    if let Some(value) = state.send_globals.bind(py).get_item(name)? {
        return Ok(value);
    }
    state
        .send_builtins
        .bind(py)
        .get_item(name)?
        .ok_or_else(|| PyNameError::new_err(format!("name '{name}' is not defined")))
}

fn live_isinstance(
    py: Python<'_>,
    state: &AdapterState,
    value: &Bound<'_, PyAny>,
    class: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    live_adapter_global(py, state, "isinstance")?
        .call1((value, class))?
        .is_truthy()
}

fn live_reason_isinstance(
    py: Python<'_>,
    state: &AdapterState,
    original: &PyErr,
    class_name: &str,
) -> PyResult<bool> {
    let isinstance = live_adapter_global(py, state, "isinstance")?;
    let reason = original.value(py).getattr("reason")?;
    let class = live_adapter_global(py, state, class_name)?;
    isinstance.call1((reason, class))?.is_truthy()
}

fn canonical_adapter_surrogate(
    py: Python<'_>,
    state: &AdapterState,
    error: &requests::Error,
    pool: &Bound<'_, PyAny>,
    url: &str,
    urllib3_version: &str,
    proxied: bool,
) -> PyResult<PyErr> {
    let transport_kind = error.kind();
    let kind = if proxied
        && matches!(
            error.kind(),
            ErrorKind::Connect | ErrorKind::ConnectTimeout | ErrorKind::Dns
        ) {
        ErrorKind::Proxy
    } else {
        error.kind()
    };
    let message = error.to_string();
    let urllib3_v2 = !urllib3_version.starts_with("1.26.");
    let direct = |name: &str, arguments: &Bound<'_, PyTuple>| -> PyResult<PyErr> {
        Ok(PyErr::from_value(
            canonical_adapter_global(py, state, name)?.call1(arguments.clone())?,
        ))
    };
    let with_source = |error: PyErr, source: &PyErr, explicit_cause: bool| {
        error.set_context(py, Some(source.clone_ref(py)));
        if explicit_cause {
            error.set_cause(py, Some(source.clone_ref(py)));
        }
        error
    };
    let connection = || -> PyResult<Bound<'_, PyAny>> {
        let class = pool.getattr("ConnectionCls")?;
        let host = pool.getattr("host")?;
        let port = pool.getattr("port")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("port", port)?;
        class.call((host,), Some(&kwargs))
    };
    let os_error = || -> PyResult<PyErr> {
        let class = PyModule::import(py, "builtins")?.getattr("OSError")?;
        let value = if let Some(errno) = error.raw_os_error() {
            let detail = PyModule::import(py, "os")?
                .getattr("strerror")?
                .call1((errno,))?;
            class.call1((errno, detail))?
        } else {
            class.call1((message.clone(),))?
        };
        Ok(PyErr::from_value(value))
    };
    let dns_error = || -> PyResult<PyErr> {
        let socket = PyModule::import(py, "socket")?;
        let errno = match error.raw_os_error() {
            Some(errno) => errno,
            None => socket.getattr("EAI_NONAME")?.extract()?,
        };
        let detail = PyModule::import(py, "os")?
            .getattr("strerror")?
            .call1((errno,))?;
        Ok(PyErr::from_value(
            socket.getattr("gaierror")?.call1((errno, detail))?,
        ))
    };
    let max_retry = |reason: PyErr| -> PyResult<PyErr> {
        let exhausted = PyErr::from_value(
            canonical_adapter_global(py, state, "MaxRetryError")?.call1((
                pool,
                url,
                reason.value(py),
            ))?,
        );
        Ok(with_source(exhausted, &reason, urllib3_v2))
    };
    match kind {
        ErrorKind::InvalidUrl | ErrorKind::MissingSchema => {
            direct("LocationValueError", &PyTuple::new(py, [message])?)
        }
        ErrorKind::InvalidHeader => direct("_InvalidHeader", &PyTuple::new(py, [message])?),
        ErrorKind::ReadTimeout => {
            let class = canonical_adapter_global(py, state, "ReadTimeoutError")?;
            Ok(PyErr::from_value(class.call1((
                pool,
                py.None(),
                "Read timed out.",
            ))?))
        }
        ErrorKind::Connect | ErrorKind::Dns => {
            let connection = connection()?;
            let source = if kind == ErrorKind::Dns {
                dns_error()?
            } else {
                os_error()?
            };
            let reason = if kind == ErrorKind::Dns && urllib3_v2 {
                let host = pool.getattr("host")?;
                let reason = PyErr::from_value(
                    PyModule::import(py, "urllib3.exceptions")?
                        .getattr("NameResolutionError")?
                        .call1((host, connection, source.value(py)))?,
                );
                with_source(reason, &source, true)
            } else {
                let detail = format!("Failed to establish a new connection: {}", source.value(py));
                let reason = PyErr::from_value(
                    canonical_adapter_global(py, state, "NewConnectionError")?
                        .call1((connection, detail))?,
                );
                with_source(reason, &source, urllib3_v2)
            };
            max_retry(reason)
        }
        ErrorKind::ConnectTimeout | ErrorKind::Proxy | ErrorKind::Tls | ErrorKind::Handshake => {
            let (reason_name, reason) = match kind {
                ErrorKind::ConnectTimeout => ("ConnectTimeoutError", message.clone()),
                ErrorKind::Proxy => ("_ProxyError", "Unable to connect to proxy".to_owned()),
                ErrorKind::Tls | ErrorKind::Handshake => ("_SSLError", message.clone()),
                _ => unreachable!(),
            };
            let reason = if reason_name == "_ProxyError" {
                let nested = match transport_kind {
                    ErrorKind::Connect | ErrorKind::Dns => {
                        let connection = connection()?;
                        let source = if transport_kind == ErrorKind::Dns {
                            dns_error()?
                        } else {
                            os_error()?
                        };
                        let nested = if transport_kind == ErrorKind::Dns && urllib3_v2 {
                            let host = pool.getattr("host")?;
                            PyErr::from_value(
                                PyModule::import(py, "urllib3.exceptions")?
                                    .getattr("NameResolutionError")?
                                    .call1((host, connection, source.value(py)))?,
                            )
                        } else {
                            let detail = format!(
                                "Failed to establish a new connection: {}",
                                source.value(py)
                            );
                            PyErr::from_value(
                                canonical_adapter_global(py, state, "NewConnectionError")?
                                    .call1((connection, detail))?,
                            )
                        };
                        with_source(nested, &source, urllib3_v2)
                    }
                    ErrorKind::ConnectTimeout => PyErr::from_value(
                        canonical_adapter_global(py, state, "ConnectTimeoutError")?.call1((
                            pool,
                            py.None(),
                            message,
                        ))?,
                    ),
                    _ => PyErr::from_value(
                        canonical_adapter_global(py, state, "ProtocolError")?.call1((message,))?,
                    ),
                };
                let proxy = PyErr::from_value(
                    canonical_adapter_global(py, state, reason_name)?
                        .call1((reason, nested.value(py)))?,
                );
                proxy.set_cause(py, Some(nested));
                proxy
            } else {
                PyErr::from_value(
                    canonical_adapter_global(py, state, reason_name)?.call1((reason,))?,
                )
            };
            max_retry(reason)
        }
        ErrorKind::Send | ErrorKind::Connection => {
            let source = if error.raw_os_error().is_some() {
                os_error()?
            } else {
                PyErr::from_value(
                    PyModule::import(py, "http.client")?
                        .getattr("RemoteDisconnected")?
                        .call1(("Remote end closed connection without response",))?,
                )
            };
            let protocol = PyErr::from_value(
                canonical_adapter_global(py, state, "ProtocolError")?
                    .call1(("Connection aborted.", source.value(py)))?,
            );
            let protocol = with_source(protocol, &source, urllib3_v2);
            let exhausted = PyErr::from_value(
                canonical_adapter_global(py, state, "MaxRetryError")?.call1((
                    pool,
                    url,
                    protocol.value(py),
                ))?,
            );
            exhausted.set_context(py, Some(source));
            if urllib3_v2 {
                exhausted.set_cause(py, Some(protocol));
            }
            Ok(exhausted)
        }
        _ => direct("ProtocolError", &PyTuple::new(py, [message])?),
    }
}

fn canonical_retry_surrogate(
    py: Python<'_>,
    state: &AdapterState,
    message: &str,
    pool: &Bound<'_, PyAny>,
    url: &str,
) -> PyResult<PyErr> {
    let reason = canonical_adapter_global(py, state, "ResponseError")?.call1((message,))?;
    Ok(PyErr::from_value(
        canonical_adapter_global(py, state, "MaxRetryError")?.call1((pool, url, reason))?,
    ))
}

fn raised_adapter_target(
    py: Python<'_>,
    state: &AdapterState,
    target_name: &str,
    original: &PyErr,
    request: Option<&Bound<'_, PyAny>>,
) -> PyResult<PyErr> {
    let target = live_adapter_global(py, state, target_name)?;
    let value = match request {
        Some(request) => {
            let kwargs = PyDict::new(py);
            kwargs.set_item("request", request)?;
            target.call((original.value(py),), Some(&kwargs))?
        }
        None => target.call1((original.value(py),))?,
    };
    let mapped = PyErr::from_value(value);
    mapped.set_context(py, Some(original.clone_ref(py)));
    Ok(mapped)
}

fn simulate_adapter_handlers(
    py: Python<'_>,
    state: &AdapterState,
    original: &PyErr,
    request: &Bound<'_, PyAny>,
) -> PyResult<PyErr> {
    let protocol = live_adapter_global(py, state, "ProtocolError")?;
    let os_error = live_adapter_global(py, state, "OSError")?;
    let first = PyTuple::new(py, [protocol, os_error])?;
    if exception_matches(py, original, first.as_any())? {
        return raised_adapter_target(py, state, "ConnectionError", original, Some(request));
    }

    let max_retry = live_adapter_global(py, state, "MaxRetryError")?;
    if exception_matches(py, original, &max_retry)? {
        if live_reason_isinstance(py, state, original, "ConnectTimeoutError")?
            && !live_reason_isinstance(py, state, original, "NewConnectionError")?
        {
            return raised_adapter_target(py, state, "ConnectTimeout", original, Some(request));
        }
        if live_reason_isinstance(py, state, original, "ResponseError")? {
            return raised_adapter_target(py, state, "RetryError", original, Some(request));
        }
        if live_reason_isinstance(py, state, original, "_ProxyError")? {
            return raised_adapter_target(py, state, "ProxyError", original, Some(request));
        }
        if live_reason_isinstance(py, state, original, "_SSLError")? {
            return raised_adapter_target(py, state, "SSLError", original, Some(request));
        }
        return raised_adapter_target(py, state, "ConnectionError", original, Some(request));
    }

    let closed_pool = live_adapter_global(py, state, "ClosedPoolError")?;
    if exception_matches(py, original, &closed_pool)? {
        return raised_adapter_target(py, state, "ConnectionError", original, Some(request));
    }

    let proxy = live_adapter_global(py, state, "_ProxyError")?;
    if exception_matches(py, original, &proxy)? {
        return raised_adapter_target(py, state, "ProxyError", original, None);
    }

    let ssl = live_adapter_global(py, state, "_SSLError")?;
    let http = live_adapter_global(py, state, "_HTTPError")?;
    let last = PyTuple::new(py, [ssl.clone(), http])?;
    if exception_matches(py, original, last.as_any())? {
        if live_isinstance(py, state, original.value(py), &ssl)? {
            return raised_adapter_target(py, state, "SSLError", original, Some(request));
        }
        let read_timeout = live_adapter_global(py, state, "ReadTimeoutError")?;
        if live_isinstance(py, state, original.value(py), &read_timeout)? {
            return raised_adapter_target(py, state, "ReadTimeout", original, Some(request));
        }
        let invalid_header = live_adapter_global(py, state, "_InvalidHeader")?;
        if live_isinstance(py, state, original.value(py), &invalid_header)? {
            return raised_adapter_target(py, state, "InvalidHeader", original, Some(request));
        }
    }
    Ok(original.clone_ref(py))
}

fn map_adapter_surrogate(
    py: Python<'_>,
    state: &AdapterState,
    original: PyErr,
    request: &Bound<'_, PyAny>,
) -> PyErr {
    match simulate_adapter_handlers(py, state, &original, request) {
        Ok(mapped) => mapped,
        Err(error) => {
            error.set_context(py, Some(original));
            error
        }
    }
}

fn mapped_transport_error(
    py: Python<'_>,
    error: requests::Error,
    request: &Bound<'_, PyAny>,
    pool: &Bound<'_, PyAny>,
    url: &str,
    urllib3_version: &str,
    proxied: bool,
) -> PyErr {
    let state = match adapter_state(py) {
        Ok(state) => state,
        Err(error) => return error,
    };
    let original =
        match canonical_adapter_surrogate(py, state, &error, pool, url, urllib3_version, proxied) {
            Ok(original) => original,
            Err(error) => return error,
        };
    map_adapter_surrogate(py, state, original, request)
}

fn retry_reason(error: &requests::Error) -> RetryReason {
    match error.kind() {
        ErrorKind::Connect | ErrorKind::ConnectTimeout | ErrorKind::Dns => RetryReason::Connect,
        ErrorKind::ReadTimeout
        | ErrorKind::ResponseBody
        | ErrorKind::ChunkedEncoding
        | ErrorKind::Connection
        | ErrorKind::Send => RetryReason::Read,
        _ => RetryReason::Other,
    }
}

fn build_python_response(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    request: &Bound<'_, PyAny>,
    pool: &Bound<'_, PyAny>,
    response: AdapterResponse,
    request_url: &str,
) -> PyResult<Py<PyAny>> {
    let status = response.status().as_u16();
    let reason = response.reason().to_owned();
    let content_encoding = response
        .headers()
        .get("content-encoding")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let overflowing_content_length = overflowing_content_length(response.raw_headers());
    let headers = response_headers(py, response.raw_headers())?;
    let original_response = original_response(py, response.raw_headers())?;
    let raw = new_native_raw(
        py,
        NativeAdapterRaw {
            origin_thread: std::thread::current().id(),
            body: Some(Mutex::new(response.into_raw_body())),
            pool: pool.clone().unbind(),
            content_encoding,
            decoder: None,
            decoded: Vec::new(),
            decoded_offset: 0,
            decoder_eof: false,
            decode_started: false,
            decode_failed: false,
            status,
            reason,
            headers,
            original_response,
            overflowing_content_length,
            closed: false,
            terminal_error: None,
        },
    )?;
    raw.setattr("_request_url", request_url)?;
    Ok(adapter
        .call_method1(intern!(py, "build_response"), (request, raw))?
        .unbind())
}

fn overflowing_content_length(headers: &[(String, Vec<u8>)]) -> Option<String> {
    if headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("transfer-encoding")
            && value
                .split(|byte| *byte == b',')
                .any(|coding| trim_http_ows(coding).eq_ignore_ascii_case(b"chunked"))
    }) {
        return None;
    }
    let mut declared: Option<&[u8]> = None;
    for (_, value) in headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
    {
        for token in value.split(|byte| *byte == b',') {
            let token = trim_http_ows(token);
            if token.is_empty() || !token.iter().all(u8::is_ascii_digit) {
                return None;
            }
            let canonical = token
                .iter()
                .position(|byte| *byte != b'0')
                .map_or(&token[token.len() - 1..], |start| &token[start..]);
            if declared.is_some_and(|declared| declared != canonical) {
                return None;
            }
            declared = Some(canonical);
        }
    }
    let declared = std::str::from_utf8(declared?).ok()?;
    declared
        .parse::<u64>()
        .is_err()
        .then(|| declared.to_owned())
}

fn trim_http_ows(mut bytes: &[u8]) -> &[u8] {
    while bytes
        .first()
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        bytes = &bytes[1..];
    }
    while bytes
        .last()
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes
}

#[allow(clippy::too_many_arguments)] // Mirrors HTTPAdapter.send's public signature.
fn native_adapter_leaf(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    request: &Bound<'_, PyAny>,
    stream: bool,
    timeout: &Bound<'_, PyAny>,
    verify: &Bound<'_, PyAny>,
    cert: &Bound<'_, PyAny>,
    proxies: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let _ = stream;
    if verify.is_exact_instance_of::<PyBool>() && !verify.extract::<bool>()? {
        return Ok(py.NotImplemented());
    }
    let input = match native_send_input(py, adapter, request, timeout, verify, cert, proxies)? {
        Ok(input) => input,
        Err(_) => return Ok(py.NotImplemented()),
    };
    // The native side table and pool must be usable before the first
    // manager/cache callback. From manager entry onward the send is committed
    // and must never replay through retained Python.
    let selection = match adapter_pool(py, adapter, &input)? {
        Ok(selection) => selection,
        Err(_) => return Ok(py.NotImplemented()),
    };
    let pool = Arc::clone(&selection.pool);
    let python_pool = if let Some(proxy) = &input.selected_proxy {
        let manager = adapter.call_method1(intern!(py, "proxy_manager_for"), (proxy,))?;
        let python_pool =
            manager.call_method1(intern!(py, "connection_from_url"), (&input.url,))?;
        if !record_visible_proxy_manager(
            py,
            adapter,
            proxy,
            selection.lifecycle_epoch,
            ProxyManagerConfiguration::from(&input),
        )? {
            return Err(PyRuntimeError::new_err(
                "proxy manager state changed after native send commitment",
            ));
        }
        python_pool
    } else {
        let manager = adapter.getattr(intern!(py, "poolmanager"))?;
        if let Some(pool) = routed_direct_pool(
            selection.identity,
            selection.lifecycle_epoch,
            &manager,
            &input.url,
        )? {
            pool
        } else {
            let python_pool =
                manager.call_method1(intern!(py, "connection_from_url"), (&input.url,))?;
            if !record_visible_direct_manager(
                selection.identity,
                selection.lifecycle_epoch,
                &manager,
            )? {
                return Err(PyRuntimeError::new_err(
                    "adapter pool state changed after native send commitment",
                ));
            }
            record_direct_route(selection.identity, &manager, &input.url, &python_pool)?;
            python_pool
        }
    };
    let retry_object = adapter.getattr(intern!(py, "max_retries"))?;
    let mut retry_state = RetryState::with_history(
        input.retry.policy.clone(),
        core_history(&input.retry.history),
    );

    loop {
        let method = input.method.clone();
        let url = if matches!(input.proxy.as_ref(), Some(Proxy::Http(_) | Proxy::Https(_)))
            && input.urllib3_url.starts_with("http://")
        {
            input.urllib3_url.clone()
        } else {
            input.url.clone()
        };
        let headers = input.headers.clone();
        let header_names = input.header_names.clone();
        let body = input
            .body
            .clone()
            .map_or(BodySource::Empty, BodySource::from);
        let timeout = input.timeout;
        let pool = Arc::clone(&pool);
        let attempt = run_exchange(
            py,
            async move {
                pool.send_async(method, &url, headers, header_names, body, timeout)
                    .await
            },
            Start::Waits,
        )?;
        let response = match attempt {
            Ok(response) => response,
            Err(error) => {
                let reason = retry_reason(&error);
                if error.kind() == ErrorKind::InvalidHeader {
                    return Err(mapped_transport_error(
                        py,
                        error,
                        request,
                        &python_pool,
                        &input.urllib3_url,
                        &input.retry.version,
                        input.selected_proxy.is_some(),
                    ));
                }
                if matches!(reason, RetryReason::Read)
                    && !retry_state.allows_method(&input.method_name)
                {
                    return Err(mapped_transport_error(
                        py,
                        error,
                        request,
                        &python_pool,
                        &input.urllib3_url,
                        &input.retry.version,
                        input.selected_proxy.is_some(),
                    ));
                }
                match retry_state.increment(reason, &input.method_name, &input.url, None) {
                    Ok(next) => {
                        retry_state = next;
                        sleep_before_retry(py, &retry_state, 0.0)?;
                        continue;
                    }
                    Err(_) => {
                        return Err(mapped_transport_error(
                            py,
                            error,
                            request,
                            &python_pool,
                            &input.urllib3_url,
                            &input.retry.version,
                            input.selected_proxy.is_some(),
                        ));
                    }
                }
            }
        };
        let status = response.status().as_u16();
        let location = redirect_location(status, response.headers());
        let has_retry_after = response
            .headers()
            .get("retry-after")
            .is_some_and(|value| !value.as_bytes().is_empty());
        if !retry_state.is_retry(&input.method_name, status, has_retry_after) {
            return build_python_response(
                py,
                adapter,
                request,
                &python_pool,
                response,
                &input.urllib3_url,
            );
        }
        let incremented = retry_state.increment(
            RetryReason::Status { status },
            &input.method_name,
            &input.url,
            location.as_deref(),
        );
        let next = match incremented {
            Ok(next) => next,
            Err(_) if input.retry.policy.raise_on_status => {
                drain_response(py, response)?;
                let message = format!("too many {status} responses");
                let state = adapter_state(py)?;
                let original = canonical_retry_surrogate(
                    py,
                    state,
                    &message,
                    &python_pool,
                    &input.urllib3_url,
                )?;
                return Err(map_adapter_surrogate(py, state, original, request));
            }
            Err(_) => {
                return build_python_response(
                    py,
                    adapter,
                    request,
                    &python_pool,
                    response,
                    &input.urllib3_url,
                );
            }
        };
        let headers = response.headers().clone();
        drain_response(py, response)?;
        let retry_after = if input.retry.policy.respect_retry_after && has_retry_after {
            retry_after(py, &retry_object, &headers)?
        } else {
            0.0
        };
        retry_state = next;
        sleep_before_retry(py, &retry_state, retry_after)?;
    }
}

pub(crate) enum PublicSessionSend<'py> {
    Compatibility {
        session: &'py Bound<'py, PyAny>,
        args: &'py Bound<'py, PyTuple>,
        kwargs: &'py Bound<'py, PyDict>,
    },
    Adapter {
        adapter: &'py Bound<'py, PyAny>,
        request: &'py Bound<'py, PyAny>,
        stream: bool,
        timeout: &'py Bound<'py, PyAny>,
        verify: &'py Bound<'py, PyAny>,
        cert: &'py Bound<'py, PyAny>,
        proxies: &'py Bound<'py, PyAny>,
    },
}

pub(crate) fn send_from_session(
    py: Python<'_>,
    send: PublicSessionSend<'_>,
) -> PyResult<Py<PyAny>> {
    match send {
        PublicSessionSend::Compatibility {
            session,
            args,
            kwargs,
        } => {
            let sessions = PyModule::import(py, "requests.sessions")?;
            let compatibility = sessions.getattr("_SESSION_FACADE_COMPAT_SEND")?;
            let mut items = Vec::with_capacity(args.len() + 1);
            items.push(session.clone());
            items.extend(args.try_iter()?.collect::<PyResult<Vec<_>>>()?);
            let positional = PyTuple::new(py, items)?;
            Ok(compatibility.call(positional, Some(kwargs))?.unbind())
        }
        PublicSessionSend::Adapter {
            adapter,
            request,
            stream,
            timeout,
            verify,
            cert,
            proxies,
        } => {
            let _pump_guard = crate::sessions::PublicPumpGuard::enter_if_absent();
            let _leaf_guard = crate::sessions::enter_public_adapter_leaf();
            native_adapter_leaf(py, adapter, request, stream, timeout, verify, cert, proxies)
        }
    }
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
fn _adapter_send_trial(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    request: &Bound<'_, PyAny>,
    stream: bool,
    timeout: &Bound<'_, PyAny>,
    verify: &Bound<'_, PyAny>,
    cert: &Bound<'_, PyAny>,
    proxies: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    send_from_session(
        py,
        PublicSessionSend::Adapter {
            adapter,
            request,
            stream,
            timeout,
            verify,
            cert,
            proxies,
        },
    )
}

#[pyfunction]
fn _adapter_facade_trial(
    py: Python<'_>,
    adapter: &Bound<'_, PyAny>,
    operation: &str,
    args: &Bound<'_, PyTuple>,
    kwargs: &Bound<'_, PyDict>,
) -> PyResult<Py<PyAny>> {
    if operation != "send" || args.is_empty() {
        return Ok(py.NotImplemented());
    }
    let request = args.get_item(0)?;
    let stream = kwargs
        .get_item(intern!(py, "stream"))?
        .map(|value| value.extract::<bool>())
        .transpose()?
        .unwrap_or(false);
    let none = py.None();
    let default_verify = PyBool::new(py, true).to_owned().into_any();
    let timeout = kwargs
        .get_item(intern!(py, "timeout"))?
        .unwrap_or_else(|| none.bind(py).clone());
    let verify = kwargs
        .get_item(intern!(py, "verify"))?
        .unwrap_or_else(|| default_verify.clone());
    let cert = kwargs
        .get_item(intern!(py, "cert"))?
        .unwrap_or_else(|| none.bind(py).clone());
    let proxies = kwargs
        .get_item(intern!(py, "proxies"))?
        .unwrap_or_else(|| none.bind(py).clone());
    let empty_proxies = PyDict::new(py).into_any();
    let proxies = if proxies.is_truthy()? {
        proxies
    } else {
        empty_proxies
    };
    send_from_session(
        py,
        PublicSessionSend::Adapter {
            adapter,
            request: &request,
            stream,
            timeout: &timeout,
            verify: &verify,
            cert: &cert,
            proxies: &proxies,
        },
    )
}

#[pyfunction]
fn _adapter_close_trial(py: Python<'_>, adapter: &Bound<'_, PyAny>) -> PyResult<usize> {
    ensure_adapter_process(py)?;
    if !adapter
        .get_type()
        .as_any()
        .is(adapter_state(py)?.adapter_type.bind(py))
    {
        return Ok(0);
    }
    let identity = python_identity(py, adapter)?;
    reap_adapter_pools(py)?;
    let registry = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    for _ in 0..MANAGER_PROOF_ATTEMPTS {
        let (lifecycle_epoch, admission_revision, proof_revision, manager, proxy_managers) = {
            let table = registry
                .lock()
                .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
            let Some(entry) = table.get(&identity) else {
                return Ok(0);
            };
            (
                entry.lifecycle_epoch,
                entry.admission_revision,
                entry.proof_revision,
                entry.manager.clone(),
                entry.proxy_managers.clone(),
            )
        };
        let Some(manager_pools) = stable_manager_pools_proof(manager.proof.manager.bind(py))?
        else {
            return Err(PyRuntimeError::new_err(
                "adapter pool state changed while closing",
            ));
        };
        let mut proxy_pools = Vec::with_capacity(proxy_managers.len());
        for (url, manager) in &proxy_managers {
            let Some(pools) = stable_manager_pools_proof(manager.proof.manager.bind(py))? else {
                return Err(PyRuntimeError::new_err(
                    "adapter pool state changed while closing",
                ));
            };
            proxy_pools.push((url.clone(), manager.proof.manager.as_ptr(), pools));
        }
        let mut table = registry
            .lock()
            .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
        let Some(entry) = table.get_mut(&identity) else {
            return Ok(0);
        };
        if entry.lifecycle_epoch != lifecycle_epoch {
            return Err(PyRuntimeError::new_err(
                "adapter pool state changed while closing",
            ));
        }
        if entry.admission_revision != admission_revision {
            return Err(PyRuntimeError::new_err(
                "adapter pool state changed while closing",
            ));
        }
        if entry.proof_revision != proof_revision {
            drop(table);
            drop(manager_pools);
            drop(proxy_pools);
            continue;
        }
        if entry.manager.proof.manager.as_ptr() != manager.proof.manager.as_ptr()
            || entry.proxy_managers.len() != proxy_pools.len()
            || proxy_pools.iter().any(|(url, address, _)| {
                entry
                    .proxy_managers
                    .get(url)
                    .is_none_or(|manager| manager.proof.manager.as_ptr() != *address)
            })
        {
            return Err(PyRuntimeError::new_err(
                "adapter pool state changed while closing",
            ));
        }
        let count = realm_pool_count(entry);
        let direct_pools = std::mem::take(&mut entry.direct_pools);
        let proxy_realms = std::mem::take(&mut entry.proxy_pools);
        let mut previous_proofs = vec![std::mem::replace(&mut entry.manager.pools, manager_pools)];
        for (url, _, pools) in proxy_pools {
            let manager = entry
                .proxy_managers
                .get_mut(&url)
                .expect("validated proxy manager disappeared");
            previous_proofs.push(std::mem::replace(&mut manager.pools, pools));
        }
        entry.lifecycle_epoch = next_adapter_lifecycle_epoch();
        entry.proof_revision = entry.proof_revision.wrapping_add(1);
        drop(table);
        drop(previous_proofs);
        clear_realm(direct_pools);
        for realm in proxy_realms.into_values() {
            clear_realm(realm);
        }
        return Ok(count);
    }
    Err(PyRuntimeError::new_err(
        "adapter pool state changed while closing",
    ))
}

#[pyfunction]
fn _adapter_pool_side_table_trial(py: Python<'_>) -> PyResult<usize> {
    ensure_adapter_process(py)?;
    let table = ADAPTER_POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    let table = table
        .lock()
        .map_err(|_| PyRuntimeError::new_err("adapter pool table lock poisoned"))?;
    let _ = py;
    Ok(table
        .values()
        .filter(|entry| realm_pool_count(entry) != 0)
        .count())
}

impl NativeAdapterRaw {
    fn ensure_origin_thread(&self) -> PyResult<()> {
        if std::thread::current().id() != self.origin_thread {
            return Err(PyRuntimeError::new_err(
                "native response accessed outside its creating OS thread",
            ));
        }
        Ok(())
    }

    fn finish_body_failure(&mut self) {
        self.body = None;
        self.closed = true;
        self.decoder_eof = true;
        self.decoded.clear();
        self.decoded_offset = 0;
    }

    fn read_frame(
        &mut self,
        py: Python<'_>,
        maximum: usize,
        suppress_incomplete: bool,
        allow_encoded_completion: bool,
    ) -> PyResult<Bytes> {
        self.read_body(py, suppress_incomplete, async move |body| {
            body.read_frame_async(maximum, allow_encoded_completion)
                .await
        })
    }

    /// Run one read, and return nothing once the body has ended.
    fn read_body<T, R>(
        &mut self,
        py: Python<'_>,
        suppress_incomplete: bool,
        read: impl FnOnce(AdapterResponseBody) -> R,
    ) -> PyResult<T>
    where
        T: Default + Send + 'static,
        R: Future<Output = std::io::Result<(AdapterResponseBody, T)>> + Send + 'static,
    {
        let Some(body) = self.body.take() else {
            return Ok(T::default());
        };
        let body = body
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let result = run_exchange(py, read(body), Start::MayBeReady);
        match result {
            Ok(Ok((body, bytes))) => {
                self.body = Some(Mutex::new(body));
                Ok(bytes)
            }
            Ok(Err(error))
                if suppress_incomplete && self.suppresses_urllib3_126_incomplete(py, &error) =>
            {
                self.finish_body_failure();
                Ok(T::default())
            }
            Ok(Err(error)) => Err(self.map_io_failure(py, error)),
            Err(signal) => {
                self.finish_body_failure();
                Err(signal)
            }
        }
    }

    /// Read the rest of a body straight into the object that will hold it.
    ///
    /// Returns `None`, without reading, unless the peer declared a length that
    /// is worth it and safe to reserve, and the bytes need no decoding.
    fn read_whole(&mut self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        const WORTHWHILE: usize = 10 * 1024 + 1;
        const RESERVABLE: usize = 4 * 1024 * 1024;
        self.ensure_origin_thread()?;
        if self.closed || self.decode_started || self.content_encoding.is_some() {
            return Ok(None);
        }
        let declared = self.body.as_mut().and_then(|body| {
            body.get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .declared_remaining()
        });
        let Some(length) = declared
            .and_then(|length| usize::try_from(length).ok())
            .filter(|length| (WORTHWHILE..=RESERVABLE).contains(length))
        else {
            return Ok(None);
        };
        let mut received = 0;
        let mut truncated = None;
        let whole = PyBytes::new_with(py, length, |space| {
            while received < length {
                let wanted = length - received;
                let frame = self.read_frame(py, wanted, true, true)?;
                if frame.is_empty() {
                    truncated = Some(PyBytes::new(py, &space[..received]).unbind());
                    return Err(PyRuntimeError::new_err("the body ended early"));
                }
                space[received..received + frame.len()].copy_from_slice(&frame);
                received += frame.len();
            }
            Ok(())
        });
        match truncated {
            Some(truncated) => Ok(Some(truncated.into_any())),
            None => Ok(Some(whole?.into_any().unbind())),
        }
    }

    fn map_io_failure(&mut self, py: Python<'_>, error: std::io::Error) -> PyErr {
        let mapped = error
            .get_ref()
            .and_then(|source| source.downcast_ref::<requests::Error>())
            .map_or_else(
                || PyRuntimeError::new_err(error.to_string()),
                |source| {
                    map_typed_raw_response_error(
                        py,
                        source,
                        Some(self.pool.bind(py)),
                        self.overflowing_content_length.as_deref(),
                    )
                },
            );
        self.terminal_error = Some(mapped.value(py).clone().unbind());
        self.finish_body_failure();
        mapped
    }

    fn stored_terminal_error(&self, py: Python<'_>) -> Option<PyErr> {
        self.terminal_error
            .as_ref()
            .map(|error| PyErr::from_value(error.bind(py).clone()))
    }

    fn suppresses_urllib3_126_incomplete(&self, py: Python<'_>, error: &std::io::Error) -> bool {
        error
            .get_ref()
            .and_then(|source| source.downcast_ref::<requests::Error>())
            .is_some_and(|source| source.incomplete_body().is_some())
            && PyModule::import(py, "urllib3")
                .and_then(|module| module.getattr("__version__"))
                .and_then(|version| version.extract::<String>())
                .is_ok_and(|version| version.starts_with("1.26."))
    }

    fn map_decode_failure(&mut self, py: Python<'_>, error: PyErr) -> PyErr {
        let encoding = self
            .content_encoding
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        self.decode_failed = true;
        let mapped = map_decoder_error(py, &encoding, error);
        self.terminal_error = Some(mapped.value(py).clone().unbind());
        mapped
    }

    fn decode_result<T>(&mut self, py: Python<'_>, result: PyResult<T>) -> PyResult<T> {
        result.map_err(|error| self.map_decode_failure(py, error))
    }

    fn decoder(&mut self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let Some(encoding) = self.content_encoding.as_deref() else {
            return Ok(None);
        };
        let encoding = encoding.to_ascii_lowercase();
        let response_module = PyModule::import(py, "urllib3.response")?;
        let content_decoders = response_module
            .getattr("HTTPResponse")?
            .getattr("CONTENT_DECODERS")?;
        let supported = |coding: &str| content_decoders.contains(coding);
        if !supported(&encoding)?
            && (!encoding.contains(',')
                || !encoding
                    .split(',')
                    .map(str::trim)
                    .any(|coding| supported(coding).unwrap_or(false)))
        {
            return Ok(None);
        }
        if self.decoder.is_none() {
            self.decoder = Some(
                response_module
                    .getattr("_get_decoder")?
                    .call1((&encoding,))?
                    .unbind(),
            );
        }
        Ok(self.decoder.as_ref().map(|decoder| decoder.clone_ref(py)))
    }

    fn decoder_is_bounded(decoder: &Bound<'_, PyAny>) -> PyResult<bool> {
        decoder.hasattr("has_unconsumed_tail")
    }

    fn decompress(
        decoder: &Bound<'_, PyAny>,
        py: Python<'_>,
        wire: &[u8],
        maximum: isize,
    ) -> PyResult<Vec<u8>> {
        let wire = PyBytes::new(py, wire);
        if Self::decoder_is_bounded(decoder)? {
            decoder
                .call_method1("decompress", (wire, maximum))?
                .extract()
        } else {
            decoder.call_method1("decompress", (wire,))?.extract()
        }
    }

    fn decoder_reached_clean_end(decoder: &Bound<'_, PyAny>) -> PyResult<bool> {
        if decoder
            .getattr("has_unconsumed_tail")
            .is_ok_and(|tail| tail.is_truthy().unwrap_or(false))
        {
            return Ok(false);
        }
        if let Ok(decoders) = decoder.getattr("_decoders") {
            for nested in decoders.try_iter()? {
                if !Self::decoder_reached_clean_end(&nested?)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        let candidate = decoder.getattr("_obj").unwrap_or_else(|_| decoder.clone());
        if let Ok(eof) = candidate.getattr("eof") {
            return eof.is_truthy();
        }
        if let Ok(is_finished) = candidate.getattr("is_finished") {
            return is_finished.call0()?.is_truthy();
        }
        Ok(false)
    }

    fn finish_decoded_wire_if_complete(&mut self, decoder: &Bound<'_, PyAny>) -> PyResult<()> {
        if Self::decoder_reached_clean_end(decoder)?
            && let Some(body) = self.body.as_mut()
        {
            body.get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .finish_encoded_declared_length();
        }
        Ok(())
    }

    fn fill_decoded_bounded(&mut self, py: Python<'_>, wanted: Option<usize>) -> PyResult<()> {
        if self.decoded_offset > 0 {
            self.decoded.drain(..self.decoded_offset);
            self.decoded_offset = 0;
        }
        while !self.decoder_eof && wanted.is_none_or(|wanted| self.decoded.len() < wanted) {
            let decoder = self.decoder(py)?;
            let has_tail = match &decoder {
                Some(decoder) if Self::decoder_is_bounded(decoder.bind(py))? => decoder
                    .bind(py)
                    .getattr("has_unconsumed_tail")?
                    .is_truthy()?,
                _ => false,
            };
            let wire = if has_tail {
                Bytes::new()
            } else {
                self.read_frame(py, 8192, false, false)?
            };
            let read = wire.len();
            if read == 0 && !has_tail {
                self.body = None;
                if self.decode_failed {
                    self.decoder_eof = true;
                    break;
                }
                if let Some(decoder) = decoder {
                    let tail =
                        self.decode_result(py, Self::decompress(decoder.bind(py), py, b"", -1))?;
                    self.decoded.extend(tail);
                    let flushed = self.decode_result(
                        py,
                        decoder
                            .bind(py)
                            .call_method0("flush")
                            .and_then(|value| value.extract::<Vec<u8>>()),
                    )?;
                    self.decoded.extend(flushed);
                }
                self.decoder_eof = true;
                break;
            }
            if let Some(decoder) = decoder {
                if Self::decoder_is_bounded(decoder.bind(py))? {
                    self.decode_started = true;
                }
                let maximum = wanted
                    .map(|wanted| {
                        isize::try_from(wanted.saturating_sub(self.decoded.len()))
                            .unwrap_or(isize::MAX)
                    })
                    .unwrap_or(-1);
                let decoded =
                    self.decode_result(py, Self::decompress(decoder.bind(py), py, &wire, maximum))?;
                self.decoded.extend(decoded);
            } else {
                self.decoded.extend(wire);
            }
        }
        Ok(())
    }

    fn read_decoded_unbounded(
        &mut self,
        py: Python<'_>,
        amount: Option<usize>,
        decoder: &Bound<'_, PyAny>,
    ) -> PyResult<Vec<u8>> {
        let wire = match amount {
            Some(amount) => self.read_frame(py, amount, false, false)?,
            None => self
                .read_body(py, false, async move |body| {
                    body.read_async(None, false).await
                })?
                .concat()
                .into(),
        };
        let read = wire.len();
        if read == 0 {
            self.body = None;
            self.decoder_eof = true;
            self.closed = true;
            return Ok(Vec::new());
        }
        let mut decoded = self.decode_result(py, Self::decompress(decoder, py, &wire, -1))?;
        if amount.is_none() {
            decoded.extend(self.decode_result(py, Self::decompress(decoder, py, b"", -1))?);
            decoded.extend(
                self.decode_result(
                    py,
                    decoder
                        .call_method0("flush")
                        .and_then(|value| value.extract::<Vec<u8>>()),
                )?,
            );
            self.body = None;
            self.decoder_eof = true;
            self.closed = true;
        }
        Ok(decoded)
    }

    fn read_amount(
        &mut self,
        py: Python<'_>,
        amount: Option<usize>,
        decode_content: bool,
    ) -> PyResult<Py<PyAny>> {
        self.ensure_origin_thread()?;
        if amount == Some(0) {
            return Ok(PyBytes::new(py, b"").into_any().unbind());
        }
        if let Some(error) = self.stored_terminal_error(py) {
            return Err(error);
        }
        if self.closed {
            return Ok(PyBytes::new(py, b"").into_any().unbind());
        }
        if decode_content && let Some(decoder) = self.decoder(py)? {
            if !Self::decoder_is_bounded(decoder.bind(py))? {
                let bytes = self.read_decoded_unbounded(py, amount, decoder.bind(py))?;
                return Ok(PyBytes::new(py, &bytes).into_any().unbind());
            }
            self.fill_decoded_bounded(py, amount)?;
            let available = self.decoded.len().saturating_sub(self.decoded_offset);
            if amount.is_none_or(|wanted| available < wanted) {
                self.finish_decoded_wire_if_complete(decoder.bind(py))?;
            }
            let end = amount
                .map(|amount| {
                    self.decoded_offset
                        .saturating_add(amount)
                        .min(self.decoded.len())
                })
                .unwrap_or(self.decoded.len());
            let bytes = &self.decoded[self.decoded_offset..end];
            self.decoded_offset = end;
            if self.decoder_eof && self.decoded_offset == self.decoded.len() {
                self.closed = true;
            }
            return Ok(PyBytes::new(py, bytes).into_any().unbind());
        }
        if self.decode_started {
            return Err(PyRuntimeError::new_err(
                "Calling read(decode_content=False) is not supported after read(decode_content=True) was called.",
            ));
        }
        if self.body.is_none() {
            self.closed = true;
            return Ok(PyBytes::new(py, b"").into_any().unbind());
        }
        if let Some(amount) = amount
            && let Some(body) = self.body.as_mut()
            && let Some(bytes) = body
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take_received(amount, true)
        {
            if let Err(signal) = signal_wins_ready_result(py) {
                self.finish_body_failure();
                return Err(signal);
            }
            return Ok(PyBytes::new(py, &bytes).into_any().unbind());
        }
        let frames = self.read_body(py, true, async move |body| {
            body.read_async(amount, true).await
        })?;
        if frames.is_empty() {
            self.closed = true;
            self.body = None;
        }
        joined_bytes(py, &frames)
    }
}

#[pymethods]
impl NativeAdapterRaw {
    #[cfg(PyPy)]
    #[new]
    fn new() -> PyResult<Self> {
        PENDING_RAW
            .with_borrow_mut(Option::take)
            .ok_or_else(|| PyTypeError::new_err("No constructor defined for NativeAdapterRaw"))
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.pool)?;
        visit.call(&self.headers)?;
        visit.call(&self.original_response)?;
        visit.call(&self.decoder)?;
        visit.call(&self.terminal_error)
    }

    fn __clear__(&mut self) {
        self.decoder = None;
        self.terminal_error = None;
    }

    #[getter]
    fn url(slf: &Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        slf.try_borrow()?.ensure_origin_thread()?;
        Ok(slf.getattr("_request_url")?.unbind())
    }

    #[setter]
    fn set_url(slf: &Bound<'_, Self>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        slf.try_borrow()?.ensure_origin_thread()?;
        slf.setattr("_request_url", value)
    }

    fn geturl(slf: &Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        slf.try_borrow()?.ensure_origin_thread()?;
        Ok(slf.getattr("url")?.unbind())
    }

    fn __enter__(slf: &Bound<'_, Self>) -> PyResult<Py<Self>> {
        slf.try_borrow()?.ensure_origin_thread()?;
        if slf.getattr("closed")?.is_truthy()? {
            return Err(PyValueError::new_err(if cfg!(PyPy) {
                "I/O operation on closed file"
            } else {
                "I/O operation on closed file."
            }));
        }
        Ok(slf.clone().unbind())
    }

    fn __exit__(
        slf: &Bound<'_, Self>,
        _exc_type: &Bound<'_, PyAny>,
        _exc_value: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        slf.try_borrow()?.ensure_origin_thread()?;
        slf.call_method0("close")?;
        Ok(())
    }

    #[getter]
    fn status(&self) -> PyResult<u16> {
        self.ensure_origin_thread()?;
        Ok(self.status)
    }

    #[getter]
    fn reason(&self) -> PyResult<&str> {
        self.ensure_origin_thread()?;
        Ok(&self.reason)
    }

    #[getter]
    fn headers(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.ensure_origin_thread()?;
        Ok(self.headers.clone_ref(py))
    }

    #[getter]
    fn _original_response(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.ensure_origin_thread()?;
        Ok(self.original_response.clone_ref(py))
    }

    #[getter]
    fn closed(&self) -> PyResult<bool> {
        self.ensure_origin_thread()?;
        Ok(self.closed)
    }

    #[pyo3(
        signature = (amt=None, decode_content=Python::attach(|py| PyBool::new(py, false).to_owned().into_any().unbind()), cache_content=Python::attach(|py| PyBool::new(py, false).to_owned().into_any().unbind())),
        text_signature = "($self, amt=None, decode_content=False, cache_content=False)"
    )]
    fn read(
        &mut self,
        py: Python<'_>,
        amt: Option<&Bound<'_, PyAny>>,
        decode_content: Py<PyAny>,
        cache_content: Py<PyAny>,
    ) -> PyResult<Py<PyAny>> {
        self.ensure_origin_thread()?;
        let decode_content = if decode_content.bind(py).is_none() {
            false
        } else {
            pyo3::impl_::extract_argument::extract_argument::<bool, true>(
                decode_content.bind(py).as_borrowed(),
                &mut (),
                "decode_content",
            )?
        };
        let _ = pyo3::impl_::extract_argument::extract_argument::<bool, true>(
            cache_content.bind(py).as_borrowed(),
            &mut (),
            "cache_content",
        )?;
        let amount = match amt {
            None => None,
            Some(value) if value.is_none() => None,
            Some(value) => match value.extract::<isize>()? {
                value if value < 0 => None,
                value => Some(value as usize),
            },
        };
        self.read_amount(py, amount, decode_content)
    }

    #[pyo3(
        signature = (amt=Python::attach(|py| PyInt::new(py, 65_536).into_any().unbind()), decode_content=None),
        text_signature = "($self, amt=65536, decode_content=None)"
    )]
    fn stream(
        slf: PyRef<'_, Self>,
        py: Python<'_>,
        amt: Py<PyAny>,
        decode_content: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<NativeAdapterStream>> {
        slf.ensure_origin_thread()?;
        Py::new(
            py,
            NativeAdapterStream {
                origin_thread: slf.origin_thread,
                raw: Some(slf.into_pyobject(py)?.unbind()),
                amount: Some(amt),
                decode_content: Some(
                    decode_content.map_or_else(|| py.None(), |value| value.clone().unbind()),
                ),
                started: false,
                executing: false,
                done: false,
            },
        )
    }

    fn close(&mut self, py: Python<'_>) -> PyResult<()> {
        self.ensure_origin_thread()?;
        self.terminal_error = None;
        if let Some(body) = self.body.take() {
            let body = body
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            self.closed = true;
            self.decoder_eof = true;
            let result = run_exchange(
                py,
                async move { body.close_async().await },
                Start::MayBeReady,
            )?;
            if let Err(error) = result {
                return Err(map_typed_response_error(
                    py,
                    &error,
                    Some(self.pool.bind(py)),
                ));
            }
        }
        self.closed = true;
        Ok(())
    }

    fn release_conn(&mut self) -> PyResult<()> {
        self.ensure_origin_thread()
    }

    fn _retained_decoded_bytes_trial(&self) -> PyResult<usize> {
        self.ensure_origin_thread()?;
        Ok(self.decoded.len().saturating_sub(self.decoded_offset))
    }
}

impl NativeAdapterStream {
    fn ensure_origin_thread(&self) -> PyResult<()> {
        if std::thread::current().id() != self.origin_thread {
            return Err(PyRuntimeError::new_err(
                "native response accessed outside its creating OS thread",
            ));
        }
        Ok(())
    }
}

#[pymethods]
impl NativeAdapterStream {
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.raw)?;
        visit.call(&self.amount)?;
        visit.call(&self.decode_content)
    }

    fn __clear__(&mut self) {
        self.raw = None;
        self.amount = None;
        self.decode_content = None;
        self.done = true;
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        slf.ensure_origin_thread()?;
        Ok(slf)
    }

    fn __next__(slf: &Bound<'_, Self>, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        {
            let mut state = slf.try_borrow_mut()?;
            state.ensure_origin_thread()?;
            if state.executing {
                return Err(PyValueError::new_err("generator already executing"));
            }
            if state.done {
                return Ok(None);
            }
            state.executing = true;
        }
        let returned: PyResult<Option<Py<PyAny>>> = (|| {
            let first_amount = {
                let mut state = slf.try_borrow_mut()?;
                if state.started {
                    None
                } else {
                    state.started = true;
                    state.amount.as_ref().map(|value| value.clone_ref(py))
                }
            };
            if let Some(amount) = first_amount
                && amount
                    .bind(py)
                    .rich_compare(0, CompareOp::Eq)?
                    .is_truthy()?
            {
                return Ok(None);
            }
            loop {
                let (raw, amount, decode_content) = {
                    let state = slf.try_borrow()?;
                    (
                        state.raw.as_ref().map(|value| value.clone_ref(py)),
                        state.amount.as_ref().map(|value| value.clone_ref(py)),
                        state
                            .decode_content
                            .as_ref()
                            .map(|value| value.clone_ref(py)),
                    )
                };
                let Some(raw) = raw else {
                    return Ok(None);
                };
                {
                    let raw_state = raw.bind(py).try_borrow()?;
                    if let Some(error) = raw_state.stored_terminal_error(py) {
                        return Err(error);
                    }
                    if raw_state.closed {
                        return Ok(None);
                    }
                }
                if let Some(amount) = &amount
                    && asks_for_whole_body(amount.bind(py), raw.bind(py))?
                    && let Some(whole) = raw.bind(py).try_borrow_mut()?.read_whole(py)?
                {
                    return Ok(Some(whole));
                }
                let kwargs = PyDict::new(py);
                kwargs.set_item("amt", amount)?;
                kwargs.set_item("decode_content", decode_content)?;
                let chunk = raw.bind(py).call_method("read", (), Some(&kwargs))?;
                if chunk.is_truthy()? {
                    return Ok(Some(chunk.unbind()));
                }
            }
        })();
        let mut state = slf.try_borrow_mut()?;
        state.executing = false;
        if let Err(error) = returned {
            state.__clear__();
            if error.is_instance_of::<PyStopIteration>(py) {
                let wrapped = PyRuntimeError::new_err("generator raised StopIteration");
                wrapped.set_context(py, Some(error.clone_ref(py)));
                wrapped.set_cause(py, Some(error));
                return Err(wrapped);
            }
            return Err(error);
        }
        if matches!(returned, Ok(None)) {
            state.__clear__();
        }
        returned
    }

    fn close(slf: &Bound<'_, Self>) -> PyResult<()> {
        let mut state = slf.try_borrow_mut()?;
        state.ensure_origin_thread()?;
        if state.executing {
            return Err(PyValueError::new_err("generator already executing"));
        }
        state.__clear__();
        Ok(())
    }
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    let _ = retry_state(py)?;
    let _ = adapter_state(py)?;
    #[cfg(not(PyPy))]
    module.add_class::<NativeAdapterRaw>()?;
    #[cfg(PyPy)]
    module.add("NativeAdapterRaw", native_raw_type(py)?)?;
    module.add_class::<NativeAdapterStream>()?;
    module.add_function(wrap_pyfunction!(_select_proxy_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_retry_policy_snapshot_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_adapter_register_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_adapter_reference_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_adapter_drop_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_adapter_drop_reference_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_adapter_send_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_adapter_facade_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_strict_admission_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_set_strict_admission_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_adapter_close_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_adapter_pool_side_table_trial, module)?)?;
    module.add_function(wrap_pyfunction!(_adapter_fork_reset_trial, module)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{is_stable_urllib3_126, proxy_request_url};
    use requests::Uri;

    #[test]
    fn proxy_url_normalizes_only_authority_and_empty_delimiters() {
        for (input, expected) in [
            (
                "http://origin.example:080/path?q=one#fragment",
                "http://origin.example:80/path?q=one",
            ),
            (
                "http://MiXeD.Example:8080/path",
                "http://mixed.example:8080/path",
            ),
            (
                "http://user:pass@MiXeD.Example:080/path;?#fragment",
                "http://mixed.example:80/path",
            ),
            (
                "http://user:pass@[::1]:080/path?q=one#fragment",
                "http://[::1]:80/path?q=one",
            ),
            (
                "http://origin.example:08123/path",
                "http://origin.example:8123/path",
            ),
            (
                "http://origin.example:0/path",
                "http://origin.example:0/path",
            ),
            ("http://origin.example:/path", "http://origin.example/path"),
            (
                "HTTP://MiXeD.Example/path;params?q=one#fragment",
                "http://mixed.example/path;params?q=one",
            ),
        ] {
            let uri = input.parse::<Uri>().unwrap();
            assert_eq!(
                proxy_request_url(input, &uri).as_deref(),
                Some(expected),
                "{input}"
            );
        }
    }

    #[test]
    fn proxy_url_does_not_erase_unsupported_ports_or_normalize_zone_ids() {
        for input in [
            "http://origin.example:+80/path",
            "http://origin.example:+0/path",
            "http://origin.example:invalid/path",
            "http://origin.example:65536/path",
            "http://[fe80::1%25Zone]:80/path",
        ] {
            let uri = input.parse::<Uri>().unwrap();
            assert_eq!(proxy_request_url(input, &uri), None, "{input}");
        }
    }

    #[test]
    fn stable_urllib3_126_version_boundary_is_exact() {
        assert!(is_stable_urllib3_126("1.26.0"));
        assert!(is_stable_urllib3_126("1.26.20"));
        assert!(!is_stable_urllib3_126("1.260.0"));
        assert!(!is_stable_urllib3_126("1.26.20rc1"));
        assert!(!is_stable_urllib3_126("1.26.20.post1"));
        assert!(!is_stable_urllib3_126("2.0.0"));
    }
}
