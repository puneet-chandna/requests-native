//! Running one blocking exchange on the thread that asked for it.
//!
//! A blocking caller has nothing else to do until its response arrives, so
//! handing the exchange to a reactor thread only adds two thread wakeups to
//! every request. Here the caller polls the exchange itself, and its socket
//! waits by blocking in the read or write the exchange needs next.
//!
//! Nothing may sleep while other work is ready, so a socket blocks only once
//! per poll, and only after a poll in which nothing could make progress or
//! right after it wrote the request the caller is now waiting on. Each wait is
//! bounded by the nearest deadline and by the caller's tick, which is when the
//! caller looks for signals and when wakes from other threads are noticed.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::io::{self, Read, Write};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use super::ConnectedSocket;

/// The shortest socket timeout worth asking for; zero means "no timeout".
const MINIMUM_WAIT: Duration = Duration::from_millis(1);
/// Most bytes one read may return.
///
/// hyper doubles its buffer whenever a read fills it. Staying one byte short of
/// 64 KiB stops it there. Larger buffers cost more than the calls they save:
/// they are cleared before every read, and allocators such as glibc's hand
/// them back to the system each time, so every read page-faults again.
const MAXIMUM_READ: usize = 64 * 1024 - 1;

/// The longest a blocked write keeps the socket from being read. A peer may
/// answer without taking the rest of the request.
const MAXIMUM_WRITE_WAIT: Duration = Duration::from_millis(10);

#[derive(Clone, Copy)]
struct Turn {
    /// Identifies one poll of one exchange.
    number: u64,
    may_block: bool,
    /// Whether a socket was asked for progress at all.
    reached_socket: bool,
    /// Whether a blocking wait ended without any.
    waited: bool,
    /// Whether a read must reach the socket even if it was just drained.
    thorough: bool,
    foreign_wake: bool,
    /// Whether this is a lone poll, in which nothing may block.
    polling: bool,
    tick: Duration,
    deadline: Option<Instant>,
}

thread_local! {
    static TURN: Cell<Option<Turn>> = const { Cell::new(None) };
    static NEXT_TURN: Cell<u64> = const { Cell::new(1) };
    static WAKER: RefCell<Option<Arc<CallerWaker>>> = const { RefCell::new(None) };
}

struct CallerWaker {
    thread: Thread,
    woken: AtomicBool,
}

impl Wake for CallerWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if !self.woken.swap(true, Ordering::AcqRel) && self.thread.id() != thread_id() {
            self.thread.unpark();
        }
    }
}

fn thread_id() -> std::thread::ThreadId {
    std::thread::current().id()
}

/// Installs a turn for one poll and restores what was there, even on unwind.
struct TurnGuard(Option<Turn>);

impl TurnGuard {
    fn enter(turn: Option<Turn>) -> Self {
        Self(TURN.replace(turn))
    }
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        TURN.set(self.0);
    }
}

/// Whether the exchange being polled belongs to this thread.
pub(crate) fn is_active() -> bool {
    TURN.get().is_some()
}

fn update(change: impl FnOnce(&mut Turn)) {
    if let Some(mut turn) = TURN.get() {
        change(&mut turn);
        TURN.set(Some(turn));
    }
}

/// Poll `poll` with reads that always ask the socket.
pub(crate) fn thoroughly<T>(poll: impl FnOnce() -> T) -> T {
    let previous = TURN.get().is_some_and(|turn| turn.thorough);
    update(|turn| turn.thorough = true);
    let result = poll();
    update(|turn| turn.thorough = previous);
    result
}

/// Note that another thread will wake this exchange, so that waiting on the
/// socket cannot delay that wake for long.
pub(crate) fn expect_foreign_wake() {
    update(|turn| turn.foreign_wake = true);
}

/// Whether `deadline` has passed, or `None` when the caller is not driving.
pub(crate) fn poll_deadline(deadline: Instant) -> Option<Poll<()>> {
    TURN.get()?;
    if Instant::now() >= deadline {
        return Some(Poll::Ready(()));
    }
    update(|turn| {
        turn.deadline = Some(
            turn.deadline
                .map_or(deadline, |current| current.min(deadline)),
        );
    });
    Some(Poll::Pending)
}

