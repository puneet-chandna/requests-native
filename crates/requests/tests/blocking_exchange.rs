//! Blocking exchanges, which the calling thread drives itself.

#![cfg(feature = "blocking")]

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

use bytes::Bytes;
use requests_native::blocking::{Client, Response};
use requests_native::{AsyncBody, BodySource, ErrorKind, Timeout};

const BOUND: Duration = Duration::from_secs(10);

struct Server {
    url: String,
    connections: Arc<AtomicUsize>,
}

/// Serve every connection on its own thread, telling the handler its number.
fn serve(
    handler: impl Fn(usize, &mut TcpStream) -> io::Result<()> + Send + Sync + 'static,
) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let url = format!("http://{}/", listener.local_addr().expect("server address"));
    let connections = Arc::new(AtomicUsize::new(0));
    let accepted = Arc::clone(&connections);
    let handler = Arc::new(handler);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.expect("accept test connection");
            stream.set_read_timeout(Some(BOUND)).expect("bound reads");
            let number = accepted.fetch_add(1, Ordering::SeqCst);
            let handler = Arc::clone(&handler);
            thread::spawn(move || {
                let _ = handler(number, &mut stream);
            });
        }
    });
    Server { url, connections }
}

impl Server {
    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

/// Read one request, returning its head and body, or `None` at a clean close.
fn read_request(stream: &mut TcpStream) -> io::Result<Option<(String, Vec<u8>)>> {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte)? == 0 {
            return Ok(None);
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).expect("ASCII request head");
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().expect("content length"))
        })
        .unwrap_or(0);
    let mut body = vec![0; length];
    stream.read_exact(&mut body)?;
    Ok(Some((head, body)))
}

fn answer(stream: &mut TcpStream, body: &[u8]) -> io::Result<()> {
    let mut response =
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    response.extend_from_slice(body);
    stream.write_all(&response)
}

fn echo_server() -> Server {
    serve(|_, stream| {
        while let Some((_, body)) = read_request(stream)? {
            answer(stream, if body.is_empty() { b"ok" } else { &body })?;
        }
        Ok(())
    })
}

fn read_timeout(read: Duration) -> Timeout {
    Timeout {
        connect: None,
        read: Some(read),
        total: None,
    }
}

fn read_all(response: Response) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    response.into_body().read_to_end(&mut body)?;
    Ok(body)
}

#[test]
fn sequential_exchanges_reuse_one_connection() {
    let server = echo_server();
    let client = Client::new().unwrap();
    for _ in 0..50 {
        assert_eq!(
            &client.get(&server.url).send().unwrap().bytes().unwrap()[..],
            b"ok"
        );
        assert_eq!(
            read_all(client.get(&server.url).send().unwrap()).unwrap(),
            b"ok"
        );
    }
    assert_eq!(server.connections(), 1);
}

#[test]
fn a_pooled_connection_moves_between_threads_and_bodies_do_too() {
    let server = echo_server();
    let client = Client::new().unwrap();
    client.get(&server.url).send().unwrap().bytes().unwrap();
    for _ in 0..5 {
        let mover = client.clone();
        let url = server.url.clone();
        let response = thread::spawn(move || mover.get(url).send().unwrap())
            .join()
            .unwrap();
        assert_eq!(read_all(response).unwrap(), b"ok");
    }
    assert_eq!(server.connections(), 1);
}

#[test]
fn concurrent_callers_each_get_their_own_answer() {
    let server = echo_server();
    let client = Client::new().unwrap();
    thread::scope(|scope| {
        for caller in 0..16 {
            let (client, url) = (&client, &server.url);
            scope.spawn(move || {
                for request in 0..100 {
                    let body = format!("{caller}/{request}").into_bytes();
                    let echoed = client.post(url).body(body.clone()).send().unwrap();
                    assert_eq!(&echoed.bytes().unwrap()[..], &body[..]);
                }
            });
        }
    });
    assert!(server.connections() <= 16);
}

#[test]
fn the_head_is_returned_before_a_delayed_body() {
    let (release, released) = mpsc::channel::<()>();
    let released = std::sync::Mutex::new(released);
    let server = serve(move |_, stream| {
        read_request(stream)?;
        // The head and part of the body share a segment, which must not make the
        // caller wait for the rest.
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nfirst")?;
        released.lock().unwrap().recv_timeout(BOUND).unwrap();
        stream.write_all(b"-last")
    });
    let started = Instant::now();
    let response = Client::new().unwrap().get(&server.url).send().unwrap();
    let mut body = response.into_body();
    let mut first = [0_u8; 5];
    body.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"first");
    assert!(started.elapsed() < Duration::from_secs(2));
    release.send(()).unwrap();
    let mut rest = Vec::new();
    body.read_to_end(&mut rest).unwrap();
    assert_eq!(rest, b"-last");
}

