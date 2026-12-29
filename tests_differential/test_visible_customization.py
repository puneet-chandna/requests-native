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