/// Drive `future` to completion on this thread.
///
/// `check` runs after every wait that brought nothing, outside the exchange, and
/// ends it early by returning an error.
pub(crate) fn run<F, E>(
    mut future: Pin<&mut F>,
    tick: Duration,
    mut check: impl FnMut() -> Result<(), E>,
) -> Result<F::Output, E>
where
    F: Future,
{
    // A check may run a signal handler that starts an exchange of its own.
    let signal = WAKER
        .with(|cached| cached.try_borrow_mut().ok()?.take())
        .unwrap_or_else(|| {
            Arc::new(CallerWaker {
                thread: std::thread::current(),
                woken: AtomicBool::new(false),
            })
        });
    let waker = Waker::from(Arc::clone(&signal));
    let mut context = Context::from_waker(&waker);
    let mut may_block = false;
    let mut foreign_wake = false;
    let mut checked = Instant::now();
    let output = loop {
        signal.woken.store(false, Ordering::Release);
        let number = NEXT_TURN.get();
        NEXT_TURN.set(number + 1);
        let (poll, turn) = {
            let _guard = TurnGuard::enter(Some(Turn {
                number,
                may_block,
                reached_socket: false,
                waited: false,
                thorough: false,
                foreign_wake: false,
                polling: false,
                tick: if foreign_wake { MINIMUM_WAIT } else { tick },
                deadline: None,
            }));
            let poll = future.as_mut().poll(&mut context);
            (poll, TURN.get().expect("turn stays installed for its poll"))
        };
        if let Poll::Ready(output) = poll {
            break output;
        }
        foreign_wake = turn.foreign_wake;
        may_block = !signal.woken.load(Ordering::Acquire);
        if may_block && !turn.reached_socket {
            // Nothing here waits on a socket, so a wake must come from another
            // thread, such as one resolving a name.
            std::thread::park_timeout(limit(tick, turn.deadline));
            may_block = false;
        }
        // Data that keeps arriving must not postpone the check indefinitely.
        if turn.waited || !turn.reached_socket || checked.elapsed() >= tick {
            check()?;
            checked = Instant::now();
        }
    };
    drop(waker);
    WAKER.with(|cached| {
        if let Ok(mut cached) = cached.try_borrow_mut() {
            *cached = Some(signal);
        }
    });
    Ok(output)
}

/// Poll `future` once without waiting for anything.
pub(crate) fn poll<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let number = NEXT_TURN.get();
    NEXT_TURN.set(number + 1);
    let _guard = TurnGuard::enter(Some(Turn {
        number,
        may_block: false,
        reached_socket: false,
        waited: false,
        thorough: false,
        foreign_wake: false,
        polling: true,
        tick: MINIMUM_WAIT,
        deadline: None,
    }));
    future.poll(&mut Context::from_waker(Waker::noop()))
}

fn limit(tick: Duration, deadline: Option<Instant>) -> Duration {
    deadline
        .map_or(tick, |deadline| {
            tick.min(deadline.saturating_duration_since(Instant::now()))
        })
        .max(MINIMUM_WAIT)
}

/// A socket that blocks the thread driving it, or registers with the current
/// runtime when a task polls it instead.
pub(crate) enum CallerStream {
    Caller(CallerSocket),
    Runtime {
        stream: tokio::net::TcpStream,
        socket: Arc<ConnectedSocket>,
    },
    /// Only observable if changing between the two failed.
    Failed,
}

pub(crate) struct CallerSocket {
    socket: Arc<ConnectedSocket>,
    read_timeout: Option<Duration>,
    write_timeout: Option<Duration>,
    /// The turn in which a read last emptied the socket.
    drained: u64,
    write_blocked: bool,
    /// Why the peer takes no more bytes, until everything it sent is read.
    write_error: Option<io::Error>,
    /// Whether nothing is left to read after a failed write.
    exhausted: bool,
}

impl CallerStream {
    pub(crate) fn new(socket: Arc<ConnectedSocket>) -> Self {
        Self::Caller(CallerSocket::new(socket))
    }

    fn caller(&mut self) -> io::Result<&mut CallerSocket> {
        if let Self::Runtime { .. } = self {
            let Self::Runtime { stream, socket } = std::mem::replace(self, Self::Failed) else {
                unreachable!("matched above");
            };
            // Deregisters the duplicate and closes it; the original remains.
            drop(stream);
            *self = Self::new(socket);
        }
        match self {
            Self::Caller(socket) => Ok(socket),
            _ => Err(io::ErrorKind::NotConnected.into()),
        }
    }

    fn runtime(&mut self) -> io::Result<Pin<&mut tokio::net::TcpStream>> {
        if let Self::Caller(socket) = self {
            let socket = Arc::clone(&socket.socket);
            socket.set_blocking(false)?;
            let stream = tokio::net::TcpStream::from_std(socket.stream.try_clone()?)?;
            *self = Self::Runtime { stream, socket };
        }
        match self {
            Self::Runtime { stream, .. } => Ok(Pin::new(stream)),
            _ => Err(io::ErrorKind::NotConnected.into()),
        }
    }
}

impl CallerSocket {
    fn new(socket: Arc<ConnectedSocket>) -> Self {
        Self {
            socket,
            read_timeout: None,
            write_timeout: None,
            drained: 0,
            write_blocked: false,
            write_error: None,
            exhausted: false,
        }
    }

