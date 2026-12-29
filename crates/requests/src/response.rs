//! Python-free response state used by the compatibility binding.
//!
//! Content projection and connection disposition are intentionally separate.
//! A response can, for example, have an exhausted uncached body while the
//! disposition has already become dirty.

use std::future::poll_fn;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(test)]
use std::sync::{Arc, Mutex};

use bytes::{Bytes, BytesMut};
use futures_core::Stream;
use http::header::{CONTENT_ENCODING, CONTENT_LENGTH, TRANSFER_ENCODING};
use http::{HeaderMap, StatusCode, Version};
use hyper::body::{Body, Incoming};

use crate::transport::decode::{ContentEncoding, DecodedBody};
use crate::transport::{
    Deadline, DeadlineSource, TransportLease, TransportResponse, select_deadline_source,
};
use crate::{ContentCodecs, Error, Result};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct ResponseHeadWaitEntered {
    entered: bool,
}

impl ResponseHeadWaitEntered {
    pub(crate) fn enter(&mut self) {
        self.entered = true;
    }

    pub(crate) fn permits_post_head(self) -> bool {
        self.entered
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ResponseRemainderWaitEntered {
    declared: u64,
    received: u64,
}

impl ResponseRemainderWaitEntered {
    pub(crate) fn checked(declared: u64, received: u64) -> Option<Self> {
        (received < declared).then_some(Self { declared, received })
    }

    pub(crate) fn remaining(self) -> u64 {
        self.declared - self.received
    }
}

pub struct Response {
    head: http::response::Parts,
    body: Option<Incoming>,
    url: String,
    driver: Option<ResponseBodyDriver>,
    read_timeout: Option<Duration>,
    total_timeout: Option<Duration>,
    total_deadline: Option<Instant>,
    disposition: Option<ResponseDispositionState>,
    content_codecs: ContentCodecs,
    raw_headers: Vec<(String, Vec<u8>)>,
}

impl Response {
    pub(crate) fn from_transport(response: TransportResponse) -> Self {
        Self {
            head: response.head,
            body: Some(response.body),
            url: response.url,
            driver: Some(ResponseBodyDriver::Network(response.lease)),
            read_timeout: response.read_timeout,
            total_timeout: response.total_timeout,
            total_deadline: response.total_deadline,
            disposition: Some(ResponseDispositionState::default()),
            content_codecs: response.content_codecs,
            raw_headers: response.raw_headers,
        }
    }

    pub fn status(&self) -> StatusCode {
        self.head.status
    }

    pub fn reason(&self) -> &str {
        self.head
            .extensions
            .get::<hyper::ext::ReasonPhrase>()
            .and_then(|reason| std::str::from_utf8(reason.as_bytes()).ok())
            .or_else(|| self.head.status.canonical_reason())
            .unwrap_or("")
    }

    pub fn version(&self) -> Version {
        self.head.version
    }

    pub fn content_length(&self) -> Option<u64> {
        if has_chunked_transfer_encoding(&self.head.headers) {
            return None;
        }
        self.head
            .headers
            .get(CONTENT_LENGTH)?
            .to_str()
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.head.headers
    }

    #[doc(hidden)]
    pub fn raw_headers(&self) -> &[(String, Vec<u8>)] {
        &self.raw_headers
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn into_body(mut self) -> ResponseBody {
        self.take_body(true)
    }

    pub fn into_raw_body(mut self) -> ResponseBody {
        self.take_body(false)
    }

    fn take_body(&mut self, decoded: bool) -> ResponseBody {
        let chunked = has_chunked_transfer_encoding(&self.head.headers);
        let expected_content_length = self.content_length();
        let wire_encoding = self
            .head
            .headers
            .get(CONTENT_ENCODING)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| ContentEncoding::enabled(value, self.content_codecs));
        let encoding = decoded.then_some(wire_encoding).flatten();
        let declared_completion_length = expected_content_length;
        ResponseBody {
            source: self.body.take().map(|body| match encoding {
                Some(encoding) => {
                    ResponseBodySource::Decoded(Box::new(DecodedBody::new(body, encoding, chunked)))
                }
                None => ResponseBodySource::Incoming(Box::pin(body)),
            }),
            driver: self.driver.take(),
            read_timeout: self.read_timeout.take(),
            read_deadline: None,
            total_timeout: self.total_timeout.take(),
            total_deadline: self.total_deadline.take().map(Deadline::new),
            chunked,
            expected_content_length,
            declared_completion_length,
            encoded_completion: wire_encoding.is_some(),
            received_body_bytes: 0,
            remainder_wait: None,
            terminal: false,
            disposition: self
                .disposition
                .take()
                .expect("response disposition transfers exactly once"),
            #[cfg(test)]
            probe: None,
        }
    }

    pub async fn bytes(self) -> Result<Bytes> {
        let mut body = self.into_body();
        // The declared length spares small bodies their growth reallocations.
        // It is the peer's claim, not a fact, so it never reserves more than a
        // bounded amount before the bytes arrive.
        let declared = body.expected_content_length.unwrap_or(0);
        let mut collected = BytesMut::with_capacity(
            usize::try_from(declared).map_or(MAX_BODY_RESERVATION, |declared| {
                declared.min(MAX_BODY_RESERVATION)
            }),
        );
        while let Some(chunk) = poll_fn(|context| Pin::new(&mut body).poll_next(context)).await {
            collected.extend_from_slice(&chunk?);
        }
        Ok(collected.freeze())
    }

    pub async fn text(self) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes().await?).into_owned())
    }
}

