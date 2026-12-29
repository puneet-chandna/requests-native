"""A server may answer before it has read the whole upload.

Requests sends all of it, delivers the answer even if the server hangs up, and
only then reuses the connection. The cases compare with upstream.
"""

from __future__ import annotations

from tests_differential.runner import run_oracle_case, run_rewrite_case

_PRELUDE = r"""
import io
import socket
import threading
import time

import requests

SIZE = 8_000_000

def read_head(connection):
    data = b""
    while b"\r\n\r\n" not in data:
        received = connection.recv(65536)
        if not received:
            raise EOFError
        data += received
    return data.split(b"\r\n\r\n", 1)

def serve(handler):
    listener = socket.create_server(("127.0.0.1", 0))
    def run(connection, number):
        connection.settimeout(20)
        with connection:
            try:
                handler(connection, number)
            except (EOFError, OSError):
                pass
    def accept():
        number = 0
        while True:
            connection, _ = listener.accept()
            number += 1
            threading.Thread(target=run, args=(connection, number), daemon=True).start()
    threading.Thread(target=accept, daemon=True).start()
    return "http://127.0.0.1:%d/" % listener.getsockname()[1]

session = requests.Session()
session.trust_env = False
"""


def _assert_matches_upstream(source: str) -> None:
    oracle = run_oracle_case({"source": _PRELUDE + source})
    rewrite = run_rewrite_case({"source": _PRELUDE + source})

    assert oracle.observations["exception"] is None, oracle.observations
    for part in ("exception", "result", "side_effects"):
        assert rewrite.observations[part] == oracle.observations[part]


def test_an_answer_survives_a_server_that_hangs_up():
    _assert_matches_upstream(
        r"""
def handler(connection, number):
    read_head(connection)
    connection.sendall(
        b"HTTP/1.1 413 Too Large\r\nConnection: close\r\nContent-Length: 3\r\n\r\nbig"
    )

url = serve(handler)
result = []
for _ in range(10):
    response = session.post(url, data=b"x" * SIZE, timeout=20)
    result.append([response.status_code, response.text])
side_effects = []
"""
    )


def test_an_answered_upload_is_sent_whole_before_the_connection_is_reused():
    _assert_matches_upstream(
        r"""
requests_seen = []

def handler(connection, number):
    while True:
        head, body = read_head(connection)
        method = head.split()[0].decode()
        if method == "GET":
            requests_seen.append([method, len(body)])
            connection.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            continue
        connection.sendall(b"HTTP/1.1 401 No\r\nContent-Length: 3\r\n\r\nwho")
        time.sleep(0.1)
        length = len(body)
        while length < SIZE:
            received = connection.recv(min(65536, SIZE - length))
            if not received or received.strip(b"x"):
                raise EOFError
            length += len(received)
        requests_seen.append([method, length])

url = serve(handler)
result = []
for body in (b"x" * SIZE, io.BytesIO(b"x" * SIZE)):
    result.append(session.post(url, data=body, timeout=20).text)
    result.append(session.get(url, headers={"Authorization": "secret"}, timeout=20).text)
side_effects = requests_seen
"""
    )


def test_the_read_timeout_starts_after_a_slow_upload():
    _assert_matches_upstream(
        r"""
def handler(connection, number):
    head, body = read_head(connection)
    length = len(body)
    started = time.monotonic()
    while length < SIZE:
        if time.monotonic() - started < 1.5:
            time.sleep(0.05)
        length += len(connection.recv(65536))
    connection.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")

result = session.post(serve(handler), data=b"x" * SIZE, timeout=(20, 1)).text
side_effects = []
"""
    )


def test_an_unbounded_raw_read_reports_a_truncated_body():
    _assert_matches_upstream(
        r"""
def handler(connection, number):
    read_head(connection)
    connection.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc")
    time.sleep(0.1)
    connection.sendall(b"de")

url = serve(handler)
result = []
for amount in ((), (3,)):
    response = session.get(url, stream=True, timeout=20)
    outcome = []
    for _ in range(3):
        try:
            outcome.append(response.raw.read(*amount).decode())
        except Exception as error:
            outcome.append(type(error).__name__)
    result.append(outcome)
side_effects = []
"""
    )


def test_threads_sharing_a_new_session_all_use_the_native_transport():
    rewrite = run_rewrite_case(
        {
            "source": _PRELUDE
            + r"""
def handler(connection, number):
    while True:
        read_head(connection)
        connection.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")

url = serve(handler)
kinds = set()
for _ in range(40):
    session = requests.Session()
    session.trust_env = False
    barrier = threading.Barrier(8)
    def send():
        barrier.wait()
        response = session.get(url, stream=True, timeout=20)
        kinds.add(type(response.raw).__name__)
        response.content
    threads = [threading.Thread(target=send) for _ in range(8)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
result = " ".join(sorted(kinds))
side_effects = []
"""
        }
    )

    assert rewrite.observations["exception"] is None, rewrite.observations
    assert rewrite.observations["result"]["repr"] == "'NativeAdapterRaw'"