    /// Fail a write only after the peer's answer was read.
    ///
    /// A peer may answer and hang up before it took the whole request. The
    /// answer has arrived by the time a write notices that, and Requests
    /// delivers it.
    fn poll_failed_write(&mut self, turn: Turn) -> Poll<io::Result<usize>> {
        // A read would have used up the permission to block, so whoever writes
        // here, such as a TLS handshake, waits for nothing but the write.
        if (self.exhausted || turn.may_block)
            && let Some(error) = self.write_error.take()
        {
            return Poll::Ready(Err(error));
        }
        Poll::Pending
    }

    fn poll_read(&mut self, turn: Turn, buffer: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        if buffer.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        update(|turn| turn.reached_socket = true);
        // A blocked write goes first: the peer may be waiting for the rest.
        let block = turn.may_block && !self.write_blocked;
        if !block && !turn.thorough && self.drained == turn.number {
            return Poll::Pending;
        }
        let mut unbounded = None;
        if block {
            let timeout = Some(limit(turn.tick, turn.deadline));
            if self.read_timeout != timeout {
                // macOS refuses this for a socket the peer has reset, which can
                // still hold bytes to read.
                match self.socket.stream.set_read_timeout(timeout) {
                    Ok(()) => self.read_timeout = timeout,
                    Err(error) => unbounded = Some(error),
                }
            }
        }
        let block = block && unbounded.is_none();
        self.socket.set_blocking(block)?;
        let space = buffer.initialize_unfilled_to(buffer.remaining().min(MAXIMUM_READ));
        let capacity = space.len();
        let result = (&self.socket.stream).read(space);
        if block {
            update(|turn| {
                turn.may_block = false;
                turn.waited = result.as_ref().err().is_some_and(is_unfinished);
            });
        }
        if self.write_error.is_some() && !matches!(result, Ok(1..)) {
            self.exhausted = true;
        }
        match result {
            Ok(read) => {
                buffer.advance(read);
                if read < capacity {
                    self.drained = turn.number;
                }
                // Whoever wanted these bytes acts on them before anything waits.
                update(|turn| turn.may_block = false);
                Poll::Ready(Ok(()))
            }
            Err(error) if is_unfinished(&error) => {
                if let Some(error) = unbounded {
                    return Poll::Ready(Err(error));
                }
                if !block {
                    self.drained = turn.number;
                }
                Poll::Pending
            }
            Err(error) => Poll::Ready(Err(error)),
        }
    }

    fn poll_write(&mut self, turn: Turn, bytes: &[u8]) -> Poll<io::Result<usize>> {
        update(|turn| turn.reached_socket = true);
        if self.write_error.is_some() {
            return self.poll_failed_write(turn);
        }
        let mut block = turn.may_block && self.write_blocked;
        if block {
            let timeout = Some(limit(turn.tick.min(MAXIMUM_WRITE_WAIT), turn.deadline));
            if self.write_timeout != timeout {
                match self.socket.stream.set_write_timeout(timeout) {
                    Ok(()) => self.write_timeout = timeout,
                    // The write itself reports what is wrong with the socket.
                    Err(_) => block = false,
                }
            }
        }
        self.socket.set_blocking(block)?;
        let result = (&self.socket.stream).write(bytes);
        if block {
            update(|turn| {
                turn.may_block = false;
                turn.waited = result.as_ref().err().is_some_and(is_unfinished);
            });
        }
        match result {
            Ok(written) => {
                self.write_blocked = written < bytes.len();
                if !self.write_blocked {
                    // The request is out; the next read waits for its answer.
                    self.drained = 0;
                    update(|turn| turn.may_block = !turn.polling);
                }
                Poll::Ready(Ok(written))
            }
            Err(error) if is_unfinished(&error) => {
                self.write_blocked = true;
                Poll::Pending
            }
            Err(error) => {
                self.write_blocked = false;
                self.write_error = Some(error);
                self.exhausted = false;
                self.drained = 0;
                self.socket.write_failed.store(true, Ordering::Relaxed);
                // Whatever the peer sent before is read first.
                update(|turn| turn.may_block = false);
                Poll::Pending
            }
        }
    }
}

fn is_unfinished(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

impl AsyncRead for CallerStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match TURN.get() {
            Some(turn) => self.caller()?.poll_read(turn, buffer),
            None => self.runtime()?.poll_read(context, buffer),
        }
    }
}

impl AsyncWrite for CallerStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        match TURN.get() {
            Some(turn) => self.caller()?.poll_write(turn, bytes),
            None => self.runtime()?.poll_write(context, bytes),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        match TURN.get() {
            Some(_) => Poll::Ready(
                self.caller()?
                    .socket
                    .stream
                    .shutdown(std::net::Shutdown::Write),
            ),
            None => self.runtime()?.poll_shutdown(context),
        }
    }
}