#[test]
fn a_silent_server_hits_the_read_timeout_on_time_for_heads_and_bodies() {
    let server = serve(|number, stream| {
        read_request(stream)?;
        if number == 1 {
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\npart")?;
        }
        // Hold the connection open until the client gives up.
        let _ = stream.read(&mut [0_u8; 1]);
        Ok(())
    });
    let client = Client::builder()
        .timeout(read_timeout(Duration::from_millis(150)))
        .build()
        .unwrap();
    let on_time = |started: Instant| {
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_millis(150), "{elapsed:?}");
        assert!(elapsed < Duration::from_millis(1500), "{elapsed:?}");
    };

    let started = Instant::now();
    let error = client.get(&server.url).send().err().unwrap();
    assert_eq!(error.kind(), ErrorKind::ReadTimeout);
    on_time(started);

    let response = client.get(&server.url).send().unwrap();
    let started = Instant::now();
    assert_eq!(
        response.bytes().err().unwrap().kind(),
        ErrorKind::ReadTimeout
    );
    on_time(started);
}

#[test]
fn a_steady_body_outlives_its_read_timeout_but_not_the_total_one() {
    let server = serve(|_, stream| {
        while read_request(stream)?.is_some() {
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n")?;
            for _ in 0..10 {
                thread::sleep(Duration::from_millis(40));
                stream.write_all(b"x")?;
            }
        }
        Ok(())
    });
    let client = Client::new().unwrap();
    let response = client
        .get(&server.url)
        .timeout(read_timeout(Duration::from_millis(250)))
        .send()
        .unwrap();
    assert_eq!(&response.bytes().unwrap()[..], b"xxxxxxxxxx");

    let started = Instant::now();
    let error = client
        .get(&server.url)
        .timeout(Timeout {
            connect: None,
            read: Some(Duration::from_millis(250)),
            total: Some(Duration::from_millis(120)),
        })
        .send()
        .and_then(Response::bytes)
        .err()
        .unwrap();
    assert!(error.to_string().contains("total"), "{error}");
    assert!(started.elapsed() < Duration::from_millis(380));
}

#[test]
fn closed_connections_are_replaced_instead_of_reused() {
    // Announced, unannounced after a full response, and closed while idle.
    let server = serve(|number, stream| {
        read_request(stream)?;
        if number == 0 {
            return stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
        answer(stream, b"ok")
    });
    let client = Client::new().unwrap();
    for request in 0..40 {
        if request % 2 == 0 {
            thread::sleep(Duration::from_millis(5));
        }
        // An immediate reuse can still race the server's close, which the
        // client reports rather than hides.
        match client.get(&server.url).send().and_then(Response::bytes) {
            Ok(body) => assert_eq!(&body[..], b"ok"),
            Err(error) => assert!(request % 2 == 1, "idle close was not noticed: {error}"),
        }
    }
}

#[test]
fn an_announced_close_ends_the_connection_with_its_response() {
    let (closed, was_closed) = mpsc::channel();
    let closed = std::sync::Mutex::new(closed);
    let server = serve(move |_, stream| {
        read_request(stream)?;
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")?;
        let read = stream.read(&mut [0_u8; 1]);
        closed.lock().unwrap().send(matches!(read, Ok(0))).unwrap();
        Ok(())
    });
    let client = Client::new().unwrap();
    client.get(&server.url).send().unwrap().bytes().unwrap();
    // The client is still alive, so only the response can have closed it.
    assert!(was_closed.recv_timeout(Duration::from_secs(2)).unwrap());
    drop(client);
}

#[test]
fn a_body_delimited_by_close_and_a_truncated_one_differ() {
    let server = serve(|number, stream| {
        read_request(stream)?;
        if number == 0 {
            stream.write_all(b"HTTP/1.1 200 OK\r\n\r\nuntil close")
        } else {
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\ntoo short")
        }
    });
    let client = Client::new().unwrap();
    let body = client.get(&server.url).send().unwrap().bytes().unwrap();
    assert_eq!(&body[..], b"until close");
    let error = client
        .get(&server.url)
        .send()
        .unwrap()
        .bytes()
        .err()
        .unwrap();
    assert_eq!(error.kind(), ErrorKind::ResponseBody);
}

#[test]
fn a_response_followed_by_stray_bytes_is_still_delivered() {
    let server = serve(|_, stream| {
        read_request(stream)?;
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nbodystray")?;
        // Hold the connection open: only the stray bytes may retire it.
        let _ = stream.read(&mut [0_u8; 1]);
        Ok(())
    });
    let client = Client::new().unwrap();
    for _ in 0..3 {
        let body = client.get(&server.url).send().unwrap().bytes().unwrap();
        assert_eq!(&body[..], b"body");
    }
    assert_eq!(server.connections(), 3);
}

#[test]
fn large_bodies_survive_a_peer_that_stops_reading_to_write() {
    const SIZE: usize = 24 * 1024 * 1024;
    // Echoing while reading fills both directions, so the client must keep
    // reading whenever its own write cannot proceed.
    let server = serve(|_, stream| {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0_u8; 1];
            stream.read_exact(&mut byte)?;
            head.push(byte[0]);
        }
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {SIZE}\r\n\r\n")?;
        let mut left = SIZE;
        let mut chunk = vec![0_u8; 64 * 1024];
        while left > 0 {
            let read = stream.read(&mut chunk)?;
            stream.write_all(&chunk[..read])?;
            left -= read;
        }
        Ok(())
    });
    let sent: Vec<u8> = (0..SIZE).map(|index| (index % 251) as u8).collect();
    let started = Instant::now();
    let response = Client::new()
        .unwrap()
        .post(&server.url)
        .body(sent.clone())
        .send()
        .unwrap();
    let received = response.bytes().unwrap();
    assert!(received[..] == sent[..], "echoed body differs");
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
}

