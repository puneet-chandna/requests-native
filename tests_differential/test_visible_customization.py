"""Customizing the visible urllib3 objects must take effect by default.

The native path replaces urllib3's transport, so a caller's change to a pool
manager, pool class or retry object has to select the Python transport. Every
case here runs in the default admission mode and compares with upstream.
"""

from __future__ import annotations

import pytest
from tests_differential.runner import run_oracle_case, run_rewrite_case

_PRELUDE = r"""
import os
import socket
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import urllib3
from urllib3.util.retry import Retry

import requests

peers = []
calls = []

class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        peers.append(self.client_address[0])
        self.send_response(503 if self.path == "/busy" else 200)
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"ok")
    def log_message(self, *args):
        pass

server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
server.daemon_threads = True
threading.Thread(target=server.serve_forever, daemon=True).start()
base = "http://127.0.0.1:%d" % server.server_port
session = requests.Session()
session.trust_env = False
adapter = session.get_adapter(base)
path = "/"

def record(name, function):
    def wrapper(*args, **kwargs):
        calls.append(name)
        return function(*args, **kwargs)
    return wrapper

if WARM:
    session.get(base + "/")
"""

_EPILOGUE = r"""
del peers[:]
del calls[:]
try:
    outcome = session.get(base + path, timeout=5).status_code
except requests.RequestException as error:
    outcome = type(error).__name__
server.shutdown()
server.server_close()
side_effects = []
result = {"outcome": outcome, "peers": sorted(set(peers)), "calls": sorted(set(calls))}
"""

_CUSTOMIZATIONS = {
    "manager_source_address": """
adapter.poolmanager.connection_pool_kw["source_address"] = ("127.0.0.77", 0)
adapter.poolmanager.clear()
""",
    "manager_routing": """
class Pool(urllib3.HTTPConnectionPool):
    urlopen = record("urlopen", urllib3.HTTPConnectionPool.urlopen)
adapter.poolmanager.pool_classes_by_scheme = dict(
    adapter.poolmanager.pool_classes_by_scheme, http=Pool
)
adapter.poolmanager.clear()
""",
    "pool_method": """
urllib3.HTTPConnectionPool.urlopen = record(
    "urlopen", urllib3.HTTPConnectionPool.urlopen
)
""",
    "manager_lookup_method": """
urllib3.PoolManager.connection_from_pool_key = record(
    "connection_from_pool_key", urllib3.PoolManager.connection_from_pool_key
)
""",
    "manager_lookup_instance": """
adapter.poolmanager.connection_from_context = record(
    "connection_from_context", adapter.poolmanager.connection_from_context
)
""",
    "pool_connection_class": """
class Connection(urllib3.connection.HTTPConnection):
    connect = record("connect", urllib3.connection.HTTPConnection.connect)
urllib3.HTTPConnectionPool.ConnectionCls = Connection
adapter.poolmanager.clear()
""",
    "retry_method": """
adapter.max_retries = Retry(1, status_forcelist=[503], backoff_factor=0)
Retry.increment = record("increment", Retry.increment)
path = "/busy"
""",
    "retry_instance": """
adapter.max_retries = Retry(1, status_forcelist=[503], backoff_factor=0)
adapter.max_retries.is_retry = record("is_retry", adapter.max_retries.is_retry)
path = "/busy"
""",
    "retry_module": """
urllib3.util.retry.MaxRetryError = type(
    "PatchedMaxRetryError", (urllib3.exceptions.MaxRetryError,), {}
)
adapter.max_retries = Retry(1, status_forcelist=[503], backoff_factor=0)
path = "/busy"
""",
    "environment_proxy": """
os.environ["REQUESTS_PLACEHOLDER"] = "1"
session.trust_env = True
session.get(base + "/")
# The environment keeps its size, so only its contents reveal the change.
del os.environ["REQUESTS_PLACEHOLDER"]
os.environ["http_proxy"] = "http://127.0.0.1:9"
""",
}