impl Drop for Response {
    fn drop(&mut self) {
        if let Some(disposition) = &mut self.disposition {
            disposition.apply(ResponseEvent::Drop);
        }
        if let Some(driver) = self.driver.take() {
            driver.finish_now(false, false);
        }
    }
}

fn has_chunked_transfer_encoding(headers: &HeaderMap) -> bool {
    headers
        .get_all(TRANSFER_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|coding| coding.trim().eq_ignore_ascii_case("chunked"))
}

enum ResponseBodySource {
    Incoming(Pin<Box<Incoming>>),
    Decoded(Box<DecodedBody>),
    #[cfg(test)]
    Pending,
}

// The size difference exists only in test builds: `Controlled` is a small,
// deterministic test double, while production has only the `Network` variant.
#[cfg_attr(test, allow(clippy::large_enum_variant))]
enum ResponseBodyDriver {
    Network(TransportLease),
    #[cfg(test)]
    Controlled(ControlledDriver),
}

impl ResponseBodyDriver {
    fn poll_result(&mut self, context: &mut Context<'_>) -> Poll<Result<()>> {
        match self {
            Self::Network(lease) => lease.poll_result(context),
            #[cfg(test)]
            Self::Controlled(driver) => driver.poll(context),
        }
    }

    async fn abort_and_wait(self) -> Result<()> {
        match self {
            Self::Network(driver) => driver.abort_and_wait().await,
            #[cfg(test)]
            Self::Controlled(_) => Ok(()),
        }
    }

    fn finish_now(self, reusable: bool, incomplete_body: bool) {
        match self {
            Self::Network(lease) if incomplete_body => lease.finish_incomplete_body_now(),
            Self::Network(lease) => lease.finish_now(reusable),
            #[cfg(test)]
            Self::Controlled(_) => {}
        }
    }

    fn poll_response_remainder(&mut self, context: &mut Context<'_>) -> Poll<()> {
        match self {
            Self::Network(lease) => lease.poll_response_remainder(context),
            #[cfg(test)]
            Self::Controlled(_) => Poll::Ready(()),
        }
    }
}

/// Most body capacity reserved on the strength of a declared length alone.
const MAX_BODY_RESERVATION: usize = 256 * 1024;

pub struct ResponseBody {
    source: Option<ResponseBodySource>,
    driver: Option<ResponseBodyDriver>,
    read_timeout: Option<Duration>,
    read_deadline: Option<Deadline>,
    total_timeout: Option<Duration>,
    total_deadline: Option<Deadline>,
    chunked: bool,
    expected_content_length: Option<u64>,
    declared_completion_length: Option<u64>,
    encoded_completion: bool,
    received_body_bytes: u64,
    remainder_wait: Option<ResponseRemainderWaitEntered>,
    terminal: bool,
    disposition: ResponseDispositionState,
    #[cfg(test)]
    probe: Option<TestResponseBodyProbe>,
}