/// Read a request head and whatever part of the body came with it.
fn read_head(stream: &mut TcpStream) -> io::Result<String> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0_u8; 1];
        stream.read_exact(&mut byte)?;
        head.push(byte[0]);
    }
    Ok(String::from_utf8(head).expect("ASCII request head"))
}

const EARLY_ANSWER: &[u8] = b"HTTP/1.1 413 Too Large\r\nContent-Length: 3\r\n\r\nbig";

// Windows takes a whole upload at once, even while the peer reads nothing.
#[cfg(unix)]
#[test]
fn an_early_answer_is_delivered_when_the_peer_stops_reading() {
    let server = serve(|_, stream| {
        if read_head(stream)?.starts_with("GET") {
            return answer(stream, b"ok");
        }
        stream.write_all(EARLY_ANSWER)?;
        thread::sleep(BOUND);
        Ok(())
    });
    let client = Client::new().unwrap();
    let started = Instant::now();
    let response = client
        .post(&server.url)
        .body(vec![0_u8; 32 * 1024 * 1024])
        .send()
        .unwrap();
    assert_eq!(response.status(), 413);
    assert_eq!(&response.bytes().unwrap()[..], b"big");
    // The rest of the upload is still owed on that connection.
    let next = client.get(&server.url).send().unwrap();
    assert_eq!(&next.bytes().unwrap()[..], b"ok");
    assert_eq!(server.connections(), 2);
    assert!(
        started.elapsed() < BOUND / 2,
        "took {:?}",
        started.elapsed()
    );
}

// Windows discards what it received when the peer resets a connection.
#[cfg(unix)]
#[test]
fn an_early_answer_is_delivered_when_the_peer_hangs_up() {
    let server = serve(|number, stream| {
        read_head(stream)?;
        thread::sleep(Duration::from_millis(number as u64 % 3));
        // One write: closing with unread bytes discards what is not yet sent.
        stream.write_all(
            b"HTTP/1.1 413 Too Large\r\nConnection: close\r\nContent-Length: 3\r\n\r\nbig",
        )
    });
    let client = Client::new().unwrap();
    for size in [1024 * 1024, 16 * 1024 * 1024] {
        for _ in 0..10 {
            let response = client
                .post(&server.url)
                .body(vec![0_u8; size])
                .send()
                .unwrap();
            assert_eq!(response.status(), 413);
            assert_eq!(&response.bytes().unwrap()[..], b"big");
        }
    }
}