@pytest.mark.parametrize("warm", [False, True])
@pytest.mark.parametrize("name", _CUSTOMIZATIONS)
def test_visible_customization_takes_effect_by_default(monkeypatch, name, warm):
    monkeypatch.delenv("REQUESTS_NATIVE_STRICT_ADMISSION", raising=False)
    source = f"WARM = {warm}\n" + _PRELUDE + _CUSTOMIZATIONS[name] + _EPILOGUE

    oracle = run_oracle_case({"source": source})
    rewrite = run_rewrite_case({"source": source})

    assert oracle.observations["exception"] is None, oracle.observations
    assert rewrite.observations["exception"] is None, rewrite.observations
    assert rewrite.observations["result"] == oracle.observations["result"]


_POOL_LOOKUPS = r"""
servers = []
for _ in range(3):
    extra = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    extra.daemon_threads = True
    threading.Thread(target=extra.serve_forever, daemon=True).start()
    servers.append(extra)
urls = ["http://127.0.0.1:%d/" % extra.server_port for extra in servers]
names = {extra.server_port: index for index, extra in enumerate(servers)}
adapter = requests.adapters.HTTPAdapter(pool_connections=2)
session.mount("http://", adapter)
pools = adapter.poolmanager.pools
seen = []

def visit(label, url):
    session.get(url).content
    # keys() returns an unordered set; the container holds the eviction order.
    keys = list(pools._container)
    order = [names[key.key_port] for key in keys]
    seen.append([label, order, id(pools._container[keys[-1]])])

for index in (0, 0, 0, 1, 1, 0, 0, 2, 2, 1, 1, 0, 0):
    visit("visit", urls[index])
visit("path", urls[0] + "other/path?query=http://127.0.0.1/#fragment")
visit("credentials", urls[0].replace("//", "//user:pass@"))
visit("plain", urls[0])
pools.clear()
visit("cleared", urls[0])
visit("again", urls[0])
adapter.close()
visit("closed", urls[0])
visit("reopened", urls[0])
for extra in servers:
    extra.shutdown()
    extra.server_close()
server.shutdown()
server.server_close()
side_effects = []
# Pool objects differ between processes, so compare when the newest one changes.
result = {
    "orders": [entry[:2] for entry in seen],
    "same_pool": [left[2] == right[2] for left, right in zip(seen, seen[1:])],
}
"""


def test_visible_pools_keep_the_upstream_order_and_identity():
    source = "WARM = False\n" + _PRELUDE + _POOL_LOOKUPS

    oracle = run_oracle_case({"source": source})
    rewrite = run_rewrite_case({"source": source})

    assert oracle.observations["exception"] is None, oracle.observations
    assert rewrite.observations["exception"] is None, rewrite.observations
    assert rewrite.observations["result"] == oracle.observations["result"]


_LOOKUP_DEPENDENCIES = r"""
import urllib3.poolmanager as module

for _ in range(3):
    session.get(base + "/").content
assert type(session.get(base + "/").raw).__name__ == "NativeAdapterRaw"
module.parse_url = record("parse_url", module.parse_url)
session.get(base + "/").content
parsed = list(calls)

del calls[:]
for _ in range(3):
    session.get(base + "/").content
settled = list(calls)
module.port_by_scheme = dict(module.port_by_scheme)
del calls[:]
session.get(base + "/").content
server.shutdown()
server.server_close()
side_effects = []
result = {"parsed": parsed, "settled": settled, "ports": calls}
"""


def test_replaced_lookup_helpers_are_not_answered_from_an_earlier_lookup():
    source = "WARM = True\n" + _PRELUDE + _LOOKUP_DEPENDENCIES

    rewrite = run_rewrite_case({"source": source})

    assert rewrite.observations["exception"] is None, rewrite.observations
    assert rewrite.observations["result"]["repr"] == repr(
        {"parsed": ["parse_url"], "settled": [], "ports": ["parse_url"]}
    )