impl ResponseBody {
    #[doc(hidden)]
    pub fn is_terminal(&self) -> bool {
        self.terminal
    }

    /// How many bytes the peer declared but this body has not returned.
    #[cfg(feature = "blocking")]
    pub(crate) fn declared_remaining(&self) -> Option<u64> {
        self.declared_completion_length?
            .checked_sub(self.received_body_bytes)
    }

    #[doc(hidden)]
    pub fn finish_declared_length(&mut self, allow_encoded_completion: bool) {
        if !self.terminal
            && (!self.encoded_completion || allow_encoded_completion)
            && self
                .declared_completion_length
                .is_some_and(|declared| self.received_body_bytes == declared)
        {
            self.remainder_wait = None;
            self.finish_now(ResponseEvent::CleanEof);
        }
    }

    pub async fn close(mut self) -> Result<()> {
        let Some(driver) = self.begin_terminal(ResponseEvent::Close) else {
            return Ok(());
        };
        driver.abort_and_wait().await
    }

    fn begin_terminal(&mut self, event: ResponseEvent) -> Option<ResponseBodyDriver> {
        if self.terminal {
            return None;
        }
        self.terminal = true;
        drop(self.source.take());
        drop(self.read_deadline.take());
        drop(self.total_deadline.take());
        self.disposition.apply(event);
        #[cfg(test)]
        if let Some(probe) = &self.probe {
            probe.record_terminal(
                self.disposition.state(),
                usize::from(self.disposition.decision_count()),
            );
        }
        self.driver.take()
    }

    fn finish_now(&mut self, event: ResponseEvent) {
        let incomplete_body = event != ResponseEvent::CleanEof
            && self.expected_content_length.is_some_and(|declared| {
                ResponseRemainderWaitEntered::checked(declared, self.received_body_bytes).is_some()
            });
        if let Some(driver) = self.begin_terminal(event) {
            driver.finish_now(
                self.disposition.decision() == Some(ResponseDecision::Reusable),
                incomplete_body,
            );
        }
    }

    /// Drop armed timers but keep their deadlines, so the next poll re-arms them
    /// on whichever runtime performs it.
    ///
    /// A timer belongs to the runtime that first polled it. The blocking API
    /// drives each read on the calling thread's own runtime, and a body can move
    /// to another thread between reads.
    #[cfg(feature = "blocking")]
    pub(crate) fn release_timers(&mut self) {
        for deadline in [&mut self.read_deadline, &mut self.total_deadline]
            .into_iter()
            .flatten()
        {
            deadline.disarm();
        }
    }

    fn finish_error(&mut self, event: ResponseEvent, error: Error) -> Poll<Option<Result<Bytes>>> {
        self.finish_now(event);
        Poll::Ready(Some(Err(error)))
    }

    fn poll_source(&mut self, context: &mut Context<'_>) -> (Poll<Option<Result<Bytes>>>, bool) {
        loop {
            let result = match self.source.as_mut() {
                Some(ResponseBodySource::Incoming(body)) => body.as_mut().poll_frame(context),
                Some(ResponseBodySource::Decoded(body)) => {
                    let result = body.poll_next(context);
                    let wire_progress = body.take_wire_progress();
                    return match result {
                        Poll::Pending => (Poll::Pending, wire_progress),
                        result => (result, false),
                    };
                }
                #[cfg(test)]
                Some(ResponseBodySource::Pending) => return (Poll::Pending, false),
                None => {
                    return (
                        Poll::Ready(Some(Err(Error::response_body(
                            "response body was already consumed",
                        )))),
                        false,
                    );
                }
            };
            match result {
                Poll::Ready(Some(Ok(frame))) => match frame.into_data() {
                    Ok(bytes) => return (Poll::Ready(Some(Ok(bytes))), false),
                    Err(_) => continue,
                },
                Poll::Ready(Some(Err(error))) => {
                    let error = if self.chunked {
                        Error::chunked_encoding(error)
                    } else {
                        let incomplete_body = self.expected_content_length.and_then(|expected| {
                            let remaining = expected.saturating_sub(self.received_body_bytes);
                            (remaining != 0).then_some((self.received_body_bytes, remaining))
                        });
                        Error::response_body_hyper(error, incomplete_body)
                    };
                    return (Poll::Ready(Some(Err(error))), false);
                }
                Poll::Ready(None) => return (Poll::Ready(None), false),
                Poll::Pending => return (Poll::Pending, false),
            }
        }
    }

