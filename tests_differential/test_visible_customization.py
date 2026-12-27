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