_EMPTY_SETTINGS = {
    "unchanged": "",
    "removed_header": """
session.headers["Accept"] = None
session.headers["X-Kept"] = "1"
""",
    "ordered_case": """
session.headers["ACCEPT"] = "text/plain"
session.headers.update({"x-b": "2", "X-A": "1"})
""",
    "session_params": 'session.params = {"a": "1", "b": None}',
    "session_params_odict": 'session.params = OrderedDict([("b", "2"), ("a", "1")])',
    "session_params_list": 'session.params = [("a", "1")]',
    "session_headers_dict": 'session.headers = {"X-Plain": "1", "x-none": None}',
    "patched_to_key_val_list": """
original = requests.sessions.to_key_val_list
def to_key_val_list(value):
    calls.append(["to_key_val_list", type(value).__name__])
    return original(value)
requests.sessions.to_key_val_list = to_key_val_list
""",
    "patched_urlencode": """
original = requests.models.urlencode
def urlencode(*args, **kwargs):
    calls.append("urlencode")
    return "patched=1"
requests.models.urlencode = urlencode
""",
    "patched_header_dict": """
original = CaseInsensitiveDict.__setitem__
def setitem(self, key, value):
    calls.append(key)
    original(self, key.upper(), value)
CaseInsensitiveDict.__setitem__ = setitem
""",
    "patched_header_items": """
original = CaseInsensitiveDict.__iter__
def iterate(self):
    calls.append("iter")
    return iter([key for key in original(self) if key != "Accept"])
CaseInsensitiveDict.__iter__ = iterate
""",
    "patched_jar_update": """
original = RequestsCookieJar.update
def update(self, other):
    calls.append("update")
    return original(self, other)
RequestsCookieJar.update = update
""",
    "patched_jar_header": """
def add_cookie_header(self, request):
    calls.append("add_cookie_header")
    request.add_unredirected_header("Cookie", "patched=1")
RequestsCookieJar.add_cookie_header = add_cookie_header
""",
    "jar_instance_header": """
session.cookies.add_cookie_header = lambda request: calls.append("session jar")
""",
    "jar_subclass": """
class Jar(RequestsCookieJar):
    def __iter__(self):
        calls.append("iter")
        return super().__iter__()
session.cookies = Jar()
""",
    "standard_jar": "session.cookies = http.cookiejar.CookieJar()",
    "jar_with_cookie": 'session.cookies.set("a", "1", domain="example.com")',
    "cleared_jar": """
session.cookies.set("a", "1", domain="example.com")
session.cookies.clear("example.com", "/", "a")
""",
    "cookie_policy": """
class Policy(http.cookiejar.DefaultCookiePolicy):
    def return_ok(self, cookie, request):
        calls.append("return_ok")
        return super().return_ok(cookie, request)
session.cookies.set_policy(Policy())
""",
}


@pytest.mark.parametrize("name", _EMPTY_SETTINGS)
def test_requests_without_settings_of_their_own_prepare_like_upstream(name):
    source = (
        """
import http.cookiejar
from collections import OrderedDict

import requests
from requests.cookies import RequestsCookieJar
from requests.structures import CaseInsensitiveDict

calls = []
session = requests.Session()
session.trust_env = False
"""
        + _EMPTY_SETTINGS[name]
        + """
def describe(request):
    try:
        prepared = session.prepare_request(request)
    except Exception as error:
        return [type(error).__name__, str(error)]
    jar = prepared._cookies
    return {
        "url": prepared.url,
        "headers": [[key, repr(value)] for key, value in prepared.headers._store.values()],
        "header_type": type(prepared.headers).__name__,
        "jar": [type(jar).__name__, sorted(cookie.name for cookie in jar)],
        "jar_asked": hasattr(jar, "_now") and hasattr(jar._policy, "_now"),
        "session_jar_is_kept": jar is not session.cookies,
    }

result = [
    describe(requests.Request("GET", "http://example.com/path")),
    describe(requests.Request("GET", "http://example.com/path", params={}, headers={})),
    describe(requests.Request("GET", "http://example.com/path?q=1", cookies={})),
    describe(requests.Request("POST", "http://example.com/path", data={"a": "1"})),
    describe(
        requests.Request(
            "GET", "http://example.com/", params={"p": "1"}, headers={"accept": None}
        )
    ),
    [[key, repr(value)] for key, value in session.headers.items()],
]
side_effects = list(calls)
"""
    )

    oracle = run_oracle_case({"source": source})
    rewrite = run_rewrite_case({"source": source})

    assert oracle.observations["exception"] is None, oracle.observations
    for part in ("exception", "result", "side_effects"):
        assert rewrite.observations[part] == oracle.observations[part]