    /// Account for what the source produced and hand it on.
    fn deliver(&mut self, item: Option<Result<Bytes>>) -> Poll<Option<Result<Bytes>>> {
        match item {
            Some(Ok(bytes)) => {
                self.received_body_bytes = self
                    .received_body_bytes
                    .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
                self.remainder_wait = self.expected_content_length.and_then(|declared| {
                    ResponseRemainderWaitEntered::checked(declared, self.received_body_bytes)
                });
                drop(self.read_deadline.take());
                self.disposition.apply(ResponseEvent::Partial);
                Poll::Ready(Some(Ok(bytes)))
            }
            Some(Err(error)) => {
                let event = if error.kind() == crate::ErrorKind::ChunkedEncoding {
                    ResponseEvent::ProtocolError
                } else if error.kind() == crate::ErrorKind::ContentDecoding {
                    ResponseEvent::DecodeError
                } else {
                    ResponseEvent::ReadError
                };
                self.finish_error(event, error)
            }
            None => {
                self.remainder_wait = None;
                self.finish_now(ResponseEvent::CleanEof);
                Poll::Ready(None)
            }
        }
    }

    fn poll_timeout(&mut self, context: &mut Context<'_>) -> Option<Error> {
        let read_at = self.read_deadline.as_ref().map(|deadline| deadline.at);
        let total_at = self.total_deadline.as_ref().map(|deadline| deadline.at);
        match select_deadline_source(read_at, total_at)? {
            DeadlineSource::Read => {
                let deadline = self
                    .read_deadline
                    .as_mut()
                    .expect("selected read deadline exists");
                deadline.poll(context).is_ready().then(|| {
                    Error::read_timeout(
                        self.read_timeout
                            .expect("read deadline exists only when timeout is configured"),
                    )
                })
            }
            DeadlineSource::Total => {
                let deadline = self
                    .total_deadline
                    .as_mut()
                    .expect("selected total deadline exists");
                deadline.poll(context).is_ready().then(|| {
                    Error::response_body_total_timeout(
                        self.total_timeout
                            .expect("total deadline exists only when timeout is configured"),
                    )
                })
            }
        }
    }

    #[cfg(test)]
    fn test_pending_body_and_driver() -> (Self, TestDriverFailure, TestResponseBodyProbe) {
        let shared = Arc::new(ControlledDriverShared {
            failure: Mutex::new(None),
            waker: Mutex::new(None),
        });
        let probe = TestResponseBodyProbe {
            inner: Arc::new(TestResponseBodyProbeInner {
                disposition: Mutex::new(ResponseDisposition::Open),
                decision_count: AtomicUsize::new(0),
                cleanup_count: AtomicUsize::new(0),
            }),
        };
        (
            Self {
                source: Some(ResponseBodySource::Pending),
                driver: Some(ResponseBodyDriver::Controlled(ControlledDriver {
                    shared: Arc::clone(&shared),
                })),
                read_timeout: None,
                read_deadline: None,
                total_timeout: None,
                total_deadline: None,
                chunked: false,
                expected_content_length: None,
                declared_completion_length: None,
                encoded_completion: false,
                received_body_bytes: 0,
                remainder_wait: None,
                terminal: false,
                disposition: ResponseDispositionState::without_native_lease(),
                probe: Some(probe.clone()),
            },
            TestDriverFailure { shared },
            probe,
        )
    }
}

impl Stream for ResponseBody {
    type Item = Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.terminal {
            return Poll::Ready(None);
        }

        if let Some(error) = self.poll_timeout(context) {
            return self.finish_error(ResponseEvent::ReadError, error);
        }

