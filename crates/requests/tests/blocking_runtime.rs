//! Runtime contracts of the blocking API: which thread drives a request must
//! never be observable through a hang, a crash or a lost timeout.
#![cfg(feature = "blocking")]

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc;
use std::task::Poll;
use std::thread;
use std::time::{Duration, Instant};

use requests_native::Timeout;
use requests_native::blocking::{BlockingRuntimeDriver, Client};

const HANG: Duration = Duration::from_secs(10);

fn read_head(stream: &mut TcpStream) -> bool {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return false,
        }
    }
    true
}

/// Serve every connection on its own thread with `respond`.
fn serve(respond: impl Fn(&mut TcpStream) + Clone + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let respond = respond.clone();
            thread::spawn(move || {
                let mut stream = stream;
                while read_head(&mut stream) {
                    respond(&mut stream);
                }
            });
        }
    });
    url
}

fn ok(stream: &mut TcpStream) {
    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
}

/// Run `work` on its own thread and fail instead of hanging the suite.
fn within<T: Send + 'static>(what: &str, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = sender.send(work());
    });
    match receiver.recv_timeout(HANG) {
        Ok(value) => value,
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("{what} hung"),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            std::panic::resume_unwind(worker.join().unwrap_err())
        }
    }
}

#[test]
fn an_untrusted_content_length_does_not_choose_the_allocation() {
    let url = serve(|stream| {
        // The largest shape hyper accepts is far beyond any allocation.
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4611686018427387904\r\n\r\nshort");
        let _ = stream.shutdown(Shutdown::Both);
    });
    let result = within("a truncated oversized response", move || {
        Client::new().unwrap().get(url).send().unwrap().bytes()
    });
    assert!(result.is_err(), "a truncated body must be an error");
}

#[test]
fn blocking_calls_inside_submitted_work_do_not_deadlock_their_reactor() {
    let url = serve(ok);
    let bodies = within("a nested blocking call", move || {
        let driver = BlockingRuntimeDriver::process_local().unwrap();
        driver
            .submit(async move {
                // Fresh clients and submissions rotate over every reactor,
                // including the one this future occupies.
                (0..16)
                    .map(|_| {
                        let client = Client::new().unwrap();
                        client.get(&url).send().unwrap().bytes().unwrap()
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap()
            .wait()
            .unwrap()
    });
    assert!(bodies.iter().all(|body| body.as_ref() == b"ok"));
}

#[test]
fn a_total_timeout_follows_a_response_body_to_another_thread() {
    for first_thread_exits in [true, false] {
        let url = serve(|stream| {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nx");
            thread::sleep(HANG * 2);
        });
        let (elapsed, result) = within("a total timeout on another thread", move || {
            let (park, parked) = mpsc::channel::<()>();
            let (sender, receiver) = mpsc::channel();
            let first = thread::spawn(move || {
                let response = Client::new()
                    .unwrap()
                    .get(url)
                    .timeout(Timeout {
                        total: Some(Duration::from_millis(700)),
                        ..Timeout::default()
                    })
                    .send()
                    .unwrap();
                let mut body = response.into_body();
                let mut byte = [0_u8; 1];
                assert_eq!(body.read(&mut byte).unwrap(), 1);
                sender.send(body).unwrap();
                let _ = parked.recv();
            });
            let mut body = receiver.recv().unwrap();
            if first_thread_exits {
                drop(park);
                first.join().unwrap();
            }
            let started = Instant::now();
            let result = body.read(&mut [0_u8; 1]);
            (started.elapsed(), result)
        });
        assert!(result.is_err(), "the total timeout must fire");
        assert!(elapsed < Duration::from_secs(5), "took {elapsed:?}");
    }
}

#[test]
fn a_pooled_connection_outlives_the_thread_that_opened_it() {
    let url = serve(ok);
    let client = Client::new().unwrap();
    for _ in 0..4 {
        let (client, url) = (client.clone(), url.clone());
        let body = within("a request on a pooled connection", move || {
            client.get(url).send().unwrap().bytes().unwrap()
        });
        assert_eq!(body.as_ref(), b"ok");
    }
}

#[test]
fn an_abandoned_establishment_closes_its_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}/", listener.local_addr().unwrap());
    let owner = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let client = requests_native::Client::builder()
        .task_owner(owner.handle().clone())
        .build()
        .unwrap();
    let caller = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    // The peer accepts and then never answers the TLS handshake.
    let accepted = thread::spawn(move || listener.accept().unwrap().0);
    caller.block_on(async {
        let sending = tokio::spawn(client.get(url).send());
        while !accepted.is_finished() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        sending.abort();
        assert!(sending.await.is_err_and(|error| error.is_cancelled()));
    });
    let mut peer = accepted.join().unwrap();
    peer.set_read_timeout(Some(HANG)).unwrap();
    // The client hello may arrive first; the close must follow it.
    let mut received = Vec::new();
    peer.read_to_end(&mut received)
        .expect("the abandoned connection must be closed");
}

#[test]
fn polling_once_finishes_ready_work_and_leaves_pending_work_submittable() {
    let driver = BlockingRuntimeDriver::process_local().unwrap();
    let mut ready = Box::pin(async { 7 });
    assert_eq!(driver.poll_once(ready.as_mut()), Poll::Ready(7));

    // The timer registers with the reactor during the first poll. The task
    // must still be woken after it moves to the runtime.
    let mut pending = Box::pin(async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        8
    });
    assert_eq!(driver.poll_once(pending.as_mut()), Poll::Pending);
    assert_eq!(driver.submit(pending).unwrap().wait().unwrap(), 8);
}