_WHOLE_BODIES = {
    "declared": "",
    "partial_first": """
def prepare(response):
    response.raw.read(5)
""",
    "decoding_partial_first": """
def prepare(response):
    response.raw.read(5, decode_content=True)
""",
    "iterated_first": """
def prepare(response):
    next(response.iter_content(3))
""",
    "raw_read_replaced": """
def prepare(response):
    original = response.raw.read
    def read(*args, **kwargs):
        chunk = original(*args, **kwargs)
        calls.append(["read", len(chunk)])
        return chunk
    response.raw.read = read
""",
    "raw_stream_replaced": """
def prepare(response):
    original = response.raw.stream
    def stream(*args, **kwargs):
        for chunk in original(*args, **kwargs):
            calls.append(["stream", len(chunk)])
            yield chunk
    response.raw.stream = stream
""",
    "iter_content_on_instance": """
def prepare(response):
    original = response.iter_content
    def iter_content(chunk_size):
        calls.append([type(chunk_size).__name__, chunk_size])
        for chunk in original(chunk_size):
            calls.append(["chunk", len(chunk)])
            yield chunk
    response.iter_content = iter_content
""",
    "iter_content_on_class": """
original_iter_content = requests.Response.iter_content
def iter_content(self, chunk_size=1, decode_unicode=False):
    for chunk in original_iter_content(self, chunk_size, decode_unicode):
        calls.append(["chunk", len(chunk)])
        yield chunk
requests.Response.iter_content = iter_content
""",
    "chunk_size_changed": "requests.models.CONTENT_CHUNK_SIZE = 7000",
    "chunk_size_invalid": 'requests.models.CONTENT_CHUNK_SIZE = "large"',
}


@pytest.mark.parametrize("name", _WHOLE_BODIES)
def test_whole_bodies_match_upstream(name):
    chunked_differs = name.endswith("_first") or name == "raw_read_replaced"
    source = (
        f"SKIPPED = {['/chunked'] if chunked_differs else []}"
        r"""
import gzip
import hashlib
import socket
import threading

import requests

body = bytes(index % 251 for index in range(300_000))
packed = gzip.compress(body)
length = b"Content-Length: %d\r\n"
replies = {
    "/small": length % 9 + b"\r\n" + body[:9],
    "/edge": length % 10240 + b"\r\n" + body[:10240],
    "/large": length % len(body) + b"\r\n" + body,
    "/huge": length % (len(body) * 15) + b"\r\n" + body * 15,
    "/packed": b"Content-Encoding: gzip\r\n" + length % len(packed) + b"\r\n" + packed,
    "/chunked": b"Transfer-Encoding: chunked\r\n\r\n%x\r\n" % len(body)
    + body
    + b"\r\n0\r\n\r\n",
    "/until-close": b"Connection: close\r\n\r\n" + body,
    "/short": length % len(body) + b"\r\n" + body[:100_000],
    "/stalled": length % len(body) + b"\r\n" + body[:100_000],
}
calls = []
stalled = threading.Event()

def serve(connection):
    with connection:
        received = b""
        while True:
            while b"\r\n\r\n" not in received:
                data = connection.recv(65536)
                if not data:
                    return
                received += data
            head, received = received.split(b"\r\n\r\n", 1)
            path = head.split()[1].decode()
            connection.sendall(b"HTTP/1.1 200 OK\r\n" + replies[path])
            if path == "/stalled":
                stalled.wait(10)
            if path in ("/short", "/stalled", "/until-close"):
                return

def accept():
    while True:
        try:
            connection, _ = server.accept()
        except OSError:
            return
        threading.Thread(target=serve, args=(connection,), daemon=True).start()

server = socket.create_server(("127.0.0.1", 0))
threading.Thread(target=accept, daemon=True).start()
base = "http://127.0.0.1:%d" % server.getsockname()[1]

def prepare(response):
    pass
"""
        + _WHOLE_BODIES[name]
        + r"""
def describe(session, path):
    del calls[:]
    response = session.get(base + path, stream=True, timeout=(5, 0.5))
    prepare(response)
    try:
        content = response.content
    except Exception as error:
        chain = []
        while isinstance(error, BaseException):
            chain.append(type(error).__name__)
            error = error.args[0] if error.args else None
        return [path, chain, response._content, response._content_consumed]
    # The native transport ends a replaced read loop with one more empty read.
    seen = [call for call in calls if call[1]]
    return [
        path,
        [type(content).__name__, len(content), hashlib.sha256(content).hexdigest()],
        content is response.content,
        response._content_consumed,
        response.raw.read(4),
        seen,
    ]

with requests.Session() as session:
    session.trust_env = False
    # urllib3 reads chunked bodies without raw.read, and not after a partial read.
    result = [describe(session, path) for path in replies if path not in SKIPPED]
stalled.set()
server.close()
side_effects = []
"""
    )

    oracle = run_oracle_case({"source": source})
    rewrite = run_rewrite_case({"source": source})

    assert oracle.observations["exception"] is None, oracle.observations
    assert rewrite.observations["exception"] is None, rewrite.observations
    assert rewrite.observations["result"] == oracle.observations["result"]