        let (source_poll, wire_progress) = self.poll_source(context);
        match source_poll {
            Poll::Ready(item) => return self.deliver(item),
            Poll::Pending => {
                self.remainder_wait = self.expected_content_length.and_then(|declared| {
                    ResponseRemainderWaitEntered::checked(declared, self.received_body_bytes)
                });
                debug_assert!(self.remainder_wait.is_none_or(|wait| wait.remaining() > 0));
                if wire_progress {
                    drop(self.read_deadline.take());
                }
                if let Some(driver) = self.driver.as_mut()
                    && driver.poll_response_remainder(context).is_pending()
                {
                    return Poll::Pending;
                }
            }
        }

        if self.read_deadline.is_none()
            && let Some(timeout) = self.read_timeout
            && let Some(at) = Instant::now().checked_add(timeout)
        {
            self.read_deadline = Some(Deadline::new(at));
        }

        if let Some(error) = self.poll_timeout(context) {
            return self.finish_error(ResponseEvent::ReadError, error);
        }

        if let Some(driver) = self.driver.as_mut() {
            match driver.poll_result(context) {
                Poll::Ready(Err(error)) => {
                    // The connection can fail just after it handed over data,
                    // such as when bytes nobody asked for follow a response.
                    return match self.poll_source(context).0 {
                        Poll::Ready(item) => self.deliver(item),
                        Poll::Pending => self.finish_error(ResponseEvent::ReadError, error),
                    };
                }
                Poll::Ready(Ok(())) => {
                    context.waker().wake_by_ref();
                    return Poll::Pending;
                }
                Poll::Pending => {}
            }
        }

        Poll::Pending
    }
}

impl Drop for ResponseBody {
    fn drop(&mut self) {
        self.finish_now(ResponseEvent::Drop);
    }
}

#[cfg(test)]
struct ControlledDriverShared {
    failure: Mutex<Option<String>>,
    waker: Mutex<Option<std::task::Waker>>,
}

#[cfg(test)]
struct ControlledDriver {
    shared: Arc<ControlledDriverShared>,
}

#[cfg(test)]
impl ControlledDriver {
    fn poll(&self, context: &mut Context<'_>) -> Poll<Result<()>> {
        if let Some(message) = self.shared.failure.lock().expect("failure lock").take() {
            Poll::Ready(Err(Error::connection(message)))
        } else {
            *self.shared.waker.lock().expect("waker lock") = Some(context.waker().clone());
            Poll::Pending
        }
    }
}

#[cfg(test)]
struct TestDriverFailure {
    shared: Arc<ControlledDriverShared>,
}

#[cfg(test)]
impl TestDriverFailure {
    fn fail(self, message: &str) {
        *self.shared.failure.lock().expect("failure lock") = Some(message.to_owned());
        if let Some(waker) = self.shared.waker.lock().expect("waker lock").take() {
            waker.wake();
        }
    }
}

#[cfg(test)]
#[derive(Clone)]
struct TestResponseBodyProbe {
    inner: Arc<TestResponseBodyProbeInner>,
}

#[cfg(test)]
struct TestResponseBodyProbeInner {
    disposition: Mutex<ResponseDisposition>,
    decision_count: AtomicUsize,
    cleanup_count: AtomicUsize,
}

#[cfg(test)]
impl TestResponseBodyProbe {
    fn record_terminal(&self, disposition: ResponseDisposition, decision_count: usize) {
        self.inner
            .decision_count
            .store(decision_count, Ordering::Relaxed);
        self.inner.cleanup_count.fetch_add(1, Ordering::Relaxed);
        *self.inner.disposition.lock().expect("disposition lock") = disposition;
    }

    fn disposition(&self) -> ResponseDisposition {
        *self.inner.disposition.lock().expect("disposition lock")
    }

    fn decision_count(&self) -> usize {
        self.inner.decision_count.load(Ordering::Relaxed)
    }

    fn cleanup_count(&self) -> usize {
        self.inner.cleanup_count.load(Ordering::Relaxed)
    }
}

/// The observable shape of the response body cache.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseContent {
    /// No body read has completed and no cache has been installed.
    Streaming,
    /// The stream reached EOF without installing a cache.
    ExhaustedUncached,
    /// A byte cache has been installed.
    Cached,
    /// The response represents the `None` empty-body sentinel.
    EmptyNone,
}

/// Python-free classification of the `_content` field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseCache {
    FalseSentinel,
    EmptyNone,
    Cached,
}