#[test]
fn an_answered_upload_is_finished_before_the_next_request() {
    const SIZE: usize = 16 * 1024 * 1024;
    let (report, reports) = mpsc::channel();
    let report = std::sync::Mutex::new(report);
    let server = serve(move |_, stream| {
        while let Ok(head) = read_head(stream) {
            if head.starts_with("GET") {
                answer(stream, b"ok")?;
                continue;
            }
            stream.write_all(EARLY_ANSWER)?;
            thread::sleep(Duration::from_millis(100));
            let mut body = vec![0; SIZE];
            stream.read_exact(&mut body)?;
            let intact = body.iter().all(|byte| *byte == 7);
            report.lock().unwrap().send(intact).unwrap();
        }
        Ok(())
    });
    let client = Client::new().unwrap();
    for names in [None, Some(vec!["X-Spelling".to_owned()])] {
        let named = |request: requests_native::blocking::RequestBuilder| match &names {
            Some(names) => request.python_header_names(names.clone()),
            None => request,
        };
        let response = named(client.post(&server.url).body(vec![7_u8; SIZE]))
            .send()
            .unwrap();
        assert_eq!(&response.bytes().unwrap()[..], b"big");
        assert!(reports.recv_timeout(BOUND).unwrap(), "upload differs");
        let next = named(client.get(&server.url)).send().unwrap();
        assert_eq!(&next.bytes().unwrap()[..], b"ok");
    }
    assert_eq!(server.connections(), 1);
}

// Windows takes a whole upload at once, even while the peer reads nothing.
#[cfg(unix)]
#[test]
fn the_read_timeout_starts_when_the_peer_has_taken_the_request() {
    const SIZE: usize = 16 * 1024 * 1024;
    let server = serve(|_, stream| {
        read_head(stream)?;
        // Take longer than the timeout in total, but never pause that long.
        let mut body = vec![0; SIZE / 16];
        for _ in 0..16 {
            stream.read_exact(&mut body)?;
            thread::sleep(Duration::from_millis(60));
        }
        answer(stream, b"ok")
    });
    let response = Client::new()
        .unwrap()
        .post(&server.url)
        .body(vec![0_u8; SIZE])
        .timeout(read_timeout(Duration::from_millis(400)))
        .send()
        .unwrap();
    assert_eq!(&response.bytes().unwrap()[..], b"ok");
}

#[test]
fn a_write_that_fails_without_an_answer_is_an_error() {
    let server = serve(|_, stream| {
        read_head(stream)?;
        stream.shutdown(Shutdown::Both)
    });
    let started = Instant::now();
    Client::new()
        .unwrap()
        .post(&server.url)
        .body(vec![0_u8; 16 * 1024 * 1024])
        .send()
        .err()
        .expect("nothing answered the request");
    assert!(started.elapsed() < BOUND / 2);
}

#[test]
fn a_connection_that_fails_while_it_is_established_is_an_error() {
    // Closing with unread bytes resets the connection.
    let server = serve(|_, _| Ok(()));
    for scheme in ["http", "https"] {
        let url = server.url.replace("http", scheme);
        for _ in 0..20 {
            let started = Instant::now();
            Client::new()
                .unwrap()
                .get(&url)
                .send()
                .err()
                .expect("nothing answered the request");
            assert!(started.elapsed() < BOUND / 2);
        }
    }
}

/// A body whose chunks come from another thread, one at a time.
struct ProducedBody {
    chunks: usize,
    pending: Arc<std::sync::Mutex<(bool, Option<Waker>)>>,
}

impl ProducedBody {
    fn new(chunks: usize) -> Self {
        Self {
            chunks,
            pending: Arc::default(),
        }
    }
}

impl AsyncBody for ProducedBody {
    fn size_hint(&self) -> Option<u64> {
        None
    }

    fn poll_next(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<requests_native::Result<Bytes>>> {
        if self.chunks == 0 {
            return Poll::Ready(None);
        }
        let shared = Arc::clone(&self.pending);
        let mut state = shared.lock().unwrap();
        if std::mem::take(&mut state.0) {
            self.chunks -= 1;
            return Poll::Ready(Some(Ok(Bytes::from_static(b"chunk"))));
        }
        if state.1.replace(context.waker().clone()).is_none() {
            let shared = Arc::clone(&self.pending);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(1));
                let mut state = shared.lock().unwrap();
                state.0 = true;
                state.1.take().unwrap().wake();
            });
        }
        Poll::Pending
    }
}

#[test]
fn a_streamed_upload_is_finished_after_an_early_answer() {
    let (report, reports) = mpsc::channel();
    let report = std::sync::Mutex::new(report);
    let server = serve(move |_, stream| {
        while let Ok(head) = read_head(stream) {
            if head.starts_with("GET") {
                answer(stream, b"ok")?;
                continue;
            }
            stream.write_all(EARLY_ANSWER)?;
            let mut body = Vec::new();
            while !body.ends_with(b"0\r\n\r\n") {
                let mut byte = [0_u8; 1];
                stream.read_exact(&mut byte)?;
                body.push(byte[0]);
            }
            let chunks = String::from_utf8_lossy(&body).matches("chunk").count();
            report.lock().unwrap().send(chunks).unwrap();
        }
        Ok(())
    });
    let client = Client::new().unwrap();
    let response = client
        .post(&server.url)
        .body(BodySource::Stream(Box::pin(ProducedBody::new(30))))
        .send()
        .unwrap();
    assert_eq!(&response.bytes().unwrap()[..], b"big");
    let next = client.get(&server.url).send().unwrap();
    assert_eq!(&next.bytes().unwrap()[..], b"ok");
    assert_eq!(reports.recv_timeout(BOUND).unwrap(), 30);
    assert_eq!(server.connections(), 1);
}