def test_only_joined_chunks_are_read_whole():
    source = (
        "WARM = False\n"
        + _PRELUDE.replace('"2"', '"50000"').replace('b"ok"', 'b"k" * 50000')
        + r"""
joined = requests.models._JOINED_CONTENT_CHUNK_SIZE

def sizes(chunk_size, replaced=None):
    raw = session.get(base + "/", stream=True).raw
    if replaced:
        setattr(raw, replaced, getattr(raw, replaced))
    return [len(chunk) for chunk in raw.stream(chunk_size, decode_content=True)]

result = [
    type(session.get(base + "/").raw).__name__,
    sizes(joined),
    sizes(int(joined)),
    sizes(joined, "read"),
    sizes(joined, "stream"),
]
side_effects = []
server.shutdown()
server.server_close()
"""
    )

    rewrite = run_rewrite_case({"source": source})

    assert rewrite.observations["exception"] is None, rewrite.observations
    pieces = [10240] * 4 + [9040]
    assert rewrite.observations["result"]["repr"] == repr(
        ["NativeAdapterRaw", [50000], pieces, pieces, pieces]
    )


def test_decoders_without_a_bounded_read_decode_the_whole_body():
    source = r"""
import gzip
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import urllib3.response

import requests

packed = gzip.compress(bytes(index % 251 for index in range(300_000)), mtime=0)

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Encoding", "gzip")
        self.send_header("Content-Length", str(len(packed)))
        self.end_headers()
        self.wfile.write(packed)
    def log_message(self, *args):
        pass

server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
threading.Thread(target=server.serve_forever, daemon=True).start()
session = requests.Session()
session.trust_env = False
# Decoders of urllib3 1.26 have no such attribute.
for name in ("GzipDecoder", "ContentDecoder"):
    decoder = getattr(urllib3.response, name)
    if "has_unconsumed_tail" in vars(decoder):
        del decoder.has_unconsumed_tail
raw = session.get("http://127.0.0.1:%d/" % server.server_port, stream=True).raw
body = raw.read(decode_content=True)
result = [type(raw).__name__, len(body), body == gzip.decompress(packed), raw.read()]
side_effects = []
server.shutdown()
server.server_close()
"""

    rewrite = run_rewrite_case({"source": source})

    assert rewrite.observations["exception"] is None, rewrite.observations
    assert rewrite.observations["result"]["repr"] == repr(
        ["NativeAdapterRaw", 300_000, True, b""]
    )