impl ResponseContent {
    /// Project the two fields used by `requests.Response`.
    pub const fn from_python_fields(cache: ResponseCache, content_consumed: bool) -> Self {
        match (cache, content_consumed) {
            (ResponseCache::FalseSentinel, false) => Self::Streaming,
            (ResponseCache::FalseSentinel, true) => Self::ExhaustedUncached,
            (ResponseCache::EmptyNone, _) => Self::EmptyNone,
            (ResponseCache::Cached, _) => Self::Cached,
        }
    }
}

/// Abstract events that affect a native response's reuse decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseEvent {
    Partial,
    CleanEof,
    Close,
    Drop,
    ReadError,
    DecodeError,
    ProtocolError,
    Cancel,
    ActionDisconnect,
    ReplyDisconnect,
    /// Compatibility execution is owned by the frozen Python implementation.
    PythonExact,
}

/// Monotonic disposition state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseDisposition {
    Open,
    Partial,
    Reusable,
    CloseDirty,
    PythonExact,
}

impl ResponseDisposition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Partial => "Partial",
            Self::Reusable => "Reusable",
            Self::CloseDirty => "CloseDirty",
            Self::PythonExact => "PythonExact",
        }
    }
}

/// The single terminal decision emitted for native ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseDecision {
    Reusable,
    CloseDirty,
}

impl ResponseDecision {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reusable => "Reusable",
            Self::CloseDirty => "CloseDirty",
        }
    }
}

/// Small state machine which owns no transport lease.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResponseDispositionState {
    state: ResponseDisposition,
    decision: Option<ResponseDecision>,
    decision_count: u8,
    native_lease: bool,
}

impl Default for ResponseDispositionState {
    fn default() -> Self {
        Self {
            state: ResponseDisposition::Open,
            decision: None,
            decision_count: 0,
            native_lease: true,
        }
    }
}

impl ResponseDispositionState {
    #[cfg(test)]
    pub(crate) const fn without_native_lease() -> Self {
        Self {
            state: ResponseDisposition::Open,
            decision: None,
            decision_count: 0,
            native_lease: false,
        }
    }

    pub const fn state(self) -> ResponseDisposition {
        self.state
    }

    pub const fn decision(self) -> Option<ResponseDecision> {
        self.decision
    }

    pub const fn decision_count(self) -> u8 {
        self.decision_count
    }

    pub const fn native_lease(self) -> bool {
        self.native_lease
    }

    pub fn apply(&mut self, event: ResponseEvent) -> ResponseDisposition {
        match self.state {
            ResponseDisposition::Reusable
            | ResponseDisposition::CloseDirty
            | ResponseDisposition::PythonExact => return self.state,
            ResponseDisposition::Open | ResponseDisposition::Partial => {}
        }

        match event {
            ResponseEvent::PythonExact if self.state == ResponseDisposition::Open => {
                self.state = ResponseDisposition::PythonExact;
                self.native_lease = false;
            }
            ResponseEvent::Partial => {
                self.state = ResponseDisposition::Partial;
            }
            ResponseEvent::CleanEof => {
                self.decide(ResponseDecision::Reusable);
            }
            ResponseEvent::Close | ResponseEvent::Drop
                if self.state == ResponseDisposition::Open =>
            {
                self.decide(ResponseDecision::CloseDirty);
            }
            ResponseEvent::Close
            | ResponseEvent::Drop
            | ResponseEvent::ReadError
            | ResponseEvent::DecodeError
            | ResponseEvent::ProtocolError
            | ResponseEvent::Cancel
            | ResponseEvent::ActionDisconnect
            | ResponseEvent::ReplyDisconnect
            | ResponseEvent::PythonExact => {
                self.decide(ResponseDecision::CloseDirty);
            }
        }
        self.state
    }

    fn decide(&mut self, decision: ResponseDecision) {
        debug_assert!(self.decision.is_none());
        self.decision = Some(decision);
        self.decision_count += 1;
        self.state = match decision {
            ResponseDecision::Reusable => ResponseDisposition::Reusable,
            ResponseDecision::CloseDirty => ResponseDisposition::CloseDirty,
        };
    }
}

#[cfg(test)]
mod tests {
    use std::future::poll_fn;
    use std::pin::Pin;
    use std::sync::mpsc::{self, Receiver, TryRecvError};
    use std::time::Duration;