#[test]
fn a_streamed_upload_shares_the_pool_and_follows_its_producer() {
    let server = serve(|_, stream| {
        loop {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut byte = [0_u8; 1];
                if stream.read(&mut byte)? == 0 {
                    return Ok(());
                }
                head.push(byte[0]);
            }
            if String::from_utf8_lossy(&head).contains("chunked") {
                let mut body = Vec::new();
                while !body.ends_with(b"0\r\n\r\n") {
                    let mut byte = [0_u8; 1];
                    stream.read_exact(&mut byte)?;
                    body.push(byte[0]);
                }
                let chunks = String::from_utf8_lossy(&body).matches("chunk").count();
                answer(stream, chunks.to_string().as_bytes())?;
            } else {
                answer(stream, b"ok")?;
            }
        }
    });
    let client = Client::new().unwrap();
    let started = Instant::now();
    for _ in 0..3 {
        // The connection moves from this thread to a reactor and back.
        assert_eq!(
            &client.get(&server.url).send().unwrap().bytes().unwrap()[..],
            b"ok"
        );
        let response = client
            .post(&server.url)
            .body(BodySource::Stream(Box::pin(ProducedBody::new(40))))
            .send()
            .unwrap();
        assert_eq!(&response.bytes().unwrap()[..], b"40");
    }
    assert_eq!(server.connections(), 1);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn refused_and_unresolvable_peers_fail_like_any_other_dial() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let client = Client::new().unwrap();
    let refused = client.get(format!("http://127.0.0.1:{port}/")).send();
    assert_eq!(refused.err().unwrap().kind(), ErrorKind::Connect);
    let unknown = client.get("http://no-such-host.invalid/").send();
    assert_eq!(unknown.err().unwrap().kind(), ErrorKind::Dns);
    let server = echo_server();
    let by_name = server.url.replace("127.0.0.1", "localhost");
    assert_eq!(
        &client.get(by_name).send().unwrap().bytes().unwrap()[..],
        b"ok"
    );
}

#[test]
fn an_unanswered_dial_honors_the_connect_timeout() {
    // A listener whose backlog is full leaves further dials unanswered.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let mut queued = Vec::new();
    while let Ok(stream) = TcpStream::connect_timeout(&address, Duration::from_millis(100)) {
        queued.push(stream);
        if queued.len() > 8192 {
            return; // This system does not limit the backlog.
        }
    }
    let started = Instant::now();
    let error = Client::new()
        .unwrap()
        .get(format!("http://{address}/"))
        .timeout(Timeout {
            connect: Some(Duration::from_millis(200)),
            read: None,
            total: None,
        })
        .send()
        .err()
        .unwrap();
    assert_eq!(error.kind(), ErrorKind::ConnectTimeout);
    let elapsed = started.elapsed();
    assert!(elapsed >= Duration::from_millis(200), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
}

#[test]
fn dropping_an_unread_body_does_not_poison_the_next_exchange() {
    let server = serve(|_, stream| {
        while read_request(stream)?.is_some() {
            answer(stream, &vec![b'x'; 512 * 1024])?;
        }
        Ok(())
    });
    let client = Client::new().unwrap();
    for _ in 0..5 {
        let mut body = client.get(&server.url).send().unwrap().into_body();
        body.read_exact(&mut [0_u8; 10]).unwrap();
        drop(body);
        let whole = client.get(&server.url).send().unwrap().bytes().unwrap();
        assert_eq!(whole.len(), 512 * 1024);
    }
}

#[test]
fn a_call_from_inside_a_runtime_still_works() {
    let server = echo_server();
    let client = Client::new().unwrap();
    client.get(&server.url).send().unwrap().bytes().unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .build()
        .unwrap();
    let (inside, url) = (client.clone(), server.url.clone());
    let body = runtime
        .block_on(runtime.spawn(async move { inside.get(url).send().unwrap().bytes().unwrap() }))
        .unwrap();
    assert_eq!(&body[..], b"ok");
    assert_eq!(
        &client.get(&server.url).send().unwrap().bytes().unwrap()[..],
        b"ok"
    );
    assert_eq!(server.connections(), 1);
}