    use futures_core::Stream;

    use super::{
        ResponseBody, ResponseCache, ResponseContent, ResponseDecision, ResponseDisposition,
        ResponseDispositionState, ResponseEvent,
    };

    #[test]
    fn response_content_projection_is_independent_of_disposition() {
        assert_eq!(
            ResponseContent::from_python_fields(ResponseCache::FalseSentinel, false),
            ResponseContent::Streaming
        );
        assert_eq!(
            ResponseContent::from_python_fields(ResponseCache::FalseSentinel, true),
            ResponseContent::ExhaustedUncached
        );
        assert_eq!(
            ResponseContent::from_python_fields(ResponseCache::Cached, true),
            ResponseContent::Cached
        );
        assert_eq!(
            ResponseContent::from_python_fields(ResponseCache::EmptyNone, true),
            ResponseContent::EmptyNone
        );
    }

    #[test]
    fn response_disposition_is_monotonic_and_exactly_once() {
        let mut clean = ResponseDispositionState::default();
        assert_eq!(
            clean.apply(ResponseEvent::CleanEof),
            ResponseDisposition::Reusable
        );
        assert_eq!(
            clean.apply(ResponseEvent::Close),
            ResponseDisposition::Reusable
        );
        assert_eq!(
            clean.apply(ResponseEvent::Drop),
            ResponseDisposition::Reusable
        );
        assert_eq!(clean.decision(), Some(ResponseDecision::Reusable));
        assert_eq!(clean.decision_count(), 1);

        for event in [
            ResponseEvent::ReadError,
            ResponseEvent::DecodeError,
            ResponseEvent::ProtocolError,
            ResponseEvent::Cancel,
            ResponseEvent::ActionDisconnect,
            ResponseEvent::ReplyDisconnect,
        ] {
            let mut dirty = ResponseDispositionState::default();
            assert_eq!(dirty.apply(event), ResponseDisposition::CloseDirty);
            assert_eq!(
                dirty.apply(ResponseEvent::CleanEof),
                ResponseDisposition::CloseDirty
            );
            assert_eq!(dirty.decision(), Some(ResponseDecision::CloseDirty));
            assert_eq!(dirty.decision_count(), 1);
        }

        let mut partial = ResponseDispositionState::default();
        assert_eq!(
            partial.apply(ResponseEvent::Partial),
            ResponseDisposition::Partial
        );
        assert_eq!(partial.decision(), None);
        assert_eq!(
            partial.apply(ResponseEvent::Drop),
            ResponseDisposition::CloseDirty
        );
        assert_eq!(partial.decision_count(), 1);

        let mut python = ResponseDispositionState::default();
        assert_eq!(
            python.apply(ResponseEvent::PythonExact),
            ResponseDisposition::PythonExact
        );
        assert_eq!(
            python.apply(ResponseEvent::Drop),
            ResponseDisposition::PythonExact
        );
        assert_eq!(python.decision(), None);
        assert_eq!(python.decision_count(), 0);
        assert!(!python.native_lease());
    }

    #[test]
    fn unleased_native_response_never_claims_a_pool_lease() {
        let mut response = ResponseDispositionState::without_native_lease();

        assert!(!response.native_lease());
        assert_eq!(
            response.apply(ResponseEvent::CleanEof),
            ResponseDisposition::Reusable
        );
        assert!(!response.native_lease());
    }

    #[test]
    fn response_stream_events_make_exactly_one_terminal_decision() {
        let mut clean = ResponseDispositionState::without_native_lease();
        assert_eq!(
            clean.apply(ResponseEvent::Partial),
            ResponseDisposition::Partial
        );
        assert_eq!(clean.decision_count(), 0);
        assert_eq!(
            clean.apply(ResponseEvent::CleanEof),
            ResponseDisposition::Reusable
        );
        assert_eq!(clean.decision(), Some(ResponseDecision::Reusable));
        assert_eq!(clean.decision_count(), 1);
        assert_eq!(
            clean.apply(ResponseEvent::Drop),
            ResponseDisposition::Reusable
        );
        assert_eq!(clean.decision_count(), 1);
        assert!(!clean.native_lease());

        for partial in [false, true] {
            for event in [
                ResponseEvent::Close,
                ResponseEvent::Drop,
                ResponseEvent::ReadError,
                ResponseEvent::ProtocolError,
                ResponseEvent::Cancel,
            ] {
                let mut dirty = ResponseDispositionState::without_native_lease();
                if partial {
                    assert_eq!(
                        dirty.apply(ResponseEvent::Partial),
                        ResponseDisposition::Partial
                    );
                } else {
                    assert_eq!(dirty.state(), ResponseDisposition::Open);
                }
                assert_eq!(dirty.decision_count(), 0);
                assert_eq!(dirty.apply(event), ResponseDisposition::CloseDirty);
                assert_eq!(dirty.decision(), Some(ResponseDecision::CloseDirty));
                assert_eq!(dirty.decision_count(), 1);
                assert_eq!(
                    dirty.apply(ResponseEvent::CleanEof),
                    ResponseDisposition::CloseDirty
                );
                assert_eq!(dirty.decision_count(), 1);
                assert!(!dirty.native_lease());
            }
        }
    }

    #[test]
    fn connection_driver_failure_maps_to_connection_error_and_one_dirty_read_decision() {
        let error = crate::Error::connection("deterministic test driver failure");
        assert_eq!(error.kind(), crate::ErrorKind::Connection);

        let mut response = ResponseDispositionState::without_native_lease();
        assert_eq!(
            response.apply(ResponseEvent::Partial),
            ResponseDisposition::Partial
        );
        assert_eq!(
            response.apply(ResponseEvent::ReadError),
            ResponseDisposition::CloseDirty
        );
        assert_eq!(response.decision(), Some(ResponseDecision::CloseDirty));
        assert_eq!(response.decision_count(), 1);
        assert_eq!(
            response.apply(ResponseEvent::ReadError),
            ResponseDisposition::CloseDirty
        );
        assert_eq!(response.decision_count(), 1);
    }

    async fn wait_for_pending_poll(pending: &Receiver<()>) {
        loop {
            match pending.try_recv() {
                Ok(()) => return,
                Err(TryRecvError::Empty) => tokio::task::yield_now().await,
                Err(TryRecvError::Disconnected) => {
                    panic!("response body task ended before reporting Pending")
                }
            }
        }
    }

    #[test]
    fn pending_response_body_driver_failure_is_typed_terminal_and_cleaned_once() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build deterministic body-driver runtime");
        let (body, driver_failure, probe) = ResponseBody::test_pending_body_and_driver();
        let (pending_tx, pending_rx) = mpsc::channel();

        let (mut body, item) = runtime.block_on(async {
            let task = tokio::spawn(async move {
                let mut body = body;
                let mut pending_tx = Some(pending_tx);
                let item = poll_fn(|context| {
                    let result = Pin::new(&mut body).poll_next(context);
                    if result.is_pending()
                        && let Some(pending_tx) = pending_tx.take()
                    {
                        pending_tx
                            .send(())
                            .expect("report pending response body poll");
                    }
                    result
                })
                .await;
                (body, item)
            });

            tokio::time::timeout(Duration::from_secs(1), wait_for_pending_poll(&pending_rx))
                .await
                .expect("response body did not remain pending before driver failure");
            driver_failure.fail("deterministic test driver failure");
            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .expect("driver failure did not wake response body")
                .expect("response body task failed")
        });

        let error = item
            .expect("driver failure did not yield an error")
            .expect_err("driver failure unexpectedly yielded bytes");
        assert_eq!(error.kind(), crate::ErrorKind::Connection);
        assert_eq!(
            error.to_string(),
            "HTTP/1.1 connection driver failed: deterministic test driver failure"
        );
        assert!(
            runtime
                .block_on(poll_fn(|context| Pin::new(&mut body).poll_next(context)))
                .is_none(),
            "driver failure must be terminal"
        );
        assert_eq!(probe.disposition(), ResponseDisposition::CloseDirty);
        assert_eq!(probe.decision_count(), 1);
        assert_eq!(probe.cleanup_count(), 1);
        drop(body);
        assert_eq!(probe.decision_count(), 1);
        assert_eq!(probe.cleanup_count(), 1);
    }
}
