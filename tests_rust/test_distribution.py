from __future__ import annotations

import argparse
import base64
import copy
import csv
import email.parser
import functools
import hashlib
import importlib
import inspect
import io
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import unittest
import venv
import warnings
import xml.etree.ElementTree as ET
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
if os.fspath(ROOT) not in sys.path:
    sys.path.insert(0, os.fspath(ROOT))
DIST = Path(os.environ.get("REQUESTS_DISTRIBUTION_DIR", ROOT / "dist")).resolve()
PYTHONS = [
    "3.10",
    "3.11",
    "3.12",
    "3.13",
    "3.14",
    "3.14t",
    "3.15-dev",
    "pypy-3.11",
]
SYSTEMS = ["ubuntu-22.04", "macos-latest", "windows-latest"]
FROZEN_ORACLE_COMMIT = "69f84847045bef7a849cc994a26fe7ba8a169e95"
PYTHON_DISTRIBUTION = "requests-native"
PYTHON_DISTRIBUTION_VERSION = "1.1.0"
ARTIFACT_STEM = f"requests_native-{PYTHON_DISTRIBUTION_VERSION}"
COMPATIBILITY_VERSION = "2.34.2"
BACKEND_NAME = "requests-native"
CORE_CARGO_PACKAGE = "requests-native"
BINDING_CARGO_PACKAGE = "requests-native-python"
VALIDATOR_SOURCE_COMMIT = os.environ.get("REQUESTS_VALIDATOR_SOURCE_COMMIT", "HEAD")
EXPECTED_WHEEL_KEYS = {
    (python, system)
    for python in PYTHONS
    for system in SYSTEMS
    if (python, system) != ("pypy-3.11", "windows-latest")
}
EXPECTED_FREE_THREADED_EVIDENCE = {
    f"free-threaded-evidence-{system}.json" for system in SYSTEMS
}
WINDOWS_ISSUE1_URL = "https://github.com/puneet-chandna/requests-native/issues/1"
WINDOWS_ISSUE1_NODES = {
    "tests/test_requests.py::TestRequests::test_pyopenssl_redirect",
    "tests/test_requests.py::TestRequests::test_auth_is_stripped_on_http_downgrade",
}
WINDOWS_ISSUE1_SIGNATURES = {
    "ssl-10053-server-handshake-timeout",
    "remote-disconnected-server-requestline-timeout",
}
WINDOWS_JUNIT = "windows-upstream.xml"
WINDOWS_REPORT = "windows-validation.json"
EXPECTED_CLASSIFIERS = [
    "Development Status :: 5 - Production/Stable",
    "Environment :: Web Environment",
    "Intended Audience :: Developers",
    "Natural Language :: English",
    "Operating System :: OS Independent",
    "Programming Language :: Python",
    "Programming Language :: Python :: 3",
    "Programming Language :: Python :: 3.10",
    "Programming Language :: Python :: 3.11",
    "Programming Language :: Python :: 3.12",
    "Programming Language :: Python :: 3.13",
    "Programming Language :: Python :: 3.14",
    "Programming Language :: Python :: 3.15",
    "Programming Language :: Python :: 3 :: Only",
    "Programming Language :: Python :: Implementation :: CPython",
    "Programming Language :: Python :: Implementation :: PyPy",
    "Programming Language :: Python :: Free Threading :: 2 - Beta",
    "Topic :: Internet :: WWW/HTTP",
    "Topic :: Software Development :: Libraries",
]
EXPECTED_URLS = {
    "Documentation": "https://github.com/puneet-chandna/requests-native/tree/main/docs",
    "Homepage": "https://github.com/puneet-chandna/requests-native",
    "Issues": "https://github.com/puneet-chandna/requests-native/issues",
    "Source": "https://github.com/puneet-chandna/requests-native",
    "Upstream": "https://github.com/psf/requests",
}
EXPECTED_DEPENDENCIES = [
    "charset_normalizer>=2,<4",
    "idna>=2.5,<4",
    "urllib3>=2.8,<3",
    "certifi>=2023.5.7",
]
EXPECTED_EXTRAS = {
    "security": [],
    "socks": ["PySocks>=1.5.6, !=1.5.7"],
    "use_chardet_on_py3": ["chardet>=3.0.2,<8"],
}
LEGAL_FILES = (
    "LICENSE",
    "NOTICE",
    "AUTHORS.rst",
    "RUST_RUNTIME_NOTICES.html",
)
MODIFICATION_MARKER = "Requests Native modification notice:"
MODIFIED_UPSTREAM_PATHS = (
    ".github/AI_POLICY.md",
    ".github/CODEOWNERS",
    ".github/CODE_OF_CONDUCT.md",
    ".github/CONTRIBUTING.md",
    ".github/ISSUE_TEMPLATE/Bug_report.md",
    ".github/ISSUE_TEMPLATE/Custom.md",
    ".github/ISSUE_TEMPLATE/Feature_request.md",
    ".github/SECURITY.md",
    ".github/dependabot.yml",
    ".github/workflows/codeql-analysis.yml",
    ".github/workflows/lint.yml",
    ".github/workflows/publish.yml",
    ".github/workflows/run-tests.yml",
    ".github/workflows/typecheck.yml",
    ".github/workflows/zizmor.yml",
    ".gitignore",
    ".pre-commit-config.yaml",
    "AUTHORS.rst",
    "Makefile",
    "NOTICE",
    "README.md",
    "docs/_templates/sidebar.html",
    "docs/community/faq.rst",
    "docs/community/out-there.rst",
    "docs/community/recommended.rst",
    "docs/community/release-process.rst",
    "docs/community/support.rst",
    "docs/community/updates.rst",
    "docs/community/vulnerabilities.rst",
    "docs/conf.py",
    "docs/dev/contributing.rst",
    "docs/index.rst",
    "docs/user/install.rst",
    "pyproject.toml",
    "src/requests/__init__.py",
    "src/requests/adapters.py",
    "src/requests/models.py",
    "src/requests/sessions.py",
    "tests/conftest.py",
    "tests/test_testserver.py",
    "tests/testserver/server.py",
)
EXPECTED_PYTHON_MEMBERS = {
    "src/requests/__init__.py",
    "src/requests/__version__.py",
    "src/requests/_internal_utils.py",
    "src/requests/_requests_rust.pyi",
    "src/requests/_rust_public.py",
    "src/requests/_types.py",
    "src/requests/adapters.py",
    "src/requests/api.py",
    "src/requests/auth.py",
    "src/requests/certs.py",
    "src/requests/compat.py",
    "src/requests/cookies.py",
    "src/requests/exceptions.py",
    "src/requests/help.py",
    "src/requests/hooks.py",
    "src/requests/models.py",
    "src/requests/packages.py",
    "src/requests/py.typed",
    "src/requests/sessions.py",
    "src/requests/status_codes.py",
    "src/requests/structures.py",
    "src/requests/utils.py",
}
EXPECTED_REQUESTS_RUST_SOURCES = {
    "crates/requests/src/adapters.rs",
    "crates/requests/src/auth.rs",
    "crates/requests/src/blocking.rs",
    "crates/requests/src/body.rs",
    "crates/requests/src/client.rs",
    "crates/requests/src/cookies.rs",
    "crates/requests/src/error.rs",
    "crates/requests/src/hooks.rs",
    "crates/requests/src/lib.rs",
    "crates/requests/src/models.rs",
    "crates/requests/src/response.rs",
    "crates/requests/src/retry.rs",
    "crates/requests/src/session_runtime.rs",
    "crates/requests/src/structures.rs",
    "crates/requests/src/transport/connect.rs",
    "crates/requests/src/transport/establishment_tests.rs",
    "crates/requests/src/transport/pool_tests.rs",
    "crates/requests/src/transport/timeout_tests.rs",
    "crates/requests/src/transport/decode.rs",
    "crates/requests/src/transport/mod.rs",
    "crates/requests/src/transport/pool.rs",
    "crates/requests/src/transport/proxy.rs",
    "crates/requests/src/transport/tls.rs",
    "crates/requests/src/utils.rs",
}
EXPECTED_REQUESTS_PYTHON_SOURCES = {
    "crates/requests-python/src/adapters.rs",
    "crates/requests-python/src/auth.rs",
    "crates/requests-python/src/body.rs",
    "crates/requests-python/src/bridge.rs",
    "crates/requests-python/src/callbacks.rs",
    "crates/requests-python/src/cookies.rs",
    "crates/requests-python/src/errors.rs",
    "crates/requests-python/src/lib.rs",
    "crates/requests-python/src/models.rs",
    "crates/requests-python/src/response.rs",
    "crates/requests-python/src/runtime.rs",
    "crates/requests-python/src/sessions.rs",
    "crates/requests-python/src/structures.rs",
}
EXPECTED_SDIST_MEMBERS = (
    {
        "Cargo.lock",
        "Cargo.toml",
        "AUTHORS.rst",
        "HISTORY.md",
        "LICENSE",
        "NOTICE",
        "PKG-INFO",
        "README.md",
        "RUST_RUNTIME_NOTICES.html",
        "pyproject.toml",
        "rust-toolchain.toml",
        "scripts/build_release_wheel.py",
        "scripts/generate_release_sbom.py",
        "crates/requests/Cargo.toml",
        "crates/requests/AUTHORS.rst",
        "crates/requests/LICENSE",
        "crates/requests/NOTICE",
        "crates/requests/README.md",
        "crates/requests/RUST_RUNTIME_NOTICES.html",
        "crates/requests/tests/fixtures/expired-ca.crt",
        "crates/requests/tests/fixtures/mtls-client/client-chain.pem",
        "crates/requests/tests/fixtures/mtls-client/client-combined.pem",
        "crates/requests/tests/fixtures/mtls-client/client.key",
        "crates/requests/tests/fixtures/mtls-client/client.pem",
        "crates/requests/tests/fixtures/server.key",
        "crates/requests/tests/fixtures/server.pem",
        "crates/requests/tests/fixtures/wrong-host.key",
        "crates/requests/tests/fixtures/wrong-host.pem",
        "crates/requests-python/Cargo.toml",
        "crates/requests-python/build.rs",
    }
    | EXPECTED_PYTHON_MEMBERS
    | EXPECTED_REQUESTS_RUST_SOURCES
    | EXPECTED_REQUESTS_PYTHON_SOURCES
)
INSTALLED_SMOKE = r"""
import importlib
import os
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from importlib import metadata
from pathlib import Path

import requests
import requests.adapters as adapters
import requests.compat as compat
import requests.help
import requests.packages
import requests.status_codes as status_codes
import urllib3
import idna

checkout = Path(os.environ["REQUESTS_CHECKOUT"]).resolve()
source = Path(requests.__file__).resolve()
if os.environ["REQUESTS_EDITABLE"] == "1":
    assert source.is_relative_to(checkout / "src"), source
else:
    assert not source.is_relative_to(checkout), source
assert requests.__version__ == "2.34.2"
assert requests._requests_rust.backend_name() == "requests-native"
extension_source = Path(requests._requests_rust.__file__).resolve()
if os.environ["REQUESTS_EDITABLE"] == "1":
    assert extension_source.is_relative_to(checkout / "src"), extension_source
else:
    assert not extension_source.is_relative_to(checkout), extension_source
distribution = metadata.distribution("requests-native")
assert distribution.version == "1.1.0"
assert distribution.version != requests.__version__
assert requests.__all__ == (
    "ConnectionError", "ConnectTimeout", "HTTPError", "JSONDecodeError",
    "PreparedRequest", "ReadTimeout", "Request", "RequestException", "Response",
    "Session", "Timeout", "TooManyRedirects", "URLRequired", "codes", "delete",
    "get", "head", "options", "packages", "patch", "post", "put", "request",
    "session", "utils",
)
assert requests.packages.idna is idna
assert requests.packages.chardet is compat.chardet
assert requests.utils is importlib.import_module("requests.utils")
assert requests.codes is status_codes.codes
assert requests.help.info()["requests"]["version"] == requests.__version__
distribution_paths = tuple(distribution.files or ())
distribution_files = {str(path).replace("\\", "/") for path in distribution_paths}
for legal_name in ("LICENSE", "NOTICE", "AUTHORS.rst", "RUST_RUNTIME_NOTICES.html"):
    matches = [
        path
        for path in distribution_paths
        if str(path).replace("\\", "/").endswith(f".dist-info/licenses/{legal_name}")
    ]
    assert len(matches) == 1, (legal_name, matches)
    assert Path(distribution.locate_file(matches[0])).read_bytes() == (checkout / legal_name).read_bytes()
if os.environ["REQUESTS_EDITABLE"] == "0":
    assert "requests/py.typed" in distribution_files
    assert "requests/__init__.py" in distribution_files
    package_init = distribution.locate_file("requests") / "__init__.py"
    assert package_init.is_file()
    assert package_init.resolve() == source
else:
    assert (checkout / "src/requests/py.typed").is_file()
assert requests.packages.urllib3 is urllib3
certs = subprocess.run(
    [sys.executable, "-I", "-m", "requests.certs"],
    text=True,
    capture_output=True,
    check=True,
    timeout=10,
)
assert Path(certs.stdout.strip()).is_file(), certs.stdout

extension = requests._requests_rust
extension._public_facade_pump_trial("reset")
extension._runtime_submission_trial("reset")

class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        self.server.requests += 1
        self.send_response(200)
        self.send_header("Content-Length", "6")
        self.end_headers()
        self.wfile.write(b"native")
        self.wfile.flush()
    def log_message(self, format, *args):
        pass

server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
server.requests = 0
worker = threading.Thread(target=server.serve_forever, daemon=True)
worker.start()
url = f"http://127.0.0.1:{server.server_port}/"
default_session = requests.Session()
default_session.trust_env = False
original = adapters._HTTP_ADAPTER_COMPAT_SEND
adapters._HTTP_ADAPTER_COMPAT_SEND = lambda *args, **kwargs: (_ for _ in ()).throw(AssertionError("Python fallback"))
try:
    default_response = default_session.get(url)
    assert default_response.content == b"native"
    assert type(default_response.raw).__module__ == "requests._requests_rust"
    assert server.requests == 1
finally:
    default_session.close()

session = requests.Session()
session.trust_env = False
try:
    with requests._rust_public_trial():
        response = session.get(url)
    assert response.content == b"native"
    assert type(response.raw).__module__ == "requests._requests_rust"
    assert server.requests == 2
finally:
    adapters._HTTP_ADAPTER_COMPAT_SEND = original
    session.close()
    server.shutdown()
    server.server_close()
    worker.join(5)
"""


def load_toml(path: Path) -> dict:
    try:
        import tomllib
    except ModuleNotFoundError:  # pragma: no cover - exercised on Python 3.10
        import tomli as tomllib

    with path.open("rb") as stream:
        return tomllib.load(stream)


def load_workflow(name: str) -> dict:
    import yaml

    return yaml.safe_load((ROOT / ".github/workflows" / name).read_text())


def artifact_paths() -> tuple[Path, Path]:
    wheels = sorted(DIST.glob("requests_native-*.whl"))
    sdists = sorted(DIST.glob("requests_native-*.tar.gz"))
    assert len(wheels) == 1, wheels
    assert len(sdists) == 1, sdists
    return wheels[0], sdists[0]


def test_project_metadata_declares_license_files_dependencies_and_extras() -> None:
    pyproject = load_toml(ROOT / "pyproject.toml")
    assert pyproject["build-system"] == {
        "requires": ["maturin>=1.15,<2"],
        "build-backend": "maturin",
    }
    project = pyproject["project"]
    assert project["name"] == PYTHON_DISTRIBUTION
    assert project["description"] == (
        "Unofficial native Rust implementation of Requests with strict Python API "
        "compatibility."
    )
    assert project["authors"] == [{"name": "Puneet Chandna"}]
    assert project["maintainers"] == [{"name": "Puneet Chandna"}]
    assert "license" not in project
    assert "license" not in project["dynamic"]
    assert project["license-files"] == list(LEGAL_FILES)
    assert project["dependencies"] == EXPECTED_DEPENDENCIES
    assert project["optional-dependencies"] == EXPECTED_EXTRAS
    assert project["classifiers"] == EXPECTED_CLASSIFIERS
    assert project["urls"] == EXPECTED_URLS

    workspace = load_toml(ROOT / "Cargo.toml")["workspace"]["package"]
    assert workspace["authors"] == ["Puneet Chandna"]
    assert workspace["version"] == "1.1.0"
    assert workspace["homepage"] == "https://github.com/puneet-chandna/requests-native"
    assert workspace["repository"] == workspace["homepage"]
    for crate, expected_name in (
        ("requests", CORE_CARGO_PACKAGE),
        ("requests-python", BINDING_CARGO_PACKAGE),
    ):
        package = load_toml(ROOT / f"crates/{crate}/Cargo.toml")["package"]
        assert package["name"] == expected_name
        assert package["publish"] is (crate == "requests")
        assert package["authors"]["workspace"] is True
        assert package["homepage"]["workspace"] is True
        assert package["repository"]["workspace"] is True


def test_release_sources_are_allow_listed_and_legal_files_are_canonical() -> None:
    assert not (ROOT / "setup.py").exists()
    assert not (ROOT / "MANIFEST.in").exists()
    maturin = load_toml(ROOT / "pyproject.toml")["tool"]["maturin"]
    assert maturin["include"] == [
        {"path": "HISTORY.md", "format": "sdist"},
        {"path": "rust-toolchain.toml", "format": "sdist"},
        {"path": "scripts/build_release_wheel.py", "format": "sdist"},
        {"path": "scripts/generate_release_sbom.py", "format": "sdist"},
    ]
    assert maturin["sbom"] == {"rust": False}
    assert "include" not in maturin["sbom"]

    requests_package = load_toml(ROOT / "crates/requests/Cargo.toml")["package"]
    assert requests_package["include"] == [
        "Cargo.toml",
        "src/**/*.rs",
        "tests/fixtures/**/*",
        "README.md",
        "LICENSE",
        "NOTICE",
        "AUTHORS.rst",
        "RUST_RUNTIME_NOTICES.html",
    ]
    assert requests_package["readme"] == "README.md"
    for filename in ("README.md", *LEGAL_FILES):
        assert (ROOT / "crates/requests" / filename).read_bytes() == (
            ROOT / filename
        ).read_bytes()
    fixtures = {
        "expired-ca.crt": "tests/certs/expired/ca/ca.crt",
        "server.key": "tests/certs/valid/server/server.key",
        "server.pem": "tests/certs/valid/server/server.pem",
        "wrong-host.key": "tests/fixtures/tls/wrong-host/wrong-host.key",
        "wrong-host.pem": "tests/fixtures/tls/wrong-host/wrong-host.pem",
        **{
            f"mtls-client/{name}": f"tests/fixtures/tls/mtls-client/{name}"
            for name in (
                "client.pem",
                "client-chain.pem",
                "client-combined.pem",
                "client.key",
            )
        },
    }
    for name, original in fixtures.items():
        assert (ROOT / "crates/requests/tests/fixtures" / name).read_bytes() == (
            ROOT / original
        ).read_bytes()
    requests_python_package = load_toml(ROOT / "crates/requests-python/Cargo.toml")[
        "package"
    ]
    assert requests_python_package["include"] == [
        "Cargo.toml",
        "build.rs",
        "src/**/*.rs",
    ]

    assert (ROOT / ".gitattributes").read_text() == (
        "LICENSE text eol=lf\n"
        "NOTICE text eol=lf\n"
        "AUTHORS.rst text eol=lf\n"
        "RUST_RUNTIME_NOTICES.html text eol=lf -whitespace\n"
    )
    completed = subprocess.run(
        [
            sys.executable,
            os.fspath(ROOT / "scripts/generate_third_party_notices.py"),
            "--check",
        ],
        cwd=ROOT,
        text=True,
        capture_output=True,
    )
    assert completed.returncode == 0, completed.stderr or completed.stdout


def test_all_modified_upstream_paths_have_prominent_source_notices() -> None:
    assert len(MODIFIED_UPSTREAM_PATHS) == 41
    for relative in MODIFIED_UPSTREAM_PATHS:
        path = ROOT / relative
        assert path.is_file(), relative
        head = "\n".join(path.read_text(encoding="utf-8").splitlines()[:15])
        assert MODIFICATION_MARKER in head, relative


def test_dependabot_updates_are_frozen_during_release_validation() -> None:
    import yaml

    config = yaml.safe_load(
        (ROOT / ".github/dependabot.yml").read_text(encoding="utf-8")
    )
    updates = config["updates"]
    assert updates
    assert all(update["open-pull-requests-limit"] == 0 for update in updates)


def test_internal_agent_paths_are_not_exposed_in_tracked_ignore_policy() -> None:
    marker = (
        f"# {MODIFICATION_MARKER} this retained file differs from Requests 2.34.2.\n"
    )
    gitignore = (ROOT / ".gitignore").read_text(encoding="utf-8")
    assert gitignore.startswith(marker)
    retained_body = gitignore.removeprefix(marker)
    assert hashlib.sha256(retained_body.encode()).hexdigest() == (
        "5c070fdcf93ff0c9925a6dba678a1b30c6d5ee37b50da3e313b3295e33b8836f"
    )
    rust_patterns = (
        ".worktrees/\n",
        "/benchmarks/rust-native/target/\n",
        "/target/\n",
        "src/requests/_requests_rust.*\n",
        "!src/requests/_requests_rust.pyi\n",
    )
    oracle_body = retained_body
    for pattern in rust_patterns:
        assert retained_body.splitlines().count(pattern.rstrip("\n")) == 1
        oracle_body = oracle_body.replace(pattern, "")
    assert hashlib.sha256(oracle_body.encode()).hexdigest() == (
        "0d87c78c285d5f3a9f83c7b9a09c42aa566c771a7e35d0da1ed0dabcd5831b6c"
    )
    lint = (ROOT / ".github/workflows/lint.yml").read_text(encoding="utf-8")
    assert "/.superpowers/" not in gitignore
    assert "/docs/superpowers/" not in gitignore
    assert ".superpowers/**" not in lint


def test_notice_closes_curated_and_runtime_attribution_requirements() -> None:
    from scripts import generate_third_party_notices as notices

    rendered = notices.render_notice().decode("utf-8")
    notices.validate_notice(rendered)
    assert notices.RUNTIME_TOOLCHAIN == "1.98.1"
    runtime = (ROOT / "RUST_RUNTIME_NOTICES.html").read_bytes()
    assert hashlib.sha256(runtime).hexdigest() == notices.RUNTIME_NOTICE_SHA256
    assert b"Copyright notices for The Rust Standard Library" in runtime
    assert b"Unicode-3.0" in runtime

    required = (
        "ae42d22078b98549e987d2f03d12df7b984fde47",
        "cd496ba72eb37e83a44958358d1f89a8a28cbc15",
        "c0c56f26d9c051cac4d200c34c84e7ae9aaa853e01a982a1df08b09931e518ae",
        "Meta Platforms, Inc. and affiliates",
        "Neither the name Facebook, nor Meta, nor the names of its contributors",
        "Copyright 2013 Google Inc. All Rights Reserved.",
        "Copyright (c) 2014, Intel Corporation.",
        "Copyright 2016 David Judd.",
        "Copyright 2018 Trent Clarke.",
        "Copyright 2016 Simon Sapin.",
        "Copyright (c) 2019, Google Inc.",
        "Copyright 2015-2020 the fiat-crypto authors",
        "Andres Erbsen <andreser@mit.edu>",
        "Reviewed obligations: BSD-3-Clause AND MIT",
        "Reviewed obligations: Apache-2.0 AND ISC",
        "Bundled Zstandard C library selection: BSD-3-Clause",
        "Python dependencies are not bundled in the",
        "Platform system libraries are not bundled",
    )
    for marker in required:
        assert marker in rendered, marker

    brotli_section = rendered.split("----- BEGIN brotli-decompressor 5.0.3 -----", 1)[
        1
    ].split("----- END brotli-decompressor 5.0.3 -----", 1)[0]
    assert "src/context.rs" in brotli_section
    assert "Permission is hereby granted, free of charge" in brotli_section
    zstd_section = rendered.split("----- BEGIN zstd-sys 2.1.0+zstd.1.5.7 -----", 1)[
        1
    ].split("----- END zstd-sys 2.1.0+zstd.1.5.7 -----", 1)[0]
    assert "LICENSE.BSD-3-Clause" in zstd_section
    assert "zstd/LICENSE" in zstd_section
    assert "--- zstd/COPYING" not in zstd_section

    for marker in (
        "Meta Platforms, Inc. and affiliates",
        "Copyright 2013 Google Inc. All Rights Reserved.",
        "Copyright (c) 2014, Intel Corporation.",
        "Copyright 2016 David Judd.",
        "Copyright 2018 Trent Clarke.",
        "Copyright 2016 Simon Sapin.",
    ):
        with unittest.TestCase().assertRaisesRegex(ValueError, "required notice"):
            notices.validate_notice(rendered.replace(marker, ""))


def test_history_separates_derivative_release_from_preserved_upstream_history() -> None:
    history = (ROOT / "HISTORY.md").read_text(encoding="utf-8")
    derivative = history.index("Requests Native Rust core 1.0.0")
    beta = history.index("Requests Native 1.0.0b1")
    boundary = history.index("Preserved upstream Requests history")
    upstream = history.index("2.34.2 (2026-05-14)")
    assert derivative < beta < boundary < upstream


def test_release_sbom_is_deterministic_and_matches_locked_runtime_graph() -> None:
    from scripts import generate_release_sbom as release_sbom

    metadata = release_sbom.cargo_metadata(offline=True)
    checksums = release_sbom.cargo_lock_checksums()
    first = release_sbom.render_sbom(metadata, checksums=checksums)
    assert (
        release_sbom.render_sbom(copy.deepcopy(metadata), checksums=checksums) == first
    )

    relocated = json.loads(
        json.dumps(metadata).replace(os.fspath(ROOT), "/different/source/root")
    )
    assert release_sbom.render_sbom(relocated, checksums=checksums) == first

    document = json.loads(first)
    release_sbom.validate_sbom(document)
    assert document["bomFormat"] == "CycloneDX"
    assert document["specVersion"] == "1.5"
    assert document["version"] == 1
    assert "serialNumber" not in document
    assert "timestamp" not in document["metadata"]

    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    root_id = next(
        package["id"]
        for package in metadata["packages"]
        if package["name"] == BINDING_CARGO_PACKAGE and package["source"] is None
    )

    def closure(kinds: set[str | None]) -> tuple[set[str], dict[str, set[str]]]:
        pending = [root_id]
        visited = set()
        edges = {}
        while pending:
            package_id = pending.pop()
            if package_id in visited:
                continue
            visited.add(package_id)
            dependencies = {
                dependency["pkg"]
                for dependency in nodes[package_id]["deps"]
                if any(kind["kind"] in kinds for kind in dependency["dep_kinds"])
            }
            edges[package_id] = dependencies
            pending.extend(dependencies)
        return visited, edges

    required, _ = closure({None})
    visited, expected_edges = closure({None, "build"})

    root_component = document["metadata"]["component"]
    components = [root_component, *document["components"]]
    by_key = {
        (component["name"], component["version"]): component for component in components
    }
    assert len(by_key) == len(components) == len(visited) == 136
    assert sum(component["scope"] == "required" for component in components) == 127
    assert sum(component["scope"] == "excluded" for component in components) == 9
    assert set(by_key) == {
        (packages[package_id]["name"], packages[package_id]["version"])
        for package_id in visited
    }
    refs = {component["bom-ref"] for component in components}
    assert len(refs) == len(components)
    assert all(component["purl"].startswith("pkg:cargo/") for component in components)

    locked_checksums = checksums
    cargo_links = {
        package["links"] for package in packages.values() if package.get("links")
    }
    external_urls = set()
    for package_id in visited:
        package = packages[package_id]
        component = by_key[package["name"], package["version"]]
        assert component["scope"] == (
            "required" if package_id in required else "excluded"
        )
        assert component["licenses"] == [
            {"expression": package["license"].replace("/", " OR ")}
        ]
        assert component.get("author") == (
            ", ".join(package["authors"]) if package["authors"] else None
        )
        assert component["description"] == (package["description"] or "").replace(
            "\n", " "
        )
        expected_references = []
        for reference_type, field in (
            ("documentation", "documentation"),
            ("website", "homepage"),
            ("vcs", "repository"),
        ):
            if package.get(field):
                expected_references.append(
                    {"type": reference_type, "url": package[field]}
                )
        assert component.get("externalReferences") == (expected_references or None)
        external_urls.update(
            reference["url"] for reference in component.get("externalReferences", [])
        )
        checksum = locked_checksums[
            package["name"], package["version"], package.get("source")
        ]
        assert component.get("hashes") == (
            [{"alg": "SHA-256", "content": checksum}] if checksum else None
        )
        if package["source"] is None:
            assert component["bom-ref"] == component["purl"]
        else:
            assert component["bom-ref"] == package_id

    assert cargo_links == {"pyo3-python", "python", "ring_core_0_17_14_", "zstd"}
    assert cargo_links.isdisjoint(external_urls)

    target_components = root_component["components"]
    assert len(target_components) == 1
    assert target_components[0] == {
        "bom-ref": root_component["bom-ref"] + " bin-target-0",
        "name": "_requests_rust",
        "purl": root_component["purl"] + "#src/lib.rs",
        "type": "library",
        "version": root_component["version"],
    }

    actual_edges = {
        dependency["ref"]: set(dependency.get("dependsOn", []))
        for dependency in document["dependencies"]
    }
    package_refs = {
        package_id: by_key[
            packages[package_id]["name"], packages[package_id]["version"]
        ]["bom-ref"]
        for package_id in visited
    }
    assert actual_edges == {
        package_refs[package_id]: {
            package_refs[dependency]
            for dependency in expected_edges[package_id]
            if dependency in visited
        }
        for package_id in visited
    }
    assert b"path+file:" not in first
    assert os.fspath(ROOT).encode() not in first


def test_release_sbom_cargo_lock_fallback_matches_tomllib(
    monkeypatch,
) -> None:
    from scripts import generate_release_sbom as release_sbom

    expected = release_sbom.cargo_lock_checksums()
    monkeypatch.setattr(release_sbom, "tomllib", None)
    fallback = release_sbom.cargo_lock_checksums()
    assert fallback == expected
    assert (
        fallback[
            (
                "serde",
                "1.0.229",
                "registry+https://github.com/rust-lang/crates.io-index",
            )
        ]
        == "4148590afebada386688f18773da617792bf2ef03ffc1e4cbd2b1d45b023e0ba"
    )


def test_release_sbom_cargo_lock_fallback_is_narrow_and_strict() -> None:
    from scripts import generate_release_sbom as release_sbom

    quoted = """
version = 4

[[package]]
name = "quoted\\\"name"
version = "1.0.0"
source = "registry+https://example.invalid/index"
checksum = "abc123"
dependencies = [
 "ignored",
]

[[package]]
name = "workspace"
version = "2.0.0"
"""
    assert release_sbom.parse_generated_cargo_lock(quoted) == {
        (
            'quoted"name',
            "1.0.0",
            "registry+https://example.invalid/index",
        ): "abc123",
        ("workspace", "2.0.0", None): None,
    }

    invalid = (
        """
[[package]]
name = "duplicate"
version = "1"
[[package]]
name = "duplicate"
version = "1"
""",
        """
[[package]]
name = "first"
name = "second"
version = "1"
""",
        """
[[package]]
name = unquoted
version = "1"
""",
        """
[[package]]
name = "missing-version"
""",
    )
    for content in invalid:
        with unittest.TestCase().assertRaises(ValueError):
            release_sbom.parse_generated_cargo_lock(content)


def test_release_sbom_metadata_offline_mode_is_explicit(
    monkeypatch, tmp_path: Path
) -> None:
    from scripts import generate_release_sbom as release_sbom

    commands = []

    def fake_run(command, **kwargs):
        commands.append(command)
        return subprocess.CompletedProcess(command, 0, stdout='{"packages": []}')

    monkeypatch.setattr(release_sbom.subprocess, "run", fake_run)
    release_sbom.cargo_metadata(root=tmp_path)
    release_sbom.cargo_metadata(root=tmp_path, offline=True)
    assert "--offline" not in commands[0]
    assert "--offline" in commands[1]


def test_release_sbom_metadata_preserves_utf8_under_non_utf8_locale(
    monkeypatch, tmp_path: Path
) -> None:
    from scripts import generate_release_sbom as release_sbom

    expected = {"packages": [{"authors": ["Bartłomiej Kamiński"]}]}
    payload = json.dumps(expected, ensure_ascii=False).encode("utf-8")
    real_run = subprocess.run

    def emit_cargo_json(command, **kwargs):
        assert command[:2] == ["cargo", "metadata"]
        return real_run(
            [
                sys.executable,
                "-I",
                "-c",
                f"import sys; sys.stdout.buffer.write({payload!r})",
            ],
            **kwargs,
        )

    monkeypatch.setattr(subprocess, "_text_encoding", lambda: "cp1252")
    monkeypatch.setattr(release_sbom.subprocess, "run", emit_cargo_json)
    assert release_sbom.cargo_metadata(root=tmp_path) == expected


def test_release_wheel_helper_forwards_metadata_offline_mode(
    monkeypatch, tmp_path: Path
) -> None:
    from scripts import build_release_wheel as release_wheel

    class StopAfterMetadata(Exception):
        pass

    modes = []

    def fake_metadata(**kwargs):
        modes.append(kwargs.get("offline"))
        raise StopAfterMetadata

    for name in (*release_wheel.RUSTFLAG_NAMES,):
        monkeypatch.delenv(name, raising=False)
    for name in tuple(os.environ):
        if release_wheel.TARGET_RUSTFLAGS.fullmatch(name):
            monkeypatch.delenv(name)
    monkeypatch.setenv("SOURCE_DATE_EPOCH", "1")
    monkeypatch.setattr(release_wheel, "_rustc_sysroot", lambda environment: tmp_path)
    monkeypatch.setattr(
        release_wheel.generate_release_sbom, "cargo_metadata", fake_metadata
    )
    for offline in (False, True):
        with unittest.TestCase().assertRaises(StopAfterMetadata):
            release_wheel.build_release_wheel(
                interpreter=sys.executable,
                output=tmp_path / "out",
                manylinux=None,
                offline=offline,
            )
    assert modes == [False, True]


def test_release_wheel_helper_rejects_flag_injection_and_cargo_config(
    tmp_path: Path,
) -> None:
    from scripts import build_release_wheel as release_wheel

    forbidden = (
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_RUSTFLAGS",
        "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
    )
    for name in forbidden:
        with unittest.TestCase().assertRaisesRegex(ValueError, name):
            release_wheel.reject_preexisting_rustflags({name: ""})

    repository = tmp_path / "repository"
    config = repository / ".cargo/config.toml"
    config.parent.mkdir(parents=True)
    for content in (
        '[build]\nrustflags = ["-C", "debuginfo=0"]\n',
        "'build'.'rustflags' = []\n",
        '[env]\n"CARGO_ENCODED_RUSTFLAGS" = "injected"\n',
        '[env]\n"cargo_build_rustflags" = "injected"\n',
        '[build]\n"rust\\u0066lags" = []\n',
    ):
        config.write_text(content)
        with unittest.TestCase().assertRaisesRegex(ValueError, "Cargo rustflags"):
            release_wheel.reject_repository_rustflags(repository)


def test_release_wheel_cargo_config_scan_is_bounded(tmp_path: Path) -> None:
    config = tmp_path / ".cargo/config.toml"
    config.parent.mkdir()
    config.write_text('".' * 64 + "=\n")
    subprocess.run(
        [
            sys.executable,
            "-c",
            "from pathlib import Path; import sys; "
            "from scripts.build_release_wheel import reject_repository_rustflags; "
            "\ntry: reject_repository_rustflags(Path(sys.argv[1]))"
            "\nexcept ValueError: pass"
            "\nelse: raise AssertionError('invalid TOML was accepted')",
            str(tmp_path),
        ],
        cwd=ROOT,
        check=True,
        timeout=2,
    )


def test_release_wheel_helper_builds_portable_broad_to_specific_remaps(
    tmp_path: Path,
) -> None:
    from scripts import build_release_wheel as release_wheel

    windows = set(release_wheel.path_spellings(r"C:\Users\Builder\source"))
    assert r"C:\Users\Builder\source" in windows
    assert "C:/Users/Builder/source" in windows
    assert r"c:\Users\Builder\source" in windows
    assert "c:/Users/Builder/source" in windows
    assert r"\\?\C:\Users\Builder\source" in windows
    assert "//?/C:/Users/Builder/source" in windows

    home = tmp_path / "home"
    repository = home / "source"
    staging = tmp_path / "temp" / "stage"
    environment = {
        "CARGO_HOME": os.fspath(home / ".cargo"),
        "CARGO_TARGET_DIR": os.fspath(repository / "target-custom"),
        "RUNNER_TEMP": os.fspath(tmp_path / "runner-temp"),
        "GITHUB_WORKSPACE": os.fspath(repository),
    }
    if os.name != "nt":
        environment["TMPDIR"] = "/tmp"
    rules = release_wheel.computed_remap_rules(
        repository=repository,
        home=home,
        sysroot=home / ".rustup/toolchains/1.98.0",
        staging=staging,
        environment=environment,
    )
    assert rules
    assert [len(source) for source, _ in rules] == sorted(
        len(source) for source, _ in rules
    )
    assert len({source for source, _ in rules}) == len(rules)
    assert all(source and "=" not in target for source, target in rules)
    assert any(source == os.fspath(repository) for source, _ in rules)
    assert any(source == os.fspath(home / ".cargo") for source, _ in rules)
    if os.name != "nt":
        assert all(source != "/tmp" for source, _ in rules)

    needles = release_wheel.encoded_path_needles("/private/builder/root")
    assert b"/private/builder/root" in needles
    assert "/private/builder/root".encode("utf-16le") in needles


def test_release_documentation_scopes_path_sanitization_to_release_helper() -> None:
    release = " ".join(
        (ROOT / "docs/community/release-process.rst").read_text().split()
    )
    assert "scripts/build_release_wheel.py" in release
    assert "release wheels" in release
    assert "Direct Maturin, editable, and PEP 517 builds" in release
    assert "do not carry the release path-sanitization guarantee" in release


def test_oracle_lock_resolves_relative_to_the_repository_or_explicit_override(
    tmp_path: Path,
) -> None:
    from scripts import check_oracle

    resolver = getattr(check_oracle, "resolve_oracle_root", None)
    assert resolver is not None

    repository = tmp_path / "rewrite"
    repository.mkdir()
    lock = {"oracle_path": "../oracle"}
    assert resolver(lock, {}, root=repository) == tmp_path / "oracle"
    override = tmp_path / "explicit-oracle"
    assert (
        resolver(
            lock,
            {"REQUESTS_ORACLE_ROOT": str(override)},
            root=repository,
        )
        == override
    )


def test_wheel_workflow_builds_and_smokes_the_complete_supported_matrix() -> None:
    workflow = load_workflow("wheels.yml")
    triggers = workflow.get("on", workflow.get(True))
    assert set(triggers) == {
        "workflow_call",
        "workflow_dispatch",
        "pull_request",
    }
    assert {
        "Cargo.lock",
        "Cargo.toml",
        "AUTHORS.rst",
        "LICENSE",
        "NOTICE",
        "RUST_RUNTIME_NOTICES.html",
        "crates/**",
        "pyproject.toml",
        "requirements-dev.txt",
        "rust-toolchain.toml",
        "scripts/build_release_wheel.py",
        "scripts/generate_release_sbom.py",
        "src/**",
        "tests/**",
        "tests_differential/**",
        "tests_rust/test_backend_boundary.py",
        "tests_rust/test_distribution.py",
    } <= set(triggers["pull_request"]["paths"])
    porting = " ".join((ROOT / "PORTING.md").read_text().split())
    assert "reusable and manually dispatched release-validation gate" in porting
    assert "complete 23-cell compiled wheel matrix" in porting
    assert set(workflow["jobs"]) == {"windows-first", "wheels"}
    first = workflow["jobs"]["windows-first"]
    assert first == {
        "strategy": {
            "fail-fast": True,
            "matrix": {"python": PYTHONS[:-1]},
        },
        "uses": "./.github/workflows/build-wheel.yml",
        "with": {"python": "${{ matrix.python }}", "os": "windows-latest"},
    }
    job = workflow["jobs"]["wheels"]
    assert job["needs"] == "windows-first"
    assert "if" not in job
    assert job["uses"] == first["uses"]
    assert job["with"] == {
        "python": "${{ matrix.python }}",
        "os": "${{ matrix.os }}",
    }
    assert job["strategy"]["fail-fast"] is True
    assert job["strategy"]["matrix"] == {
        "python": PYTHONS,
        "os": SYSTEMS[:-1],
    }
    matrix = job["strategy"]["matrix"]
    remaining = {
        (python, system) for python in matrix["python"] for system in matrix["os"]
    }
    windows = {
        (python, first["with"]["os"])
        for python in first["strategy"]["matrix"]["python"]
    }
    assert len(windows) == 7
    assert len(remaining) == 16
    assert not windows & remaining
    assert remaining | windows == EXPECTED_WHEEL_KEYS

    helper = load_workflow("build-wheel.yml")
    helper_triggers = helper.get("on", helper.get(True))
    assert helper_triggers == {
        "workflow_call": {
            "inputs": {
                "python": {"required": True, "type": "string"},
                "os": {"required": True, "type": "string"},
            }
        }
    }
    assert helper["permissions"] == {"contents": "read"}
    assert "concurrency" not in helper
    assert set(helper["jobs"]) == {"wheel"}
    job = helper["jobs"]["wheel"]
    assert job["runs-on"] == (
        "${{ startsWith(inputs.os, 'ubuntu-') && 'namespace-profile-puneet-chandna' || inputs.os }}"
    )
    assert "strategy" not in job
    ordered_names = [step.get("name") for step in job["steps"]]
    steps = {step.get("name"): step for step in job["steps"]}
    assert "scripts/build_release_wheel.py" in steps["Build wheel"]["run"]
    assert "--manylinux 2_34" in steps["Build wheel"]["run"]
    assert steps["Install maturin"]["run"] == (
        'python -m pip install "maturin==1.15.0"'
    )
    assert "SOURCE_DATE_EPOCH" in steps["Set reproducible build epoch"]["run"]
    assert "--verify-wheel" in steps["Verify exact wheel contents"]["run"]
    assert "--source-commit" in steps["Verify exact wheel contents"]["run"]
    install = steps["Install wheel and explicit test dependencies"]["run"]
    assert "pytest-httpbin==2.1.0" in install
    assert "PySocks>=1.5.6,!=1.5.7" in install
    assert "-e ." not in install and "--editable" not in install
    assert ordered_names.index("Build wheel") < ordered_names.index(
        "Check out frozen Python oracle"
    )
    assert (
        steps["Check out frozen Python oracle"]["with"]["ref"] == FROZEN_ORACLE_COMMIT
    )
    suite = steps["Run installed artifact suite once"]["run"]
    assert suite.count("--installed-suite") == 1
    assert 'if [[ "$RUNNER_OS" == "Windows" ]]' in suite
    assert '--accept-windows-tls-issue-1 "$wheel"' in suite
    assert '--source-commit "$GITHUB_SHA"' in suite
    assert 'report["status"] == "passed"' in suite
    assert 'report["upstream_returncode"] == 0' in suite
    assert 'not report["accepted_failures"]' in suite
    assert steps["Upload wheel"]["if"] == "${{ !cancelled() }}"
    evidence = steps["Record free-threaded ABI evidence"]["run"]
    assert '"before_import"' in evidence
    assert '"after_import"' in evidence
    assert "Py_GIL_DISABLED" in evidence
    assert "is False" not in evidence
    assert "gil_used" not in evidence
    assert steps["Record free-threaded ABI evidence"]["env"] == {
        "EVIDENCE_FILENAME": "free-threaded-evidence-${{ inputs.os }}.json"
    }
    assert 'os.environ["EVIDENCE_FILENAME"]' in evidence
    assert ordered_names.index(
        "Record free-threaded ABI evidence"
    ) < ordered_names.index("Run installed artifact suite once")
    assert steps["Upload wheel"]["with"]["if-no-files-found"] == "error"
    assert steps["Upload wheel"]["with"]["name"] == (
        "wheel-${{ inputs.python }}-${{ inputs.os }}"
    )


def test_bootstrap_matrix_uses_the_release_helper_and_validates_each_wheel() -> None:
    workflow = load_workflow("bootstrap-matrix.yml")
    job = workflow["jobs"]["wheel-smoke"]
    steps = {step.get("name"): step for step in job["steps"]}
    build = steps["Build version-specific wheel"]["run"]
    verify = steps["Verify exact wheel contents"]["run"]
    assert "scripts/build_release_wheel.py" in build
    assert "--manylinux 2_34" in build
    assert "--verify-wheel" in verify
    assert '--source-commit "$GITHUB_SHA"' in verify
    assert steps["Install maturin"]["run"] == (
        'python -m pip install --upgrade "maturin==1.15.0"'
    )
    assert "SOURCE_DATE_EPOCH" in steps["Set reproducible build epoch"]["run"]


def test_source_workflows_cover_rust_default_and_explicit_trial() -> None:
    tests = load_workflow("run-tests.yml")["jobs"]
    for name in ("build", "no_chardet", "urllib3"):
        steps = {step.get("name"): step for step in tests[name]["steps"]}
        ordered_names = [step.get("name") for step in tests[name]["steps"]]
        run_steps = "\n".join(str(step.get("run", "")) for step in tests[name]["steps"])
        assert "Rust default backend" in run_steps
        assert "Default Python backend" not in run_steps
        assert "Explicit Rust trial backend" in run_steps
        oracle = steps["Check out frozen Python oracle"]
        assert oracle["with"] == {
            "repository": "psf/requests",
            "ref": FROZEN_ORACLE_COMMIT,
            "path": "frozen-oracle",
            "persist-credentials": False,
        }
        assert (
            ordered_names.index("Run Rust default backend tests")
            < ordered_names.index("Check out frozen Python oracle")
            < ordered_names.index("Run explicit Rust trial backend tests")
        )
        assert steps["Run explicit Rust trial backend tests"]["env"] == {
            "REQUESTS_ORACLE_ROOT": "${{ github.workspace }}/frozen-oracle"
        }
    assert 'pip uninstall -y "charset_normalizer" "chardet"' in "\n".join(
        str(step.get("run", "")) for step in tests["no_chardet"]["steps"]
    )
    assert 'pip install "urllib3<2"' in "\n".join(
        str(step.get("run", "")) for step in tests["urllib3"]["steps"]
    )
    assert "--compatibility-smoke no-detector --backend default" in "\n".join(
        str(step.get("run", "")) for step in tests["no_chardet"]["steps"]
    )
    assert "--compatibility-smoke no-detector --backend trial" in "\n".join(
        str(step.get("run", "")) for step in tests["no_chardet"]["steps"]
    )
    assert "--compatibility-smoke urllib3-1 --backend default" in "\n".join(
        str(step.get("run", "")) for step in tests["urllib3"]["steps"]
    )
    assert "--compatibility-smoke urllib3-1 --backend trial" in "\n".join(
        str(step.get("run", "")) for step in tests["urllib3"]["steps"]
    )
    smoke_source = inspect.getsource(compatibility_smoke)
    assert 'type(response.raw).__module__ == "requests._requests_rust"' in smoke_source
    assert '.startswith("urllib3")' not in smoke_source

    lint_runs = "\n".join(
        str(step.get("run", ""))
        for step in load_workflow("lint.yml")["jobs"]["lint"]["steps"]
    )
    assert "cargo fmt --all -- --check" in lint_runs
    assert "cargo clippy -p requests-native --all-targets -- -D warnings" in lint_runs
    setup = lint_runs.index("rustup component add rustfmt clippy")
    assert setup < lint_runs.index("cargo fmt --all -- --check")
    assert setup < lint_runs.index("cargo clippy -p requests-native")


def test_non_release_workflows_cancel_stale_runs_and_limit_safe_triggers() -> None:
    tests = load_workflow("run-tests.yml")
    test_triggers = tests.get("on", tests.get(True))
    build = tests["jobs"]["build"]
    assert build["runs-on"] == "namespace-profile-puneet-chandna"
    assert "strategy" not in build
    assert tests["concurrency"]["cancel-in-progress"] is True
    assert set(tests["jobs"]) == {"build", "no_chardet", "urllib3"}
    assert test_triggers["push"]["paths"] == test_triggers["pull_request"]["paths"]
    assert test_triggers["push"]["branches"] == ["main"]
    assert {
        ".github/workflows/**",
        "API_COMPATIBILITY.tsv",
        "AUTHORS.rst",
        "HISTORY.md",
        "LICENSE",
        "LIFETIMES.tsv",
        "NOTICE",
        "ORACLE.lock",
        "README.md",
        "RUST_RUNTIME_NOTICES.html",
        "requirements-dev.txt",
        "rust-toolchain.toml",
    } <= set(test_triggers["push"]["paths"])

    for name in (
        "lint.yml",
        "typecheck.yml",
        "codeql-analysis.yml",
        "zizmor.yml",
        "run-tests.yml",
    ):
        workflow = load_workflow(name)
        assert workflow["concurrency"]["cancel-in-progress"] is True
        triggers = workflow.get("on", workflow.get(True))
        assert "workflow_dispatch" in triggers
    for name in ("lint.yml", "typecheck.yml"):
        workflow = load_workflow(name)
        triggers = workflow.get("on", workflow.get(True))
        assert triggers["push"]["branches"] == ["main"]

    codeql = load_workflow("codeql-analysis.yml")
    codeql_triggers = codeql.get("on", codeql.get(True))
    assert {
        "docs/**/*.py",
        "scripts/**/*.py",
        "src/**/*.py",
        "src/**/*.pyi",
        "tests/**/*.py",
        "tests_differential/**/*.py",
        "tests_rust/**/*.py",
    } <= set(codeql_triggers["push"]["paths"])
    assert codeql_triggers["push"]["paths"] == codeql_triggers["pull_request"]["paths"]

    zizmor = load_workflow("zizmor.yml")
    zizmor_triggers = zizmor.get("on", zizmor.get(True))
    assert zizmor_triggers["push"]["paths"] == [".github/workflows/**"]
    assert zizmor_triggers["pull_request"]["paths"] == [".github/workflows/**"]


def test_installed_smoke_checks_the_package_file_in_its_distribution() -> None:
    assert "metadata.packages_distributions" not in INSTALLED_SMOKE
    assert 'distribution.locate_file("requests") / "__init__.py"' in INSTALLED_SMOKE


def write_windows_junit_fixture(path: Path, signature: str | None = None) -> None:
    root = ET.Element("testsuites")
    suite = ET.SubElement(
        root,
        "testsuite",
        tests="3",
        errors="0",
        failures=str(int(signature is not None)),
        skipped="0",
    )
    for name in (
        "test_pyopenssl_redirect",
        "test_auth_is_stripped_on_http_downgrade",
        "test_get",
    ):
        case = ET.SubElement(
            suite, "testcase", classname="tests.test_requests.TestRequests", name=name
        )
        if name != "test_pyopenssl_redirect" or signature is None:
            continue
        if signature == "handshake":
            message = "requests.exceptions.SSLError: TLS configuration or handshake failed: (os error 10053)"
            server = "pytest-httpbin server hit an exception serving request: _ssl.c:993: The handshake operation timed out"
        else:
            message = "requests.exceptions.ConnectionError: RemoteDisconnected('Remote end closed connection without response')"
            server = 'File "pytest_httpbin/serve.py", line 32, in handle\nself.raw_requestline = self.rfile.readline()\nFile "ssl.py", line 1103, in read\nreturn self._sslobj.read(len, buffer)\nTimeoutError: The read operation timed out'
        ET.SubElement(case, "failure", message=message).text = f"E {message}"
        ET.SubElement(case, "system-out").text = server
    ET.ElementTree(root).write(path, encoding="utf-8", xml_declaration=True)


def test_windows_issue1_classifies_only_approved_call_signatures(
    tmp_path: Path,
) -> None:
    path = tmp_path / "upstream.xml"
    for signature, expected in (
        (None, []),
        (
            "handshake",
            [
                {
                    "nodeid": "tests/test_requests.py::TestRequests::test_pyopenssl_redirect",
                    "signature": "ssl-10053-server-handshake-timeout",
                }
            ],
        ),
        (
            "read",
            [
                {
                    "nodeid": "tests/test_requests.py::TestRequests::test_pyopenssl_redirect",
                    "signature": "remote-disconnected-server-requestline-timeout",
                }
            ],
        ),
    ):
        write_windows_junit_fixture(path, signature)
        result = classify_windows_issue1(path, int(signature is not None))
        assert result == {"tests": 3, "skipped": 0, "accepted_failures": expected}
        if signature:
            tree = ET.parse(path)
            cases = tree.findall(".//testcase")
            cases[0].set("name", "test_auth_is_stripped_on_http_downgrade")
            cases[1].set("name", "test_pyopenssl_redirect")
            tree.write(path)
            assert (
                classify_windows_issue1(path, 1)["accepted_failures"][0]["nodeid"]
                == "tests/test_requests.py::TestRequests::test_auth_is_stripped_on_http_downgrade"
            )


def test_windows_issue1_classifies_real_pytest_junit(tmp_path: Path) -> None:
    tests = tmp_path / "tests"
    tests.mkdir()
    (tests / "__init__.py").touch()
    junit = tmp_path / "upstream.xml"
    environment = {**os.environ, "PYTEST_DISABLE_PLUGIN_AUTOLOAD": "1"}
    for exception, message, output, signature in (
        (
            "SSLError",
            "TLS configuration or handshake failed: (os error 10053)",
            "pytest-httpbin server hit an exception serving request: _ssl.c:993: The handshake operation timed out",
            "ssl-10053-server-handshake-timeout",
        ),
        (
            "ConnectionError",
            "RemoteDisconnected('Remote end closed connection without response')",
            "self.raw_requestline = self.rfile.readline()\nself._sslobj.read(len, buffer)\nTimeoutError: The read operation timed out",
            "remote-disconnected-server-requestline-timeout",
        ),
    ):
        (tests / "test_requests.py").write_text(
            f"Failure = type({exception!r}, (Exception,), {{'__module__': 'requests.exceptions'}})\n"
            "class TestRequests:\n"
            "    def test_pyopenssl_redirect(self):\n"
            f"        print({output!r})\n"
            f"        raise Failure({message!r})\n"
            "    def test_auth_is_stripped_on_http_downgrade(self):\n"
            "        pass\n",
            encoding="utf-8",
        )
        completed = subprocess.run(
            [
                sys.executable,
                "-m",
                "pytest",
                "-q",
                "tests",
                f"--junitxml={junit}",
                "-o",
                "junit_logging=all",
                "-o",
                "junit_log_passing_tests=false",
            ],
            cwd=tmp_path,
            env=environment,
            text=True,
            capture_output=True,
            timeout=30,
        )
        assert completed.returncode == 1, completed.stdout + completed.stderr
        assert classify_windows_issue1(junit, completed.returncode) == {
            "tests": 2,
            "skipped": 0,
            "accepted_failures": [
                {
                    "nodeid": "tests/test_requests.py::TestRequests::test_pyopenssl_redirect",
                    "signature": signature,
                }
            ],
        }


def test_windows_issue1_rejects_unrelated_or_incomplete_junit(tmp_path: Path) -> None:
    path = tmp_path / "upstream.xml"
    for mutation in (
        "unknown",
        "assertion",
        "setup",
        "teardown",
        "missing-server",
        "mixed",
        "skipped",
        "duplicate",
        "missing-node",
        "counts",
        "empty",
    ):
        write_windows_junit_fixture(path, "read")
        tree = ET.parse(path)
        suite = tree.getroot()[0]
        cases = list(suite)
        failure = cases[0].find("failure")
        assert failure is not None
        if mutation == "unknown":
            cases[0].set("name", "test_unrelated")
        elif mutation == "assertion":
            failure.set("message", "AssertionError: " + failure.get("message", ""))
        elif mutation in {"setup", "teardown"}:
            failure.tag = "error"
            failure.set("message", f"failed on {mutation}")
        elif mutation == "missing-server":
            cases[0].remove(cases[0].find("system-out"))
        elif mutation == "mixed":
            ET.SubElement(cases[2], "failure", message="AssertionError")
            suite.set("failures", "2")
        elif mutation == "skipped":
            ET.SubElement(cases[1], "skipped")
            suite.set("skipped", "1")
        elif mutation == "duplicate":
            suite.append(copy.deepcopy(cases[0]))
            suite.set("tests", "4")
            suite.set("failures", "2")
        elif mutation == "missing-node":
            suite.remove(cases[1])
            suite.set("tests", "2")
        elif mutation == "counts":
            suite.set("tests", "999")
        else:
            suite.clear()
        tree.write(path)
        with unittest.TestCase().assertRaises(ValueError, msg=mutation):
            classify_windows_issue1(path, 1)
    for content in ("", "<invalid", "<testsuites />"):
        path.write_text(content)
        with unittest.TestCase().assertRaises(ValueError):
            classify_windows_issue1(path, 1)
    path.unlink()
    with unittest.TestCase().assertRaises(ValueError):
        classify_windows_issue1(path, 1)
    write_windows_junit_fixture(path, "read")
    for code in (0, 2, 3, 4, 5, -9):
        with unittest.TestCase().assertRaises(ValueError):
            classify_windows_issue1(path, code)
    write_windows_junit_fixture(path)
    with unittest.TestCase().assertRaises(ValueError):
        classify_windows_issue1(path, 1)


def test_windows_issue1_suite_runs_remaining_groups_and_reports_only_success(
    monkeypatch, tmp_path: Path
) -> None:
    wheel = tmp_path / f"{ARTIFACT_STEM}-cp312-cp312-win_amd64.whl"
    wheel.write_bytes(b"wheel-under-test")
    report_path = tmp_path / "windows-validation.json"
    monkeypatch.setitem(globals(), "run_installed_smoke", lambda *args, **kwargs: None)
    monkeypatch.setitem(
        globals(), "_target_site_packages", lambda python: str(tmp_path)
    )
    monkeypatch.setitem(globals(), "_target_is_free_threaded", lambda python: False)
    monkeypatch.setattr(sys, "platform", "win32")
    for outcome in (
        "accepted",
        "allpass",
        "later-failure",
        "timeout",
        "exit2",
        "strict",
    ):
        commands = []
        if report_path.exists():
            report_path.unlink()
        xml_path = tmp_path / "windows-upstream.xml"
        if xml_path.exists():
            xml_path.unlink()

        def run(command, **kwargs):
            commands.append(command)
            assert not report_path.exists()
            if len(commands) == 1:
                assert command[:5] == ["python", "-m", "pytest", "-q", "tests"]
                assert not any(
                    flag in command for flag in ("-x", "--lf", "--ff", "--last-failed")
                )
                if outcome == "strict":
                    assert kwargs["check"] is True
                    assert not any(item.startswith("--junitxml=") for item in command)
                    raise subprocess.CalledProcessError(1, command)
                assert kwargs["check"] is False
                junit = Path(
                    next(
                        item.split("=", 1)[1]
                        for item in command
                        if item.startswith("--junitxml=")
                    )
                )
                write_windows_junit_fixture(
                    junit, None if outcome == "allpass" else "read"
                )
                if outcome == "timeout":
                    raise subprocess.TimeoutExpired(command, kwargs["timeout"])
                return subprocess.CompletedProcess(
                    command, 2 if outcome == "exit2" else int(outcome != "allpass")
                )
            assert kwargs["check"] is True
            if outcome == "later-failure":
                raise subprocess.CalledProcessError(1, command)
            return subprocess.CompletedProcess(command, 0)

        monkeypatch.setattr(subprocess, "run", run)
        options = (
            {}
            if outcome == "strict"
            else {"accept_windows_issue1_wheel": wheel, "source_commit": "a" * 40}
        )
        if outcome in {"accepted", "allpass"}:
            run_installed_suite(Path("python"), tmp_path / "oracle", ROOT, **options)
            assert len(commands) == 5
            report = json.loads(report_path.read_text())
            assert report["status"] == (
                "passed" if outcome == "allpass" else "accepted-failures"
            )
            assert report["remaining_groups_passed"] == 4
            assert report["source_commit"] == "a" * 40
            assert (
                report["wheel_sha256"]
                == hashlib.sha256(b"wheel-under-test").hexdigest()
            )
            assert (
                report["issue"]
                == "https://github.com/puneet-chandna/requests-native/issues/1"
            )
            assert len(report["accepted_failures"]) == int(outcome != "allpass")
        else:
            with unittest.TestCase().assertRaises(
                (subprocess.CalledProcessError, subprocess.TimeoutExpired, ValueError)
            ):
                run_installed_suite(
                    Path("python"), tmp_path / "oracle", ROOT, **options
                )
            assert not report_path.exists()
            assert len(commands) == (2 if outcome == "later-failure" else 1)
            if outcome != "strict":
                assert xml_path.exists()


def test_windows_issue1_optin_rejects_nonwindows_and_missing_provenance(
    monkeypatch, tmp_path: Path
) -> None:
    wheel = tmp_path / f"{ARTIFACT_STEM}-cp312-cp312-win_amd64.whl"
    wheel.touch()
    monkeypatch.setattr(sys, "platform", "linux")
    with unittest.TestCase().assertRaisesRegex(ValueError, "Windows"):
        run_installed_suite(
            Path("python"),
            tmp_path,
            ROOT,
            accept_windows_issue1_wheel=wheel,
            source_commit="a" * 40,
        )
    monkeypatch.setattr(sys, "platform", "win32")
    with unittest.TestCase().assertRaisesRegex(ValueError, "source commit"):
        run_installed_suite(
            Path("python"), tmp_path, ROOT, accept_windows_issue1_wheel=wheel
        )
    linux = tmp_path / f"{ARTIFACT_STEM}-cp312-cp312-manylinux_2_34_x86_64.whl"
    linux.touch()
    with unittest.TestCase().assertRaisesRegex(ValueError, "Windows"):
        run_installed_suite(
            Path("python"),
            tmp_path,
            ROOT,
            accept_windows_issue1_wheel=linux,
            source_commit="a" * 40,
        )


def test_windows_issue1_cli_is_an_explicit_installed_suite_only_optin(
    monkeypatch, tmp_path: Path
) -> None:
    calls = []
    monkeypatch.setitem(
        globals(),
        "run_installed_suite",
        lambda *args, **kwargs: calls.append((args, kwargs)),
    )
    wheel = tmp_path / "candidate.whl"
    command = [
        "test_distribution.py",
        "--installed-suite",
        "python",
        "--oracle",
        str(tmp_path),
        "--accept-windows-tls-issue-1",
        str(wheel),
        "--source-commit",
        "a" * 40,
    ]
    monkeypatch.setattr(sys, "argv", command)
    assert main() == 0
    assert calls[0][1] == {
        "accept_windows_issue1_wheel": wheel,
        "source_commit": "a" * 40,
    }
    monkeypatch.setattr(
        sys,
        "argv",
        [
            "test_distribution.py",
            "--verify-wheel",
            str(wheel),
            "--accept-windows-tls-issue-1",
            str(wheel),
            "--source-commit",
            "a" * 40,
        ],
    )
    with unittest.TestCase().assertRaises(SystemExit) as error:
        main()
    assert error.exception.code == 2
    assert len(calls) == 1


def test_installed_suite_isolates_mutating_test_groups(
    monkeypatch, tmp_path: Path
) -> None:
    for free_threaded in (False, True):
        commands: list[list[str]] = []

        def run(
            command: list[str], **kwargs: object
        ) -> subprocess.CompletedProcess[str]:
            if command[1:3] == ["-I", "-c"]:
                assert "Py_GIL_DISABLED" in command[3]
                return subprocess.CompletedProcess(
                    command, 0, stdout=f"{int(free_threaded)}\n"
                )
            commands.append(command)
            return subprocess.CompletedProcess(command, 0)

        with monkeypatch.context() as patch:
            patch.setitem(
                globals(), "run_installed_smoke", lambda *args, **kwargs: None
            )
            patch.setitem(
                globals(),
                "_target_site_packages",
                lambda python: str(tmp_path / "site-packages"),
            )
            patch.setattr(subprocess, "run", run)
            run_installed_suite(Path("python"), tmp_path / "oracle", ROOT)

        import_group = ["tests_differential/test_import_api.py"]
        if free_threaded:
            import_group.append(
                "--deselect=tests_differential/test_import_api.py::"
                "test_import_api_already_compatible_surface_matches_oracle[I04]"
            )
        assert [command[4:] for command in commands] == [
            ["tests"],
            import_group,
            [
                "tests_differential/test_public_types.py",
                "-k",
                "not task17_red_outer_pump_runtime_and_static_call_graph_share_adapter_leaf",
            ],
            [
                "tests_rust/test_backend_boundary.py",
                "tests_differential/test_property_boundaries.py",
            ],
            [
                "tests_differential/test_adapters.py::test_response_cycle_collected_on_foreign_thread_matches_oracle",
                "tests_differential/test_adapters.py::test_native_raw_foreign_access_keeps_decoder_on_origin",
                "tests_differential/test_adapters.py::test_native_stream_guard_does_not_borrow_busy_raw",
                "tests_differential/test_adapters.py::test_native_stream_argument_conversion_keeps_defaults_and_errors",
                "tests_differential/test_adapters.py::test_native_raw_initial_url_matches_canonical_request_target",
                "tests_differential/test_adapters.py::test_replaced_raw_url_helper_dependency_falls_back_before_callbacks",
                "tests_differential/test_adapters.py::test_mutated_raw_url_parser_sequence_falls_back_before_effects",
                "tests_differential/test_adapters.py::test_unsupported_raw_proxy_lexical_port_falls_back_before_effects",
                "tests_differential/test_adapters.py::test_native_http_proxy_wire_target_uses_canonical_request_url",
                "tests_differential/test_adapters.py::test_native_raw_proxy_url_retains_canonical_spelling",
                "tests_differential/test_adapters.py::test_live_native_raw_mutations_match_frozen_oracle",
                "tests_differential/test_adapters.py::test_native_raw_mutation_cycles_are_collectible_on_any_thread",
            ],
        ]


def test_extension_guards_cpython_function_abi_symbols_from_pypy() -> None:
    manifest = load_toml(ROOT / "crates/requests-python/Cargo.toml")
    build_script = ROOT / "crates/requests-python/build.rs"
    models = (ROOT / "crates/requests-python/src/models.rs").read_text()
    cookies = (ROOT / "crates/requests-python/src/cookies.rs").read_text()
    assert manifest["build-dependencies"]["pyo3-build-config"] == "0.29"
    assert build_script.read_text() == (
        "fn main() {\n    pyo3_build_config::use_pyo3_cfgs();\n}\n"
    )
    for symbol in (
        "PyFunction_GetCode",
        "PyFunction_GetGlobals",
        "PyFunction_GetDefaults",
        "PyFunction_GetKwDefaults",
        "PyFunction_GetClosure",
        "PyCFunction_GetSelf",
    ):
        source = cookies if symbol == "PyFunction_GetGlobals" else models
        assert re.search(
            rf"#\[cfg\(not\(PyPy\)\)\][\s\S]{{0,900}}pyo3::ffi::{symbol}", source
        )
    assert "#[cfg(PyPy)]" in models
    assert "#[cfg(PyPy)]" in cookies
    assert "PyMap_Type" not in models


def test_pypy_proof_state_uses_portable_identity_and_function_metadata() -> None:
    adapters = (ROOT / "crates/requests-python/src/adapters.rs").read_text()
    library = (ROOT / "crates/requests-python/src/lib.rs").read_text()
    identity = adapters.split("fn object_identity", 1)[1].split("\n}\n", 1)[0]
    assert "value.as_ptr() as usize" in identity
    assert 'getattr("id")' not in identity
    assert "#[cfg(PyPy)]\nfn same_object" in adapters
    assert 'getattr("is_")' in adapters
    for cache_name in (
        "_abc_cache",
        "_abc_negative_cache",
        "_abc_negative_cache_version",
    ):
        assert f'"{cache_name}"' in adapters
    assert 'name.starts_with("_abc_")' not in adapters
    assert '"_abc_registry"' not in adapters
    assert "#[cfg(not(PyPy))]\n    closure: Py<PyAny>" in adapters
    assert "#[cfg(not(PyPy))]\n    sequence: Py<PyAny>" in adapters

    assert 'function.getattr("__builtins__")' in library
    assert 'getattr("__globals__")?' in library
    assert '.get_item("__builtins__")?' in library
    assert 'builtins.getattr("__dict__")?' in library
    direct_builtin_lookups = [
        source
        for source in (ROOT / "crates/requests-python/src").glob("*.rs")
        if 'getattr("__builtins__")' in source.read_text()
    ]
    assert direct_builtin_lookups == [ROOT / "crates/requests-python/src/lib.rs"]


def test_extension_stub_covers_the_private_python_bridge() -> None:
    stub = (ROOT / "src/requests/_requests_rust.pyi").read_text()
    for function in (
        "_adapter_fork_reset_trial",
        "_adapter_drop_trial",
        "_adapter_drop_reference_trial",
        "_adapter_reference_trial",
        "_adapter_register_trial",
        "_adapter_send_trial",
        "_adapter_facade_trial",
        "_session_facade_trial",
    ):
        assert f"def {function}" in stub


def test_security_workflows_use_private_repository_safe_reporting() -> None:
    zizmor = load_workflow("zizmor.yml")["jobs"]["zizmor"]
    assert zizmor["permissions"] == {"contents": "read"}
    zizmor_step = zizmor["steps"][-1]
    assert zizmor_step["with"] == {
        "advanced-security": False,
        "annotations": True,
        "version": "1.23.1",
    }

    codeql = load_workflow("codeql-analysis.yml")["jobs"]["analyze"]
    analyze = next(
        step
        for step in codeql["steps"]
        if step.get("name") == "Perform CodeQL Analysis"
    )
    assert analyze["with"]["upload"] == (
        "${{ github.event.repository.private && 'never' || 'always' }}"
    )
    assert analyze["id"] == "analyze"
    private_sarif = next(
        step
        for step in codeql["steps"]
        if step.get("name") == "Persist private CodeQL SARIF"
    )
    assert private_sarif["if"] == "${{ github.event.repository.private }}"
    assert private_sarif["uses"] == (
        "actions/upload-artifact@bbbca2ddaa5d8feaa63e36b76fdaad77386f024f"
    )
    assert private_sarif["with"] == {
        "name": "codeql-sarif",
        "path": "${{ steps.analyze.outputs.sarif-output }}",
        "if-no-files-found": "error",
    }


def test_manifest_prepares_dependencies_and_can_reuse_qualified_artifacts() -> None:
    workflow = load_workflow("publish.yml")
    jobs = workflow["jobs"]
    steps = jobs["manifest"]["steps"]
    names = [step.get("name") for step in steps]
    fetch = next(step for step in steps if step.get("run") == "cargo fetch --locked")
    assert steps.index(fetch) < names.index("Verify complete release set")
    for job in ("sdist", "wheels"):
        assert jobs[job]["if"] == "${{ inputs.artifact_run_id == '' }}"
    assert "!cancelled()" in jobs["manifest"]["if"]
    source = next(step for step in steps if step.get("id") == "source")
    assert '[[ "$SOURCE_RUN" =~ ^[0-9]+$ ]]' in source["run"]
    assert 'length == 24 and all(.[]; .conclusion == "success")' in source["run"]
    job_filter = re.search(r"jq -e '([^']+)'", source["run"], re.DOTALL).group(1)
    qualified = [{"name": "Build sdist", "conclusion": "success"}] + [
        {"name": f"target {index} / wheel", "conclusion": "success"}
        for index in range(23)
    ]
    for records, accepted in (
        (qualified, True),
        (qualified[:-1], False),
        ([{**qualified[0], "conclusion": "failure"}, *qualified[1:]], False),
        ([{**qualified[0], "conclusion": "cancelled"}, *qualified[1:]], False),
    ):
        result = subprocess.run(
            ["jq", "-e", job_filter],
            input=json.dumps({"jobs": records}),
            text=True,
            capture_output=True,
            check=False,
        )
        assert (result.returncode == 0) is accepted
    checkout = next(
        step for step in steps if "actions/checkout@" in step.get("uses", "")
    )
    assert checkout["with"]["ref"] == "${{ steps.source.outputs.sha }}"
    assert checkout["with"]["fetch-depth"] == 0
    validator = next(
        step for step in steps if step.get("name") == "Use current artifact validator"
    )
    assert validator["env"] == {"VALIDATOR_SHA": "${{ github.sha }}"}
    assert (
        'git show "$VALIDATOR_SHA:tests_rust/test_distribution.py"' in validator["run"]
    )
    assert steps.index(validator) < names.index("Validate exact artifact fan-out")
    for step in steps:
        if "actions/download-artifact@" in step.get("uses", ""):
            assert step["with"]["run-id"] == "${{ steps.source.outputs.run }}"
    assert '--source-commit "$SOURCE_SHA"' in steps[-2]["run"]


def test_publish_workflow_requires_explicit_protected_publication() -> None:
    workflow = load_workflow("publish.yml")
    jobs = workflow["jobs"]
    assert set(jobs) == {
        "sdist",
        "wheels",
        "manifest",
        "publication-gates",
        "pypi",
        "crates",
    }
    assert jobs["wheels"]["uses"] == "./.github/workflows/wheels.yml"
    sdist_steps = jobs["sdist"]["steps"]
    sdist_by_name = {step.get("name"): step for step in sdist_steps}
    sdist_names = [step.get("name") for step in sdist_steps]
    assert sdist_by_name["Install maturin"]["run"] == (
        'python -m pip install "maturin==1.15.0"'
    )
    assert "--verify-sdist" in sdist_by_name["Verify exact sdist contents"]["run"]
    assert "--source-commit" in sdist_by_name["Verify exact sdist contents"]["run"]
    sdist_install = sdist_by_name["Install sdist and explicit test dependencies"]["run"]
    assert "pytest-httpbin==2.1.0" in sdist_install
    assert "-e ." not in sdist_install and "--editable" not in sdist_install
    assert sdist_names.index("Build sdist") < sdist_names.index(
        "Check out frozen Python oracle"
    )
    assert (
        sdist_by_name["Check out frozen Python oracle"]["with"]["ref"]
        == FROZEN_ORACLE_COMMIT
    )
    assert (
        sdist_by_name["Run installed artifact suite once"]["run"].count(
            "--installed-suite"
        )
        == 1
    )
    manifest = jobs["manifest"]
    assert set(manifest["needs"]) == {"sdist", "wheels"}
    manifest_by_name = {step.get("name"): step for step in manifest["steps"]}
    runs = "\n".join(str(step.get("run", "")) for step in manifest["steps"])
    assert "--verify-manifest" in runs
    assert "--source-commit" in runs
    assert "--matrix-result" in runs
    assert "--artifact-metadata" in runs
    assert "--verify-release-set" in runs
    assert (
        "actions/runs/$SOURCE_RUN/artifacts?per_page=100"
        in manifest_by_name["Fetch GitHub artifact metadata"]["run"]
    )
    assert manifest["runs-on"] == "namespace-profile-puneet-chandna"
    assert manifest["steps"][-2]["name"] == "Verify complete release set"
    release_upload = manifest["steps"][-1]
    assert release_upload["name"] == "Upload complete release set"
    assert release_upload["uses"] == (
        "actions/upload-artifact@bbbca2ddaa5d8feaa63e36b76fdaad77386f024f"
    )
    assert "if" not in release_upload
    assert release_upload["with"] == {
        "name": "release-set",
        "path": "dist/",
        "if-no-files-found": "error",
        "retention-days": 30,
    }
    assert (
        sum(
            "upload-artifact" in str(step.get("uses", "")) for step in manifest["steps"]
        )
        == 1
    )
    triggers = workflow.get("on", workflow.get(True))
    assert set(triggers) == {"workflow_dispatch"}
    inputs = triggers["workflow_dispatch"]["inputs"]
    assert set(inputs) == {
        "artifact_run_id",
        "publish_pypi",
        "publish_crates",
        "source_run_id",
        "performance_run_id",
    }
    for flag in ("publish_pypi", "publish_crates"):
        assert inputs[flag]["type"] == "boolean" and inputs[flag]["default"] is False
    assert workflow["concurrency"] == {
        "group": "release-artifact-validation-${{ github.ref }}",
        "cancel-in-progress": False,
    }
    assert workflow["permissions"] == {"contents": "read"}
    for job in (
        jobs[name] for name in ("sdist", "wheels", "manifest", "publication-gates")
    ):
        assert "environment" not in job
        job_permissions = job.get("permissions") or {}
        assert isinstance(job_permissions, dict)
        assert "id-token" not in job_permissions
        assert set(job_permissions.values()) <= {"read"}
    workflow_text = (ROOT / ".github/workflows/publish.yml").read_text()
    lowered = workflow_text.lower()
    for forbidden in (
        "write-all",
        "maturin-action",
        "test.pypi.org",
        "twine upload",
        "maturin publish",
        "pip upload",
        "gh release upload",
        "gh release create",
        "tags:",
    ):
        assert forbidden not in lowered
    assert (
        jobs["publication-gates"]["if"]
        == "${{ inputs.publish_pypi || inputs.publish_crates }}"
    )
    assert jobs["publication-gates"]["needs"] == "manifest"
    for name, flag, environment in (
        ("pypi", "publish_pypi", "pypi"),
        ("crates", "publish_crates", "crates-io"),
    ):
        job = jobs[name]
        assert job["if"] == "${{ inputs." + flag + " }}"
        assert set(job["needs"]) == {"manifest", "publication-gates"}
        assert job["environment"]["name"] == environment
        checkout = next(
            step for step in job["steps"] if "actions/checkout@" in step.get("uses", "")
        )
        assert checkout["with"]["ref"] == "${{ needs.manifest.outputs.source_sha }}"
        assert checkout["with"]["persist-credentials"] is False
    assert jobs["pypi"]["permissions"] == {"contents": "read", "id-token": "write"}
    assert jobs["crates"]["permissions"] == {"contents": "read"}
    assert (
        jobs["pypi"]["steps"][-1]["uses"]
        == "pypa/gh-action-pypi-publish@dc37677b2e1c63e2034f94d8a5b11f265b73ba33"
    )
    assert jobs["pypi"]["steps"][-1]["with"] == {"packages-dir": "packages/"}
    assert "--verify-release-set" in jobs["pypi"]["steps"][-2]["run"]
    assert "--dry-run" in jobs["crates"]["steps"][-2]["run"]
    assert jobs["crates"]["steps"][-1]["env"] == {
        "CARGO_REGISTRY_TOKEN": "${{ secrets.CRATES_IO_API_TOKEN }}"
    }
    assert (
        "cargo publish -p requests-native --locked"
        in jobs["crates"]["steps"][-1]["run"]
    )


def test_publication_preflight_rejects_unqualified_sources_and_unprotected_environments(
    tmp_path: Path,
) -> None:
    for workflow in ("publish.yml", "publish-crate.yml"):
        trial = tmp_path / workflow
        trial.mkdir()
        _check_publication_preflight(trial, workflow)


def _check_publication_preflight(tmp_path: Path, workflow: str) -> None:
    core = workflow == "publish-crate.yml"
    job = "qualify" if core else "publication-gates"
    script = load_workflow(workflow)["jobs"][job]["steps"][0]["run"]
    gh = tmp_path / "gh"
    gh.write_text(
        "#!" + sys.executable + "\nimport json, os, sys\n"
        "print(json.dumps(json.loads(os.environ['FAKE_GITHUB'])[sys.argv[2]]))\n"
    )
    gh.chmod(0o755)
    repo = "/repos/puneet-chandna/requests-native"
    sha = "a" * 40
    driver = "d" * 40 if core else sha
    protected_environment = "crates-io" if core else "pypi"
    source = {
        "head_repository": {"full_name": "puneet-chandna/requests-native"},
        "head_sha": sha,
        "head_branch": "main",
        "path": ".github/workflows/run-tests.yml",
        "event": "push",
        "status": "completed",
        "conclusion": "success",
    }
    environment = {
        "can_admins_bypass": False,
        "protection_rules": [
            {
                "type": "required_reviewers",
                "reviewers": [
                    {
                        "type": "User",
                        "reviewer": {"login": "puneet-chandna", "id": 121252460},
                    }
                ],
            }
        ],
        "deployment_branch_policy": {
            "protected_branches": False,
            "custom_branch_policies": True,
        },
    }
    original = {
        repo + "/actions/runs/101": source,
        repo + "/actions/runs/102": {
            **source,
            "head_sha": driver,
            "path": ".github/workflows/evaluate.yml",
            "event": "workflow_dispatch",
        },
    }
    for name in ("pypi", "crates-io"):
        original[repo + "/environments/" + name] = environment
        original[repo + "/environments/" + name + "/deployment-branch-policies"] = {
            "branch_policies": [{"name": "main", "type": "branch"}]
        }
    env = {
        **os.environ,
        "PATH": str(tmp_path) + os.pathsep + os.environ["PATH"],
        "GITHUB_REPOSITORY": "puneet-chandna/requests-native",
        "GITHUB_REF": "refs/heads/main",
        "GITHUB_SHA": driver,
        "DRIVER_SHA": driver,
        "SOURCE_SHA": sha,
        "SOURCE_RUN": "101",
        "PERFORMANCE_RUN": "102",
        "PUBLISH_PYPI": "true",
        "PUBLISH_CRATES": "true",
    }
    for change in (
        "valid",
        "source-sha",
        "performance-failure",
        "unreviewed",
        "wildcard-branch",
        "missing-environment",
        "beta-tag",
        "different-driver",
        "wrong-workflow",
        "fork-source",
        "pull-request-event",
        "input-injection",
    ):
        if core and change == "different-driver":
            continue
        records = copy.deepcopy(original)
        trial = dict(env)
        if change == "source-sha":
            records[repo + "/actions/runs/101"]["head_sha"] = "b" * 40
        elif change == "performance-failure":
            records[repo + "/actions/runs/101" if core else repo + "/actions/runs/102"][
                "conclusion"
            ] = "failure"
        elif change == "unreviewed":
            records[repo + "/environments/" + protected_environment][
                "protection_rules"
            ] = []
        elif change == "wildcard-branch":
            records[
                repo
                + "/environments/"
                + protected_environment
                + "/deployment-branch-policies"
            ]["branch_policies"][0]["name"] = "*"
        elif change == "missing-environment":
            del records[repo + "/environments/" + protected_environment]
        elif change == "beta-tag":
            trial["GITHUB_REF"] = "refs/tags/v1.0.0-beta"
        elif change == "different-driver":
            records[repo + "/actions/runs/102"]["head_sha"] = "e" * 40
        elif change == "wrong-workflow":
            records[repo + "/actions/runs/101"]["path"] = ".github/workflows/lint.yml"
        elif change == "fork-source":
            records[repo + "/actions/runs/101"]["head_repository"]["full_name"] = (
                "other/fork"
            )
        elif change == "pull-request-event":
            records[repo + "/actions/runs/101" if core else repo + "/actions/runs/102"][
                "event"
            ] = "pull_request"
        elif change == "input-injection":
            trial["SOURCE_RUN"] = "101; true"
        trial["FAKE_GITHUB"] = json.dumps(records)
        result = subprocess.run(
            ["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", script],
            env=trial,
            text=True,
            capture_output=True,
        )
        assert (result.returncode == 0) is (change == "valid"), (change, result.stderr)


def test_evaluation_workflow_requires_immutable_candidate_in_driver_ancestry(
    tmp_path: Path,
) -> None:
    workflow = load_workflow("evaluate.yml")
    inputs = workflow[True]["workflow_dispatch"]["inputs"]
    assert (
        inputs["scope"]["options"] == ["full", "core"]
        and inputs["scope"]["default"] == "full"
    )
    step = next(
        step
        for step in workflow["jobs"]["evaluate"]["steps"]
        if step.get("name") == "Evaluate paired revisions"
    )
    script = (
        step["run"].split("          mode=--gate", 1)[0]
        if "          mode=--gate" in step["run"]
        else step["run"].split("mode=--gate", 1)[0]
    )
    env = {
        **os.environ,
        "GIT_AUTHOR_NAME": "Qualification test",
        "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
        "GIT_COMMITTER_NAME": "Qualification test",
        "GIT_COMMITTER_EMAIL": "fixture@example.invalid",
    }

    def git(*arguments):
        return subprocess.check_output(
            ["git", *arguments], cwd=tmp_path, env=env, text=True
        ).strip()

    git("init", "--quiet")
    git("commit", "--allow-empty", "--quiet", "-m", "candidate")
    candidate = git("rev-parse", "HEAD")
    git("commit", "--allow-empty", "--quiet", "-m", "driver")
    driver = git("rev-parse", "HEAD")
    divergent = git(
        "commit-tree", "HEAD^{tree}", "-p", candidate, "-m", "not in main ancestry"
    )
    original = {
        **env,
        "SCOPE": "core",
        "CANDIDATE": candidate,
        "DRIVER_SHA": driver,
        "GITHUB_REPOSITORY": "puneet-chandna/requests-native",
        "GITHUB_REF": "refs/heads/main",
    }
    for change in (
        "valid",
        "non-ancestor",
        "unknown-sha",
        "input-injection",
        "beta-tag",
        "fork",
        "scope",
        "wrong-driver",
    ):
        trial = dict(original)
        if change == "non-ancestor":
            trial["CANDIDATE"] = divergent
        elif change == "unknown-sha":
            trial["CANDIDATE"] = "b" * 40
        elif change == "input-injection":
            trial["CANDIDATE"] = candidate + "; true"
        elif change == "beta-tag":
            trial["GITHUB_REF"] = "refs/tags/v1.0.0-beta"
        elif change == "fork":
            trial["GITHUB_REPOSITORY"] = "other/fork"
        elif change == "scope":
            trial["SCOPE"] = "partial"
        elif change == "wrong-driver":
            trial["DRIVER_SHA"] = candidate
        result = subprocess.run(
            ["bash", "-eo", "pipefail", "-c", script],
            cwd=tmp_path,
            env=trial,
            capture_output=True,
            text=True,
        )
        assert (result.returncode == 0) is (change == "valid"), (change, result.stderr)


def test_core_upload_rejects_changed_digest_driver_and_scope_before_token_exposure(
    tmp_path: Path,
) -> None:
    job = load_workflow("publish-crate.yml")["jobs"]["publish"]
    script = next(
        step["run"]
        for step in job["steps"]
        if step.get("name") == "Verify qualified bytes before token exposure"
    )
    qualified = tmp_path / "qualified-core"
    qualified.mkdir()
    archive = qualified / "requests-native-1.0.0.crate"
    archive.write_bytes(b"qualified archive bytes")
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    sha = "c1087413e54b7817a05d4080c3aaeca8e5c27db0"
    driver = "d" * 40
    original = {
        "source_sha": sha,
        "sha256": digest,
        "filename": archive.name,
        "rust_toolchain": "1.98.1",
        "evaluator_commit": driver,
        "qualification_scope": "core",
        "evidence_origin": "local",
        "evidence_archive_sha256": "f" * 64,
        "evidence_commit": "e" * 40,
        "qualification_run_id": "303",
    }
    tools = tmp_path / "bin"
    tools.mkdir()
    (tools / "git").write_text(
        '#!/bin/sh\ncase "$1" in rev-parse) echo '
        + sha
        + ";; status) :;; show) echo 1;; *) exit 1;; esac\n"
    )
    (tools / "cargo").write_text(
        "#!"
        + sys.executable
        + "\nimport os, pathlib, shutil\np = pathlib.Path(os.environ['CARGO_TARGET_DIR']) / 'package' / 'requests-native-1.0.0.crate'\np.parent.mkdir(parents=True, exist_ok=True)\nshutil.copyfile('qualified-core/requests-native-1.0.0.crate', p)\npathlib.Path('cargo-entered').touch()\n"
    )
    for tool in tools.iterdir():
        tool.chmod(0o755)
    env = {
        **os.environ,
        "PATH": str(tools) + os.pathsep + os.environ["PATH"],
        "SOURCE_SHA": sha,
        "DRIVER_SHA": driver,
        "QUALIFIED_SHA256": digest,
        "CORE_SHA256": digest,
        "EVIDENCE_SHA256": "f" * 64,
        "GITHUB_SHA": "e" * 40,
        "GITHUB_RUN_ID": "303",
        "CARGO_TARGET_DIR": str(tmp_path / "target"),
    }
    for change in (
        "valid",
        "source",
        "driver",
        "scope",
        "digest",
        "archive",
        "filename",
        "toolchain",
        "origin",
        "evidence",
        "commit",
        "run",
    ):
        manifest = dict(original)
        archive.write_bytes(b"qualified archive bytes")
        if change == "source":
            manifest["source_sha"] = "b" * 40
        elif change == "driver":
            manifest["evaluator_commit"] = "e" * 40
        elif change == "scope":
            manifest["qualification_scope"] = "full"
        elif change == "digest":
            manifest["sha256"] = "b" * 64
        elif change == "archive":
            archive.write_bytes(b"changed archive bytes")
        elif change == "filename":
            manifest["filename"] = "other.crate"
        elif change == "toolchain":
            manifest["rust_toolchain"] = "stable"
        elif change == "origin":
            manifest["evidence_origin"] = "ci"
        elif change == "evidence":
            manifest["evidence_archive_sha256"] = "b" * 64
        elif change == "commit":
            manifest["evidence_commit"] = "b" * 40
        elif change == "run":
            manifest["qualification_run_id"] = "404"
        (qualified / "manifest.json").write_text(json.dumps(manifest))
        marker = tmp_path / "cargo-entered"
        marker.unlink(missing_ok=True)
        result = subprocess.run(
            ["bash", "-eo", "pipefail", "-c", script],
            cwd=tmp_path,
            env=env,
            capture_output=True,
            text=True,
        )
        assert (result.returncode == 0) is (change == "valid"), (change, result.stderr)
        assert marker.exists() is (change == "valid"), (
            "Invalid handoff must fail before Cargo or token exposure"
        )


def test_local_core_evidence_handoff_rejects_archive_tampering_and_bad_ancestry(
    tmp_path: Path,
) -> None:
    workflow = load_workflow("publish-crate.yml")
    step = next(
        step
        for step in workflow["jobs"]["qualify"]["steps"]
        if step.get("name")
        == "Verify and extract the approved local evidence from main"
    )
    names = {"comparison.json", "local-origin.json"} | {
        f"pair-{pair:02}-{side}.json"
        for pair in range(1, 6)
        for side in ("base", "candidate")
    }
    tools = tmp_path / "bin"
    tools.mkdir()
    git = tools / "git"
    git.write_text(
        "#!"
        + sys.executable
        + "\nimport os,sys\na=sys.argv[1:]\nif a==['rev-parse','HEAD']: print(os.environ['DRIVER_SHA'])\nelif a==['merge-base','--is-ancestor',os.environ['DRIVER_SHA'],os.environ['GITHUB_SHA']]: sys.exit(1 if os.environ['FAIL_ANCESTRY']=='true' else 0)\nelif a==['show',os.environ['GITHUB_SHA']+':'+os.environ['EVIDENCE_PATH']]: sys.stdout.buffer.write(open(os.environ['TEST_ARCHIVE'],'rb').read())\nelse: sys.exit(2)\n"
    )
    git.chmod(0o755)
    (tools / "python").symlink_to(sys.executable)
    for change in (
        "valid",
        "hash",
        "size",
        "missing",
        "extra",
        "duplicate",
        "link",
        "traversal",
        "large-member",
        "ancestry",
    ):
        trial = tmp_path / change
        trial.mkdir()
        archive = trial / "input.tar.gz"
        with tarfile.open(archive, "w:gz") as data:
            selected = sorted(names)
            if change == "missing":
                selected.pop()
            if change == "extra":
                selected.append("unexpected.json")
            if change == "duplicate":
                selected.append("comparison.json")
            if change == "traversal":
                selected[0] = "../comparison.json"
            for index, name in enumerate(selected):
                member = tarfile.TarInfo(name)
                content = b"{}"
                if change == "large-member" and index == 0:
                    content = b"x" * 3_000_001
                if change == "link" and index == 0:
                    member.type = tarfile.SYMTYPE
                    member.linkname = "outside"
                    data.addfile(member)
                else:
                    member.size = len(content)
                    data.addfile(member, io.BytesIO(content))
        env = {
            **os.environ,
            **workflow["env"],
            "PATH": str(tools) + os.pathsep + os.environ["PATH"],
            "GITHUB_SHA": "e" * 40,
            "RUNNER_TEMP": str(trial),
            "TEST_ARCHIVE": str(archive),
            "FAIL_ANCESTRY": "true" if change == "ancestry" else "false",
            "EVIDENCE_BYTES": str(archive.stat().st_size),
            "EVIDENCE_SHA256": hashlib.sha256(archive.read_bytes()).hexdigest(),
        }
        if change == "hash":
            env["EVIDENCE_SHA256"] = "b" * 64
        if change == "size":
            env["EVIDENCE_BYTES"] = str(archive.stat().st_size + 1)
        result = subprocess.run(
            ["bash", "-eo", "pipefail", "-c", step["run"]],
            cwd=trial,
            env=env,
            text=True,
            capture_output=True,
        )
        assert (result.returncode == 0) is (change == "valid"), (change, result.stderr)
        assert (trial / "performance-evidence").exists() is (change == "valid")


def test_core_publication_separates_source_driver_and_protected_token() -> None:
    workflow = load_workflow("publish-crate.yml")
    assert workflow["env"]["SOURCE_SHA"] == "c1087413e54b7817a05d4080c3aaeca8e5c27db0"
    assert workflow["env"]["DRIVER_SHA"] == "b51b43005239ed1be632b7f570daa2f991860e49"
    assert (
        workflow["env"]["EVIDENCE_SHA256"]
        == "fafe8c5c0b5075485617058481d2efd0b1792d0f66b8d62658f0edd023ee42bf"
    )
    assert workflow["env"]["EVIDENCE_BYTES"] == "5733313"
    assert (
        workflow["env"]["CORE_SHA256"]
        == "43170f424e6ec6c63939367d7680dde58a28a2fbf81f434daecf825bc78b1cbf"
    )
    assert "performance_run_id" not in workflow[True]["workflow_dispatch"]["inputs"]
    assert workflow["env"]["RUSTUP_TOOLCHAIN"] == "1.98.1"
    assert workflow[True]["workflow_dispatch"]["inputs"]["publish"]["default"] is False
    assert workflow["concurrency"]["cancel-in-progress"] is False
    jobs = workflow["jobs"]
    assert set(jobs) == {"qualify", "publish"}
    checkouts = [
        step for step in jobs["qualify"]["steps"] if "checkout@" in step.get("uses", "")
    ]
    assert checkouts[0]["with"]["ref"] == "${{ env.DRIVER_SHA }}"
    assert checkouts[0]["with"]["fetch-depth"] == 0
    assert checkouts[1]["with"] == {
        "ref": "${{ env.SOURCE_SHA }}",
        "path": "core-source",
        "persist-credentials": False,
    }
    assert jobs["publish"]["needs"] == "qualify"
    assert jobs["publish"]["environment"]["name"] == "crates-io"
    for job in jobs.values():
        assert job["runs-on"] == "namespace-profile-puneet-chandna"
        steps = job["steps"]
        installs = [
            index
            for index, step in enumerate(steps)
            if step.get("run")
            == 'rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal'
        ]
        assert len(installs) == 1
        assert installs[0] < next(
            index for index, step in enumerate(steps) if "cargo " in step.get("run", "")
        )
        assert "CRATES_IO_API_TOKEN" not in str(steps[installs[0]])
        assert all(
            step["with"]["persist-credentials"] is False
            for step in job["steps"]
            if "checkout@" in step.get("uses", "")
        )
    secrets = [
        step
        for job in jobs.values()
        for step in job["steps"]
        if "CRATES_IO_API_TOKEN" in str(step)
    ]
    assert (
        len(secrets) == 1 and secrets[0]["name"] == "Publish the qualified core crate"
    )
    assert "--no-verify" in secrets[0]["run"] and "cargo test" not in secrets[0]["run"]


def test_publication_performance_gate_rejects_a_different_baseline(
    tmp_path: Path,
) -> None:
    from benchmarks.evaluate import evaluator_digest

    step = load_workflow("publish.yml")["jobs"]["publication-gates"]["steps"][-1]
    script = step["run"].split("<<'PY'\n", 1)[1].rsplit("\nPY", 1)[0]
    for name in (
        "Cargo.toml",
        "crates/requests/Cargo.toml",
        "crates/requests-python/Cargo.toml",
    ):
        destination = tmp_path / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / name, destination)
    pin_first_stable_version(tmp_path / "Cargo.toml")
    evidence = tmp_path / "performance-evidence"
    evidence.mkdir()
    for side in ("base", "candidate"):
        (evidence / f"pair-01-{side}.json").write_text(
            json.dumps(
                {
                    "evaluator_sha256": evaluator_digest(),
                    "git": {"rewrite_commit": "b" * 40},
                }
            )
        )
    result = subprocess.run(
        [sys.executable, "-c", script],
        cwd=tmp_path,
        env={**os.environ, "PYTHONPATH": os.fspath(ROOT)},
        text=True,
        capture_output=True,
    )
    assert result.returncode != 0
    assert (
        "The first stable release must use the immutable beta baseline" in result.stderr
    )


def pin_first_stable_version(manifest: Path) -> None:
    """Give a trial checkout the version ``publish.yml`` is pinned to."""
    current = load_toml(ROOT / "Cargo.toml")["workspace"]["package"]["version"]
    text = manifest.read_text()
    assert text.count(f'version = "{current}"') == 1
    manifest.write_text(text.replace(f'version = "{current}"', 'version = "1.0.0"'))


def test_release_performance_acceptance_preserves_evidence_and_fails_closed(
    tmp_path: Path,
) -> None:
    for workflow in ("evaluate.yml", "publish.yml", "publish-crate.yml"):
        for change in (
            "passed",
            "inconclusive",
            "regression",
            "regression-with-control-drift",
            "incomplete",
            "cpu",
            "rss",
            "missing-case",
            "different-source",
            "different-evaluator",
            "altered-comparison",
            "smoke",
            "different-driver",
            "wrong-scope",
            "different-baseline",
            "origin",
            "origin-source",
            "origin-driver",
            "origin-scope",
            "origin-exit",
            "origin-counts",
            "origin-plan",
        ):
            if workflow == "publish.yml" and change in (
                "different-driver",
                "wrong-scope",
                "different-baseline",
            ):
                continue
            if workflow != "publish-crate.yml" and change.startswith("origin"):
                continue
            trial = tmp_path / workflow / change
            trial.mkdir(parents=True)
            _check_release_performance_acceptance(trial, workflow, change)


def _check_release_performance_acceptance(
    tmp_path: Path, workflow: str, change: str
) -> None:
    from benchmarks.evaluate import compare_pairs, evaluator_digest
    from benchmarks.test_evaluate import report

    jobs = load_workflow(workflow)["jobs"]
    scope = "core" if workflow == "publish-crate.yml" else "full"
    if workflow == "publish-crate.yml":
        step = next(
            step
            for step in jobs["qualify"]["steps"]
            if step.get("name")
            == "Recompute immutable-source performance qualification"
        )
        evidence = tmp_path / "performance-evidence"
    elif workflow == "publish.yml":
        step = jobs["publication-gates"]["steps"][-1]
        evidence = tmp_path / "performance-evidence"
    else:
        step = next(
            step
            for step in jobs["evaluate"]["steps"]
            if step.get("name") == "Evaluate paired revisions"
        )
        evidence = tmp_path / "target/performance-evidence"
    script = step["run"].split("<<'PY'\n", 1)[1].rsplit("\nPY", 1)[0]
    for name in (
        "Cargo.toml",
        "crates/requests/Cargo.toml",
        "crates/requests-python/Cargo.toml",
    ):
        destination = tmp_path / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / name, destination)
    pin_first_stable_version(tmp_path / "Cargo.toml")
    evidence.mkdir(parents=True)
    sha = "a" * 40
    pairs = [
        (report("2146b22ed25951a5483cbb13d69dc551f99ff352"), report(sha))
        for _ in range(4 if change == "incomplete" else 5)
    ]
    if change == "inconclusive":
        pairs[-1] = (pairs[-1][0], report(sha, 2.0))
    if change.startswith("regression"):
        pairs = [(base, report(sha, 1.4)) for base, _ in pairs]
    for pair in pairs:
        for document in pair:
            document["evaluator_sha256"] = evaluator_digest()
            document["evaluator_commit"] = "d" * 40
            document["config"]["qualification_scope"] = scope
            if scope == "core":
                document["config"]["surfaces"] = [
                    "python-oracle",
                    "rust-async",
                    "rust-blocking",
                ]
                document["results"] = [
                    row
                    for row in document["results"]
                    if row["surface"] != "python-rust"
                ]
                counts = {
                    "python-oracle": 500,
                    "python-rust": 100,
                    "rust-async": 3000,
                    "rust-blocking": 3000,
                }
                document["config"].update(
                    requests_per_surface=counts,
                    body_checksum="crc32",
                    warmup_per_worker=8,
                    small_bytes=128,
                    large_bytes=262144,
                    stream_chunk_bytes=16384,
                )
                for row in document["results"]:
                    row["requests"] = counts[row["surface"]]
                    row["latency_ns_samples"] *= row["requests"] // 100
            for row in document["results"]:
                if change == "cpu":
                    row["cpu_seconds"] = 0.0
                if change == "rss":
                    row["rss_scope"] = "process"
        if change == "regression-with-control-drift":
            for row in pair[1]["results"]:
                if row["surface"] == "python-oracle":
                    row["latency_ms"]["p95"] *= 2
    comparison = {
        **compare_pairs(pairs, gate=True, scope=scope),
        "smoke_only": change == "smoke",
    }
    if scope == "core":
        from collections import Counter

        config = pairs[0][0]["config"]
        counts = Counter(metric["status"] for metric in comparison["metrics"])
        origin = {
            "schema_version": 1,
            "evidence_origin": "local",
            "source_commit": sha,
            "baseline_commit": "2146b22ed25951a5483cbb13d69dc551f99ff352",
            "evaluator_commit": "d" * 40,
            "evaluator_sha256": evaluator_digest(),
            "qualification_scope": "core",
            "pairs": 5,
            "cases_per_report": 48,
            "machine": pairs[0][0]["machine"],
            "toolchains": pairs[0][0]["toolchains"],
            "statistical_status": comparison["status"],
            "final_exit_code": 0 if comparison["status"] == "passed" else 1,
            "insufficient_release_evidence": comparison[
                "insufficient_release_evidence"
            ],
            "oracle_control_unstable": comparison["oracle_control_unstable"],
            "metric_status_counts": {
                status: counts[status]
                for status in ("passed", "inconclusive", "regression")
            },
            "fixed_plan": {
                key: config[key]
                for key in (
                    "body_checksum",
                    "concurrency_levels",
                    "warmup_per_worker",
                    "small_bytes",
                    "large_bytes",
                    "stream_chunk_bytes",
                    "requests_per_surface",
                )
            },
        }
        origin["fixed_plan"]["requests_per_surface"] = {
            surface: config["requests_per_surface"][surface]
            for surface in config["surfaces"]
        }
        origin["fixed_plan"].update(
            adaptive_retries=0,
            budget_percent=20.0,
            bootstrap_confidence_percent=95,
            offline_locked_builds=True,
            case_timeout_seconds=120.0,
            requests_per_case_default=100,
        )
        if change == "origin":
            origin["evidence_origin"] = "ci"
        elif change == "origin-source":
            origin["source_commit"] = "b" * 40
        elif change == "origin-driver":
            origin["evaluator_commit"] = "e" * 40
        elif change == "origin-scope":
            origin["qualification_scope"] = "full"
        elif change == "origin-exit":
            origin["final_exit_code"] = 7
        elif change == "origin-counts":
            origin["metric_status_counts"]["passed"] = 999
        elif change == "origin-plan":
            origin["fixed_plan"]["adaptive_retries"] = 1
        (evidence / "local-origin.json").write_text(json.dumps(origin))
    if change == "missing-case":
        pairs[-1][1]["results"].pop()
    if change == "different-source":
        for _, candidate in pairs:
            candidate["git"]["rewrite_commit"] = "b" * 40
    if change == "different-evaluator":
        for pair in pairs:
            for document in pair:
                document["evaluator_sha256"] = "b" * 64
    if change == "different-driver":
        for pair in pairs:
            for document in pair:
                document["evaluator_commit"] = "e" * 40
    if change == "wrong-scope":
        for pair in pairs:
            for document in pair:
                document["config"]["qualification_scope"] = (
                    "core" if scope == "full" else "full"
                )
    if change == "different-baseline":
        for base, _ in pairs:
            base["git"]["rewrite_commit"] = "b" * 40
    if change == "altered-comparison":
        comparison["metrics"][0]["median_cost_ratio"] = 0.5
    for index, pair in enumerate(pairs, 1):
        for side, document in zip(("base", "candidate"), pair):
            (evidence / f"pair-{index:02}-{side}.json").write_text(json.dumps(document))
    comparison_path = evidence / "comparison.json"
    comparison_path.write_text(json.dumps(comparison))
    original = comparison_path.read_bytes()
    result = subprocess.run(
        [sys.executable, "-c", script],
        cwd=tmp_path,
        env={
            **os.environ,
            "PYTHONPATH": os.fspath(ROOT),
            "SOURCE_SHA": sha,
            "CANDIDATE": sha,
            "DRIVER_SHA": "d" * 40,
            "SCOPE": scope,
            "EVALUATOR_SHA256": evaluator_digest(),
            "EVALUATION_EXIT": "1" if change == "inconclusive" else "0",
        },
        text=True,
        capture_output=True,
    )
    assert (result.returncode == 0) is (change in ("passed", "inconclusive")), (
        change,
        result.stderr,
    )
    assert ("::warning::" in result.stdout) is (change == "inconclusive")
    assert comparison_path.read_bytes() == original


def test_public_project_identity_is_derivative_and_registry_safe() -> None:
    public_files = [
        ROOT / "README.md",
        ROOT / "NOTICE",
        ROOT / ".github/CONTRIBUTING.md",
        ROOT / ".github/CODE_OF_CONDUCT.md",
        ROOT / ".github/SECURITY.md",
        ROOT / "docs/index.rst",
        ROOT / "docs/dev/contributing.rst",
        ROOT / "docs/community/support.rst",
        ROOT / "docs/community/vulnerabilities.rst",
        ROOT / "docs/community/release-process.rst",
        ROOT / "docs/user/install.rst",
        ROOT / "scripts/generate_third_party_notices.py",
        ROOT / "src/requests/__init__.py",
        ROOT / "src/requests/adapters.py",
        ROOT / "src/requests/models.py",
        ROOT / "src/requests/sessions.py",
    ]
    combined = "\n".join(path.read_text() for path in public_files)
    assert "Requests Native" in combined
    assert "Requests Rust" not in combined
    assert "https://github.com/puneet-chandna/requests-native" in combined
    assert "unofficial" in combined.lower()
    assert "not published to PyPI" in combined
    assert "github.com/psf/requests/security/advisories/new" not in combined
    assert "python.org/psf/sponsorship" not in combined
    assert not (ROOT / ".github/FUNDING.yml").exists()
    assert not (ROOT / ".github/ISSUE_TEMPLATE.md").exists()
    assert not (ROOT / ".github/workflows/close-issues.yml").exists()
    assert not (ROOT / ".github/workflows/lock-issues.yml").exists()
    makefile = (ROOT / "Makefile").read_text()
    assert ".publishenv" not in makefile
    assert "twine" not in makefile
    assert "publish:" not in makefile

    security = (ROOT / ".github/SECURITY.md").read_text()
    conduct = (ROOT / ".github/CODE_OF_CONDUCT.md").read_text()
    release = (ROOT / "docs/community/release-process.rst").read_text()
    security_flat = " ".join(security.split())
    conduct_flat = " ".join(conduct.split())
    release_flat = " ".join(release.split())
    assert "private through the" not in conduct
    assert "profile as a private fallback" not in security
    assert "when available" in security_flat
    assert "If private reporting is unavailable" in security_flat
    assert "already-agreed private channel" in security_flat
    assert "without disclosing vulnerability details" in security_flat
    assert "Report a vulnerability" in security_flat
    assert "prefix the report title with `Conduct:`" in conduct_flat
    assert "private vulnerability reporting" in release_flat


def canonical_legal_bytes(source_commit: str) -> dict[str, bytes]:
    if source_commit == "WORKTREE":
        return {name: (ROOT / name).read_bytes() for name in LEGAL_FILES}
    return {
        name: subprocess.run(
            ["git", "show", f"{source_commit}:{name}"],
            cwd=ROOT,
            check=True,
            capture_output=True,
        ).stdout
        for name in LEGAL_FILES
    }


def _archive_member_name(name: str) -> tuple[str, bool]:
    is_directory = name.endswith("/")
    normalized = name[:-1] if is_directory else name
    if (
        not normalized
        or "\\" in normalized
        or normalized.startswith("/")
        or re.match(r"^[A-Za-z]:", normalized)
        or any(part in {"", ".", ".."} for part in normalized.split("/"))
    ):
        raise ValueError(f"unsafe archive member name: {name!r}")
    return normalized, is_directory


def _expected_archive_directories(files: set[str]) -> set[str]:
    directories = set()
    for filename in files:
        parts = filename.split("/")[:-1]
        for length in range(1, len(parts) + 1):
            directories.add("/".join(parts[:length]))
    return directories


@functools.lru_cache(maxsize=1)
def _detected_private_path_spellings() -> tuple[bytes, ...]:
    from scripts import build_release_wheel as release_wheel

    roots = {
        ROOT,
        Path.home(),
        Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")),
        ROOT / "target",
    }
    for name in (
        "TMPDIR",
        "TEMP",
        "TMP",
        "RUNNER_TEMP",
        "RUNNER_TOOL_CACHE",
        "GITHUB_WORKSPACE",
        "CARGO_TARGET_DIR",
    ):
        if os.environ.get(name) and not (
            name in {"TMPDIR", "TEMP", "TMP"}
            and release_wheel.is_generic_temp_namespace(os.environ[name])
        ):
            roots.add(Path(os.environ[name]))
    sysroot = subprocess.run(
        ["rustc", "--print", "sysroot"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    ).stdout.strip()
    roots.add(Path(sysroot))
    spellings = set()
    for root in roots:
        expanded = root.expanduser()
        if not expanded.is_absolute():
            expanded = ROOT / expanded
        for variant in {expanded.absolute(), expanded.resolve(strict=False)}:
            spellings.update(release_wheel.path_spellings(variant))
    return tuple(
        needle
        for spelling in sorted(spellings, key=lambda item: (len(item), item))
        if spelling
        for needle in release_wheel.encoded_path_needles(spelling)
    )


def _reject_private_path_bytes(name: str, content: bytes) -> None:
    if any(spelling in content for spelling in _detected_private_path_spellings()):
        raise ValueError(f"archive member contains a private build path: {name}")


def _record_digest(content: bytes) -> str:
    digest = base64.urlsafe_b64encode(hashlib.sha256(content).digest())
    return "sha256=" + digest.rstrip(b"=").decode("ascii")


def _verify_wheel_record(contents: dict[str, bytes], record_name: str) -> None:
    try:
        rows = list(csv.reader(io.StringIO(contents[record_name].decode("utf-8"))))
    except (KeyError, UnicodeDecodeError, csv.Error) as error:
        raise ValueError("wheel RECORD is missing or invalid") from error
    if any(len(row) != 3 for row in rows):
        raise ValueError("wheel RECORD row has the wrong shape")
    records = {row[0]: (row[1], row[2]) for row in rows}
    if len(records) != len(rows) or set(records) != set(contents):
        raise ValueError("wheel RECORD inventory mismatch")
    for name, content in contents.items():
        digest, size = records[name]
        if name == record_name:
            if digest or size:
                raise ValueError("wheel RECORD must not hash itself")
        elif digest != _record_digest(content) or size != str(len(content)):
            raise ValueError(f"wheel RECORD hash or size mismatch: {name}")


@functools.lru_cache(maxsize=1)
def _expected_release_sbom() -> bytes:
    from scripts import generate_release_sbom as release_sbom

    return release_sbom.render_sbom(release_sbom.cargo_metadata(offline=True))


def verify_wheel(wheel: Path, source_commit: str) -> None:
    legal = canonical_legal_bytes(source_commit)
    with zipfile.ZipFile(wheel) as archive:
        file_members = []
        directory_members = set()
        seen_members = set()
        for member in archive.infolist():
            name, is_directory = _archive_member_name(member.filename)
            if name in seen_members:
                raise ValueError(f"duplicate normalized archive member: {name}")
            seen_members.add(name)
            file_type = stat.S_IFMT(member.external_attr >> 16)
            if is_directory:
                if file_type not in {0, stat.S_IFDIR}:
                    raise ValueError(f"non-directory wheel member: {member.filename}")
                directory_members.add(name)
            else:
                if file_type not in {0, stat.S_IFREG}:
                    raise ValueError(f"non-regular wheel member: {member.filename}")
                file_members.append(name)

        metadata_name = f"{ARTIFACT_STEM}.dist-info/METADATA"
        expected_python = {
            path.removeprefix("src/")
            for path in EXPECTED_PYTHON_MEMBERS
            if path.endswith(".py")
        }
        assert len(expected_python) == 20
        extension = [
            name
            for name in file_members
            if re.fullmatch(r"requests/_requests_rust.*\.(so|pyd|dylib)", name)
        ]
        if len(extension) != 1:
            raise ValueError("wheel must contain exactly one native extension")
        dist_info = f"{ARTIFACT_STEM}.dist-info/"
        sbom_name = f"{dist_info}sboms/{BINDING_CARGO_PACKAGE}.cyclonedx.json"
        expected_members = expected_python | {
            "requests/_requests_rust.pyi",
            "requests/py.typed",
            extension[0],
            f"{dist_info}METADATA",
            f"{dist_info}WHEEL",
            f"{dist_info}RECORD",
            *(f"{dist_info}licenses/{name}" for name in LEGAL_FILES),
            sbom_name,
        }
        if set(file_members) != expected_members:
            raise ValueError("wheel inventory does not match the canonical package")
        allowed_directories = _expected_archive_directories(expected_members)
        unexpected_directories = directory_members - allowed_directories
        if unexpected_directories:
            raise ValueError(
                f"unexpected wheel directory entries: {sorted(unexpected_directories)!r}"
            )
        contents = {name: archive.read(name) for name in file_members}
        for name, content in contents.items():
            _reject_private_path_bytes(name, content)
        metadata = email.parser.BytesParser().parsebytes(contents[metadata_name])
        for name in LEGAL_FILES:
            assert contents[f"{dist_info}licenses/{name}"] == legal[name]
        from scripts import generate_release_sbom as release_sbom

        expected_sbom = _expected_release_sbom()
        if contents[sbom_name] != expected_sbom:
            raise ValueError("wheel SBOM does not match the deterministic Cargo graph")
        sbom = json.loads(contents[sbom_name])
        release_sbom.validate_sbom(sbom)
        assert sbom["bomFormat"] == "CycloneDX"
        assert sbom["metadata"]["component"]["name"] == BINDING_CARGO_PACKAGE
        required_components = {
            (component["name"], component["version"])
            for component in sbom["components"]
            if component.get("scope") == "required"
            and component["name"] != CORE_CARGO_PACKAGE
        }
        notice_components = set(
            re.findall(
                rb"^----- BEGIN ([^ ]+) ([^ ]+) -----$",
                legal["NOTICE"],
                flags=re.MULTILINE,
            )
        )
        assert notice_components == {
            (name.encode(), version.encode()) for name, version in required_components
        }
        _verify_wheel_record(contents, f"{dist_info}RECORD")

    assert metadata["Name"] == PYTHON_DISTRIBUTION
    assert metadata["Version"] == PYTHON_DISTRIBUTION_VERSION
    assert metadata["Summary"] == (
        "Unofficial native Rust implementation of Requests with strict Python API "
        "compatibility."
    )
    assert metadata["Requires-Python"] == ">=3.10"
    assert metadata["License"] is None
    assert metadata["License-Expression"] is None
    assert metadata.get_all("License-File") == list(LEGAL_FILES)
    assert metadata["Author"] == "Puneet Chandna"
    assert metadata["Maintainer"] == "Puneet Chandna"
    assert metadata["Author-email"] is None
    assert metadata["Maintainer-email"] is None
    assert metadata.get_all("Classifier") == EXPECTED_CLASSIFIERS
    assert sorted(metadata.get_all("Project-URL")) == sorted(
        f"{name}, {url}" for name, url in EXPECTED_URLS.items()
    )
    assert set(metadata.get_all("Requires-Dist")) == {
        "charset-normalizer>=2,<4",
        "idna>=2.5,<4",
        "urllib3>=2.8,<3",
        "certifi>=2023.5.7",
        "pysocks>=1.5.6,!=1.5.7 ; extra == 'socks'",
        "chardet>=3.0.2,<8 ; extra == 'use-chardet-on-py3'",
    }
    assert set(metadata.get_all("Provides-Extra")) == {
        "security",
        "socks",
        "use_chardet_on_py3",
    }


def verify_sdist(sdist: Path, source_commit: str) -> None:
    legal = canonical_legal_bytes(source_commit)
    root = ARTIFACT_STEM
    expected_files = {f"{root}/{name}" for name in EXPECTED_SDIST_MEMBERS}
    allowed_directories = {root} | _expected_archive_directories(expected_files)
    with tarfile.open(sdist, "r:gz") as archive:
        members = {}
        seen_members = set()
        for member in archive.getmembers():
            name, name_is_directory = _archive_member_name(member.name)
            if name in seen_members:
                raise ValueError(f"duplicate normalized archive member: {name}")
            seen_members.add(name)
            if name != root and not name.startswith(f"{root}/"):
                raise ValueError(f"sdist root must be exactly {root}: {member.name}")
            if member.isdir():
                if name not in allowed_directories:
                    raise ValueError(f"unexpected sdist directory: {member.name}")
                continue
            if name_is_directory or not member.isfile():
                raise ValueError(f"non-regular sdist member: {member.name}")
            members[name] = member
        assert len(EXPECTED_SDIST_MEMBERS) == 89
        if set(members) != expected_files:
            raise ValueError("sdist inventory does not match the canonical source tree")
        contents = {}
        for name, member in members.items():
            stream = archive.extractfile(member)
            assert stream is not None
            contents[name] = stream.read()
            _reject_private_path_bytes(name, contents[name])
        for filename in LEGAL_FILES:
            assert contents[f"{root}/{filename}"] == legal[filename]
            assert contents[f"{root}/crates/requests/{filename}"] == legal[filename]
        metadata = email.parser.BytesParser().parsebytes(contents[f"{root}/PKG-INFO"])
        assert metadata["License"] is None
        assert metadata["License-Expression"] is None
        assert metadata.get_all("License-File") == list(LEGAL_FILES)


def test_built_wheel_and_sdist_have_complete_clean_inventory_and_metadata() -> None:
    wheel, sdist = artifact_paths()
    verify_wheel(wheel, VALIDATOR_SOURCE_COMMIT)
    verify_sdist(sdist, VALIDATOR_SOURCE_COMMIT)


def test_core_crate_archive_runs_its_unit_tests(tmp_path: Path) -> None:
    target = tmp_path / "package-target"
    subprocess.run(
        [
            "cargo",
            "package",
            "-p",
            CORE_CARGO_PACKAGE,
            "--locked",
            "--allow-dirty",
            "--no-verify",
            "--target-dir",
            os.fspath(target),
        ],
        cwd=ROOT,
        check=True,
    )
    version = load_toml(ROOT / "Cargo.toml")["workspace"]["package"]["version"]
    crate = target / "package" / f"{CORE_CARGO_PACKAGE}-{version}.crate"
    with tarfile.open(crate) as archive:
        archive.extractall(tmp_path / "extracted", filter="data")
    manifest = next((tmp_path / "extracted").glob("*/Cargo.toml"))
    subprocess.run(
        [
            "cargo",
            "test",
            "--manifest-path",
            os.fspath(manifest),
            "--lib",
            "--locked",
            "--target-dir",
            os.fspath(target),
        ],
        cwd=manifest.parent,
        check=True,
    )


def test_distribution_validator_cli_runs_outside_the_checkout(tmp_path: Path) -> None:
    wheel, _ = artifact_paths()
    environment = dict(os.environ)
    environment["RUSTUP_TOOLCHAIN"] = "stable"
    subprocess.run(
        [
            sys.executable,
            os.fspath(Path(__file__).resolve()),
            "--verify-wheel",
            os.fspath(wheel),
            "--source-commit",
            "WORKTREE",
        ],
        cwd=tmp_path,
        env=environment,
        check=True,
    )


@unittest.skipUnless(
    sys.platform.startswith("linux")
    and os.environ.get("REQUESTS_RUN_RELEASE_REPRO") == "1",
    "set REQUESTS_RUN_RELEASE_REPRO=1 for the two-root release-wheel proof",
)
def test_release_wheel_is_reproducible_from_two_extracted_sdist_roots(
    tmp_path: Path,
) -> None:
    _, sdist = artifact_paths()
    verify_sdist(sdist, VALIDATOR_SOURCE_COMMIT)
    built = []
    for index in range(2):
        parent = tmp_path / f"checkout-{index}"
        parent.mkdir()
        shutil.unpack_archive(sdist, parent)
        checkout = parent / ARTIFACT_STEM
        output = tmp_path / f"wheelhouse-{index}"
        environment = {
            name: value
            for name, value in os.environ.items()
            if name
            not in {
                "RUSTFLAGS",
                "CARGO_ENCODED_RUSTFLAGS",
                "CARGO_BUILD_RUSTFLAGS",
            }
            and not re.fullmatch(r"CARGO_TARGET_.+_RUSTFLAGS", name)
        }
        environment["SOURCE_DATE_EPOCH"] = "1788567917"
        environment["RUSTUP_TOOLCHAIN"] = "stable"
        subprocess.run(
            [
                sys.executable,
                os.fspath(checkout / "scripts/build_release_wheel.py"),
                "--interpreter",
                sys.executable,
                "--manylinux",
                "2_34",
                "--offline",
                "--out",
                os.fspath(output),
            ],
            cwd=checkout,
            env=environment,
            check=True,
        )
        wheels = sorted(output.glob("*.whl"))
        assert len(wheels) == 1
        verify_wheel(wheels[0], "WORKTREE")
        built.append(wheels[0])

    assert built[0].name == built[1].name
    assert built[0].read_bytes() == built[1].read_bytes()


def _rewrite_wheel(
    source: Path,
    destination: Path,
    *,
    renamed: dict[str, str] | None = None,
    replaced_content: dict[str, bytes] | None = None,
    duplicate: str | None = None,
) -> None:
    renamed = renamed or {}
    replaced_content = replaced_content or {}
    with (
        zipfile.ZipFile(source) as original,
        zipfile.ZipFile(destination, "w") as output,
    ):
        for member in original.infolist():
            replacement = copy.copy(member)
            replacement.filename = renamed.get(member.filename, member.filename)
            output.writestr(
                replacement,
                replaced_content.get(member.filename, original.read(member)),
            )
        if duplicate is not None:
            output.writestr(duplicate, original.read(duplicate))


def _tar_member(name: str, *, kind: bytes = tarfile.REGTYPE) -> tarfile.TarInfo:
    member = tarfile.TarInfo(name)
    member.type = kind
    member.mode = 0o644
    if kind in {tarfile.SYMTYPE, tarfile.LNKTYPE}:
        member.linkname = f"{ARTIFACT_STEM}/LICENSE"
    if kind in {tarfile.CHRTYPE, tarfile.BLKTYPE}:
        member.devmajor = 1
        member.devminor = 3
    return member


def _rewrite_sdist(
    source: Path,
    destination: Path,
    *,
    renamed: dict[str, str] | None = None,
    replaced_content: dict[str, bytes] | None = None,
    additions: tuple[tuple[tarfile.TarInfo, bytes | None], ...] = (),
) -> None:
    renamed = renamed or {}
    replaced_content = replaced_content or {}
    with (
        tarfile.open(source, "r:gz") as original,
        tarfile.open(destination, "w:gz") as output,
    ):
        for member in original.getmembers():
            replacement = copy.copy(member)
            replacement.name = renamed.get(member.name, member.name)
            if member.isfile() and member.name in replaced_content:
                content = replaced_content[member.name]
                replacement.size = len(content)
                stream = io.BytesIO(content)
            else:
                stream = original.extractfile(member) if member.isfile() else None
            output.addfile(replacement, stream)
        for member, data in additions:
            member.size = len(data) if data is not None else 0
            output.addfile(member, io.BytesIO(data) if data is not None else None)


def test_wheel_validator_rejects_duplicate_member(tmp_path: Path) -> None:
    wheel, _ = artifact_paths()
    invalid = tmp_path / wheel.name
    _rewrite_wheel(wheel, invalid, duplicate="requests/__init__.py")

    with unittest.TestCase().assertRaisesRegex(ValueError, "duplicate"):
        verify_wheel(invalid, VALIDATOR_SOURCE_COMMIT)


def test_wheel_validator_rejects_noncanonical_member_names(tmp_path: Path) -> None:
    wheel, _ = artifact_paths()
    for index, invalid_name in enumerate(
        ("/requests/__init__.py", "requests/../requests/__init__.py")
    ):
        invalid = tmp_path / f"invalid-{index}.whl"
        _rewrite_wheel(
            wheel,
            invalid,
            renamed={"requests/__init__.py": invalid_name},
        )
        with unittest.TestCase().assertRaisesRegex(ValueError, "archive member"):
            verify_wheel(invalid, VALIDATOR_SOURCE_COMMIT)


def test_wheel_validator_requires_exact_dist_info_root(tmp_path: Path) -> None:
    wheel, _ = artifact_paths()
    with zipfile.ZipFile(wheel) as archive:
        renamed = {
            name: name.replace(
                f"{ARTIFACT_STEM}.dist-info/", "not-requests.dist-info/", 1
            )
            for name in archive.namelist()
            if name.startswith(f"{ARTIFACT_STEM}.dist-info/")
        }
    invalid = tmp_path / wheel.name
    _rewrite_wheel(wheel, invalid, renamed=renamed)

    with unittest.TestCase().assertRaisesRegex(ValueError, "wheel inventory"):
        verify_wheel(invalid, VALIDATOR_SOURCE_COMMIT)


def test_wheel_validator_rejects_private_build_path_bytes(tmp_path: Path) -> None:
    wheel, _ = artifact_paths()
    with zipfile.ZipFile(wheel) as archive:
        extension = next(name for name in archive.namelist() if name.endswith(".so"))
        original = archive.read(extension)

    for encoding in ("utf-8", "utf-16le"):
        infected = original + b"\0" + os.fspath(ROOT).encode(encoding)
        invalid = tmp_path / f"{encoding}-{wheel.name}"
        _rewrite_wheel(wheel, invalid, replaced_content={extension: infected})

        with unittest.TestCase().assertRaisesRegex(ValueError, "private build path"):
            verify_wheel(invalid, "WORKTREE")


def test_wheel_validator_verifies_every_record_hash_and_size(tmp_path: Path) -> None:
    wheel, _ = artifact_paths()
    with zipfile.ZipFile(wheel) as archive:
        original = archive.read("requests/__init__.py")
    invalid = tmp_path / wheel.name
    _rewrite_wheel(
        wheel,
        invalid,
        replaced_content={"requests/__init__.py": original + b"\n# record drift\n"},
    )

    with unittest.TestCase().assertRaisesRegex(ValueError, "RECORD"):
        verify_wheel(invalid, "WORKTREE")


def test_sdist_validator_rejects_duplicate_regular_member(tmp_path: Path) -> None:
    _, sdist = artifact_paths()
    invalid = tmp_path / sdist.name
    license_bytes = canonical_legal_bytes(VALIDATOR_SOURCE_COMMIT)["LICENSE"]
    _rewrite_sdist(
        sdist,
        invalid,
        additions=((_tar_member(f"{ARTIFACT_STEM}/LICENSE"), license_bytes),),
    )

    with unittest.TestCase().assertRaisesRegex(ValueError, "duplicate"):
        verify_sdist(invalid, VALIDATOR_SOURCE_COMMIT)


def test_sdist_validator_requires_one_exact_root(tmp_path: Path) -> None:
    _, sdist = artifact_paths()
    with tarfile.open(sdist, "r:gz") as archive:
        names = [member.name for member in archive.getmembers()]

    wrong_root = tmp_path / "wrong-root.tar.gz"
    _rewrite_sdist(
        sdist,
        wrong_root,
        renamed={
            name: name.replace(
                f"{ARTIFACT_STEM}/", f"wrong-{PYTHON_DISTRIBUTION_VERSION}/", 1
            )
            for name in names
        },
    )
    with unittest.TestCase().assertRaisesRegex(ValueError, "sdist root"):
        verify_sdist(wrong_root, VALIDATOR_SOURCE_COMMIT)

    multiple_roots = tmp_path / "multiple-roots.tar.gz"
    _rewrite_sdist(
        sdist,
        multiple_roots,
        renamed={f"{ARTIFACT_STEM}/LICENSE": "other-root/LICENSE"},
    )
    with unittest.TestCase().assertRaisesRegex(ValueError, "sdist root"):
        verify_sdist(multiple_roots, VALIDATOR_SOURCE_COMMIT)


def test_sdist_validator_rejects_private_build_path_bytes(tmp_path: Path) -> None:
    _, sdist = artifact_paths()
    member = f"{ARTIFACT_STEM}/README.md"
    for encoding in ("utf-8", "utf-16le"):
        invalid = tmp_path / f"{encoding}-{sdist.name}"
        _rewrite_sdist(
            sdist,
            invalid,
            replaced_content={
                member: b"private path: " + os.fspath(ROOT).encode(encoding)
            },
        )

        with unittest.TestCase().assertRaisesRegex(ValueError, "private build path"):
            verify_sdist(invalid, "WORKTREE")


def test_sdist_validator_rejects_absolute_and_traversal_names(
    tmp_path: Path,
) -> None:
    _, sdist = artifact_paths()
    for index, invalid_name in enumerate(("/LICENSE", "../LICENSE")):
        invalid = tmp_path / f"invalid-name-{index}.tar.gz"
        _rewrite_sdist(
            sdist,
            invalid,
            renamed={f"{ARTIFACT_STEM}/LICENSE": invalid_name},
        )
        with unittest.TestCase().assertRaisesRegex(ValueError, "archive member"):
            verify_sdist(invalid, VALIDATOR_SOURCE_COMMIT)


def test_sdist_validator_rejects_every_non_regular_member(tmp_path: Path) -> None:
    _, sdist = artifact_paths()
    cases = (
        ("symlink", tarfile.SYMTYPE),
        ("hardlink", tarfile.LNKTYPE),
        ("character-device", tarfile.CHRTYPE),
        ("block-device", tarfile.BLKTYPE),
        ("fifo", tarfile.FIFOTYPE),
    )
    for label, kind in cases:
        invalid = tmp_path / f"{label}.tar.gz"
        _rewrite_sdist(
            sdist,
            invalid,
            additions=((_tar_member(f"{ARTIFACT_STEM}/{label}", kind=kind), None),),
        )
        with unittest.TestCase().assertRaisesRegex(ValueError, "non-regular"):
            verify_sdist(invalid, VALIDATOR_SOURCE_COMMIT)


def test_sdist_validator_allows_only_expected_directory_entries(
    tmp_path: Path,
) -> None:
    _, sdist = artifact_paths()
    expected = tmp_path / "expected-directory.tar.gz"
    _rewrite_sdist(
        sdist,
        expected,
        additions=(
            (_tar_member(f"{ARTIFACT_STEM}/src/requests/", kind=tarfile.DIRTYPE), None),
        ),
    )
    verify_sdist(expected, VALIDATOR_SOURCE_COMMIT)

    unexpected = tmp_path / "unexpected-directory.tar.gz"
    _rewrite_sdist(
        sdist,
        unexpected,
        additions=(
            (_tar_member(f"{ARTIFACT_STEM}/unexpected/", kind=tarfile.DIRTYPE), None),
        ),
    )
    with unittest.TestCase().assertRaisesRegex(ValueError, "directory"):
        verify_sdist(unexpected, VALIDATOR_SOURCE_COMMIT)


def _clean_environment() -> dict[str, str]:
    preserved = (
        "COMSPEC",
        "DYLD_LIBRARY_PATH",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "LD_LIBRARY_PATH",
        "PATH",
        "PATHEXT",
        "SYSTEMROOT",
        "TEMP",
        "TMP",
        "TMPDIR",
        "WINDIR",
    )
    environment = {name: os.environ[name] for name in preserved if name in os.environ}
    environment.update(
        {
            "PYTHONDONTWRITEBYTECODE": "1",
            "PYTHONNOUSERSITE": "1",
            "REQUESTS_CHECKOUT": str(ROOT),
        }
    )
    return environment


def run_installed_smoke(python: Path, *, editable: bool, checkout: Path = ROOT) -> None:
    environment = _clean_environment()
    environment["REQUESTS_CHECKOUT"] = str(checkout)
    environment["REQUESTS_EDITABLE"] = str(int(editable))
    with tempfile.TemporaryDirectory(prefix="requests-installed-smoke-") as directory:
        subprocess.run(
            [str(python), "-I", "-c", INSTALLED_SMOKE],
            cwd=directory,
            env=environment,
            check=True,
            timeout=60,
        )


def _target_is_free_threaded(python: Path) -> bool:
    completed = subprocess.run(
        [
            str(python),
            "-I",
            "-c",
            "import sysconfig; print(int(sysconfig.get_config_var('Py_GIL_DISABLED') or 0))",
        ],
        text=True,
        capture_output=True,
        check=True,
        timeout=30,
    )
    return completed.stdout.strip() == "1"


def classify_windows_issue1(path: Path, returncode: int) -> dict:
    """Accept only the recorded issue-1 call failures, never pytest errors."""
    if type(returncode) is not int or returncode not in (0, 1):
        raise ValueError("Windows upstream pytest did not finish normally")
    try:
        xml = path.read_text(encoding="utf-8")
        if len(xml) > 16 * 1024 * 1024 or "<!DOCTYPE" in xml or "<!ENTITY" in xml:
            raise ValueError("unsupported Windows upstream JUnit")
        root = ET.fromstring(xml)
    except (OSError, UnicodeError, ET.ParseError) as error:
        raise ValueError("missing or malformed Windows upstream JUnit") from error
    if root.tag != "testsuites" or len(root) != 1 or root[0].tag != "testsuite":
        raise ValueError("expected one Windows upstream JUnit suite")
    suite = root[0]
    cases = list(suite)
    if not cases or any(case.tag != "testcase" for case in cases):
        raise ValueError("missing or unexpected Windows upstream JUnit cases")
    accepted = []
    seen = set()
    skipped = 0
    for case in cases:
        classname, name = case.get("classname", ""), case.get("name", "")
        key = (classname, name)
        if not all(key) or key in seen:
            raise ValueError("missing or duplicate Windows upstream test identity")
        seen.add(key)
        nodeid = (
            f"tests/test_requests.py::TestRequests::{name}"
            if classname == "tests.test_requests.TestRequests"
            else ""
        )
        if any(
            child.tag not in {"failure", "skipped", "system-out", "system-err"}
            for child in case
        ):
            raise ValueError("Windows upstream setup, teardown, or collection error")
        failures, skips = case.findall("failure"), case.findall("skipped")
        if len(failures) + len(skips) > 1:
            raise ValueError("multiple Windows upstream test outcomes")
        if skips:
            if nodeid in WINDOWS_ISSUE1_NODES:
                raise ValueError("issue-1 test was skipped, not exercised")
            skipped += 1
        if not failures:
            continue
        if nodeid not in WINDOWS_ISSUE1_NODES:
            raise ValueError("unrelated Windows upstream failure")
        failure = failures[0]
        message = failure.get("message", "")
        traceback = failure.text or ""
        output = "\n".join(
            child.text or ""
            for child in case
            if child.tag in {"system-out", "system-err"}
        )
        if (
            message.startswith("requests.exceptions.SSLError:")
            and "TLS configuration or handshake failed:" in message
            and "(os error 10053)" in message
            and re.search(r"(?m)^E\s+requests\.exceptions\.SSLError:", traceback)
            and re.search(
                r"pytest-httpbin server hit an exception serving request: _ssl\.c:\d+: The handshake operation timed out",
                output,
            )
        ):
            signature = "ssl-10053-server-handshake-timeout"
        elif (
            message.startswith("requests.exceptions.ConnectionError:")
            and "RemoteDisconnected('Remote end closed connection without response')"
            in message
            and re.search(r"(?m)^E\s+requests\.exceptions\.ConnectionError:", traceback)
            and "self.raw_requestline = self.rfile.readline()" in output
            and "self._sslobj.read(" in output
            and "TimeoutError: The read operation timed out" in output
        ):
            signature = "remote-disconnected-server-requestline-timeout"
        else:
            raise ValueError("unrecognized issue-1 failure signature")
        accepted.append({"nodeid": nodeid, "signature": signature})
    required = {
        ("tests.test_requests.TestRequests", node.rsplit("::", 1)[1])
        for node in WINDOWS_ISSUE1_NODES
    }
    if not required <= seen:
        raise ValueError("issue-1 tests missing from Windows upstream suite")
    counts = {
        "tests": len(cases),
        "errors": 0,
        "failures": len(accepted),
        "skipped": skipped,
    }
    if any(suite.get(key) != str(value) for key, value in counts.items()):
        raise ValueError("Windows upstream JUnit count mismatch")
    if returncode != int(bool(accepted)):
        raise ValueError("Windows upstream exit status disagrees with JUnit")
    return {
        "tests": len(cases),
        "skipped": skipped,
        "accepted_failures": sorted(accepted, key=lambda failure: failure["nodeid"]),
    }


def run_installed_suite(
    python: Path,
    oracle: Path,
    checkout: Path,
    *,
    accept_windows_issue1_wheel: Path | None = None,
    source_commit: str | None = None,
) -> None:
    wheel = accept_windows_issue1_wheel
    if wheel is not None:
        if sys.platform != "win32" or wheel_key(wheel)[1] != "windows-latest":
            raise ValueError("issue-1 opt-in requires a Windows runner and wheel")
        if not isinstance(source_commit, str) or not re.fullmatch(
            r"[0-9a-f]{40}", source_commit
        ):
            raise ValueError("issue-1 opt-in requires an exact source commit")
        wheel = wheel.resolve(strict=True)
        junit_path, report_path = (
            wheel.parent / WINDOWS_JUNIT,
            wheel.parent / WINDOWS_REPORT,
        )
        if junit_path.exists() or report_path.exists():
            raise ValueError(
                "Windows validation evidence already exists; use a fresh build directory"
            )
        wheel_digest = hashlib.sha256(wheel.read_bytes()).hexdigest()
    run_installed_smoke(python, editable=False, checkout=checkout)
    environment = _clean_environment()
    environment.update(
        {
            "REQUESTS_ORACLE_ROOT": str(oracle.resolve()),
            "REQUESTS_DIFFERENTIAL_REWRITE_ROOT": _target_site_packages(python),
        }
    )
    with tempfile.TemporaryDirectory(prefix="requests-installed-suite-") as directory:
        suite = Path(directory)
        shutil.copytree(ROOT / "tests", suite / "tests")
        shutil.copytree(ROOT / "tests_differential", suite / "tests_differential")
        shutil.copy2(ROOT / "requirements-dev.txt", suite / "requirements-dev.txt")
        (suite / "tests_rust").mkdir()
        shutil.copy2(
            ROOT / "tests_rust/test_backend_boundary.py",
            suite / "tests_rust/test_backend_boundary.py",
        )
        import_group = ("tests_differential/test_import_api.py",)
        if _target_is_free_threaded(python):
            import_group += (
                "--deselect=tests_differential/test_import_api.py::"
                "test_import_api_already_compatible_surface_matches_oracle[I04]",
            )
        groups = (
            ("tests",),
            import_group,
            (
                "tests_differential/test_public_types.py",
                "-k",
                "not task17_red_outer_pump_runtime_and_static_call_graph_share_adapter_leaf",
            ),
            (
                "tests_rust/test_backend_boundary.py",
                "tests_differential/test_property_boundaries.py",
            ),
            (
                "tests_differential/test_adapters.py::test_response_cycle_collected_on_foreign_thread_matches_oracle",
                "tests_differential/test_adapters.py::test_native_raw_foreign_access_keeps_decoder_on_origin",
                "tests_differential/test_adapters.py::test_native_stream_guard_does_not_borrow_busy_raw",
                "tests_differential/test_adapters.py::test_native_stream_argument_conversion_keeps_defaults_and_errors",
                "tests_differential/test_adapters.py::test_native_raw_initial_url_matches_canonical_request_target",
                "tests_differential/test_adapters.py::test_replaced_raw_url_helper_dependency_falls_back_before_callbacks",
                "tests_differential/test_adapters.py::test_mutated_raw_url_parser_sequence_falls_back_before_effects",
                "tests_differential/test_adapters.py::test_unsupported_raw_proxy_lexical_port_falls_back_before_effects",
                "tests_differential/test_adapters.py::test_native_http_proxy_wire_target_uses_canonical_request_url",
                "tests_differential/test_adapters.py::test_native_raw_proxy_url_retains_canonical_spelling",
                "tests_differential/test_adapters.py::test_live_native_raw_mutations_match_frozen_oracle",
                "tests_differential/test_adapters.py::test_native_raw_mutation_cycles_are_collectible_on_any_thread",
            ),
        )
        for index, group in enumerate(groups):
            command = [str(python), "-m", "pytest", "-q", *group]
            accepted_upstream = wheel is not None and index == 0
            if accepted_upstream:
                command += [
                    f"--junitxml={junit_path}",
                    "-o",
                    "junit_logging=all",
                    "-o",
                    "junit_log_passing_tests=false",
                ]
            completed = subprocess.run(
                command,
                cwd=suite,
                env=environment,
                check=not accepted_upstream,
                timeout=900,
            )
            if accepted_upstream:
                upstream = classify_windows_issue1(junit_path, completed.returncode)
                upstream_returncode = completed.returncode
        if wheel is not None:
            if hashlib.sha256(wheel.read_bytes()).hexdigest() != wheel_digest:
                raise ValueError("Windows wheel changed during validation")
            report = {
                "schema": 1,
                "issue": WINDOWS_ISSUE1_URL,
                "source_commit": source_commit,
                "wheel_filename": wheel.name,
                "wheel_sha256": wheel_digest,
                "junit_filename": WINDOWS_JUNIT,
                "junit_sha256": hashlib.sha256(junit_path.read_bytes()).hexdigest(),
                "upstream_returncode": upstream_returncode,
                "remaining_groups_passed": len(groups) - 1,
                "status": "accepted-failures"
                if upstream["accepted_failures"]
                else "passed",
                **upstream,
            }
            report_path.write_text(
                json.dumps(report, sort_keys=True) + "\n", encoding="utf-8"
            )


def _target_site_packages(python: Path) -> str:
    return subprocess.run(
        [
            str(python),
            "-I",
            "-c",
            "import sysconfig; print(sysconfig.get_path('platlib'))",
        ],
        text=True,
        capture_output=True,
        check=True,
        timeout=30,
    ).stdout.strip()


def _assert_fresh_install(tmp_path: Path, kind: str) -> None:
    wheel, sdist = artifact_paths()
    environment = _clean_environment()
    virtualenv = tmp_path / kind
    venv.EnvBuilder(with_pip=True).create(virtualenv)
    python = virtualenv / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
    source = {"wheel": wheel, "sdist": sdist, "editable": ROOT}[kind]
    command = [str(python), "-m", "pip", "install", "--disable-pip-version-check"]
    if kind == "editable":
        command.append("--editable")
    subprocess.run(
        [*command, str(source)],
        cwd=tmp_path,
        env=environment,
        check=True,
        timeout=240,
    )
    run_installed_smoke(python, editable=kind == "editable")


def test_fresh_wheel_install_runs_default_and_trial_outside_checkout(
    tmp_path: Path,
) -> None:
    _assert_fresh_install(tmp_path, "wheel")


def test_fresh_sdist_install_runs_default_and_trial_outside_checkout(
    tmp_path: Path,
) -> None:
    _assert_fresh_install(tmp_path, "sdist")


def test_fresh_editable_install_runs_default_and_trial_outside_checkout(
    tmp_path: Path,
) -> None:
    _assert_fresh_install(tmp_path, "editable")


def wheel_key(path: Path) -> tuple[str, str]:
    distribution, python_tag, abi_tag, platform_tag = path.stem.rsplit("-", 3)
    if distribution != ARTIFACT_STEM:
        raise ValueError(f"unexpected wheel project/version: {path.name}")
    if python_tag == "pp311" and abi_tag in {"pypy311_pp73", "pypy311_pp80"}:
        python = "pypy-3.11"
    elif python_tag == "cp314" and abi_tag == "cp314t":
        python = "3.14t"
    elif re.fullmatch(r"cp3(10|11|12|13|14|15)", python_tag) and abi_tag == python_tag:
        match = re.fullmatch(r"cp(3\d{2})", python_tag)
        assert match is not None
        digits = match.group(1)
        python = f"{digits[0]}.{digits[1:]}"
        if python == "3.15":
            python = "3.15-dev"
    else:
        raise ValueError(f"unsupported Python wheel tag: {path.name}")
    if re.fullmatch(r"macosx_[A-Za-z0-9_.]+_(x86_64|arm64)", platform_tag):
        system = "macos-latest"
    elif platform_tag == "win_amd64":
        system = "windows-latest"
    elif platform_tag == "manylinux_2_34_x86_64":
        system = "ubuntu-22.04"
    else:
        raise ValueError(f"unsupported platform wheel tag: {path.name}")
    return python, system


def compatibility_smoke(kind: str, backend: str) -> None:
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        requests = importlib.import_module("requests")
    compat = importlib.import_module("requests.compat")
    packages = importlib.import_module("requests.packages")
    urllib3 = importlib.import_module("urllib3")

    if kind == "no-detector":
        assert compat.chardet is None
        assert packages.chardet is None
        dependency_warnings = [
            item
            for item in caught
            if item.category is requests.exceptions.RequestsDependencyWarning
            and "Unable to find acceptable character detection dependency"
            in str(item.message)
        ]
        assert len(dependency_warnings) == 1
        assert (
            sum(
                item.category is requests.exceptions.RequestsDependencyWarning
                for item in caught
            )
            == 1
        )
    elif kind == "urllib3-1":
        assert urllib3.__version__.startswith("1.26.")
        assert compat.is_urllib3_1 is True
        assert packages.urllib3 is urllib3
    else:
        raise ValueError(kind)

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Length", "2")
            self.end_headers()
            self.wfile.write(b"ok")

        def log_message(self, format, *args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    session = requests.Session()
    session.trust_env = False
    try:
        if backend == "trial":
            with requests._rust_public_trial():
                response = session.get(f"http://127.0.0.1:{server.server_port}/")
        else:
            response = session.get(f"http://127.0.0.1:{server.server_port}/")
        assert type(response.raw).__module__ == "requests._requests_rust"
        assert response.content == b"ok"
    finally:
        session.close()
        server.shutdown()
        server.server_close()
        worker.join(5)


def validate_windows_summary(
    report: object, wheel: Path, source_commit: str | None
) -> None:
    fields = {
        "schema",
        "issue",
        "source_commit",
        "wheel_filename",
        "wheel_sha256",
        "junit_filename",
        "junit_sha256",
        "upstream_returncode",
        "remaining_groups_passed",
        "status",
        "tests",
        "skipped",
        "accepted_failures",
    }
    if not isinstance(report, dict) or set(report) != fields:
        raise ValueError("unexpected Windows validation report fields")
    if (
        type(report["schema"]) is not int
        or report["schema"] != 1
        or report["issue"] != WINDOWS_ISSUE1_URL
        or report["junit_filename"] != WINDOWS_JUNIT
        or type(report["remaining_groups_passed"]) is not int
        or report["remaining_groups_passed"] != 4
    ):
        raise ValueError("invalid Windows validation policy or incomplete groups")
    for field, length in (
        ("source_commit", 40),
        ("wheel_sha256", 64),
        ("junit_sha256", 64),
    ):
        if not isinstance(report[field], str) or not re.fullmatch(
            rf"[0-9a-f]{{{length}}}", report[field]
        ):
            raise ValueError(f"invalid Windows validation {field}")
    if source_commit is not None and report["source_commit"] != source_commit.lower():
        raise ValueError("Windows validation source commit mismatch")
    if (
        report["wheel_filename"] != wheel.name
        or report["wheel_sha256"] != hashlib.sha256(wheel.read_bytes()).hexdigest()
    ):
        raise ValueError("Windows validation wheel binding mismatch")
    failures = report["accepted_failures"]
    if not isinstance(failures, list):
        raise ValueError("invalid Windows accepted failure list")
    nodes = []
    for failure in failures:
        if (
            not isinstance(failure, dict)
            or set(failure) != {"nodeid", "signature"}
            or not isinstance(failure["nodeid"], str)
            or failure["nodeid"] not in WINDOWS_ISSUE1_NODES
            or not isinstance(failure["signature"], str)
            or failure["signature"] not in WINDOWS_ISSUE1_SIGNATURES
        ):
            raise ValueError("unrecognized Windows accepted failure")
        nodes.append(failure["nodeid"])
    if nodes != sorted(set(nodes)):
        raise ValueError("duplicate or unordered Windows accepted failures")
    if (
        type(report["tests"]) is not int
        or report["tests"] < 2
        or type(report["skipped"]) is not int
        or not 0 <= report["skipped"] <= report["tests"] - 2
        or type(report["upstream_returncode"]) is not int
        or report["upstream_returncode"] != int(bool(failures))
        or report["status"] != ("accepted-failures" if failures else "passed")
    ):
        raise ValueError("invalid Windows validation counts or status")


def verify_windows_report(wheel: Path, source_commit: str | None = None) -> dict:
    try:
        report = json.loads((wheel.parent / WINDOWS_REPORT).read_text(encoding="utf-8"))
    except (OSError, UnicodeError, ValueError) as error:
        raise ValueError("missing or malformed Windows validation report") from error
    validate_windows_summary(report, wheel, source_commit)
    junit = wheel.parent / WINDOWS_JUNIT
    upstream = classify_windows_issue1(junit, report["upstream_returncode"])
    if report["junit_sha256"] != hashlib.sha256(junit.read_bytes()).hexdigest():
        raise ValueError("Windows validation JUnit hash mismatch")
    if any(report[field] != value for field, value in upstream.items()):
        raise ValueError("Windows validation summary disagrees with JUnit")
    return report


def verify_manifest(
    directory: Path, source_commit: str | None = None
) -> dict[str, str]:
    wheels = sorted(directory.rglob("requests_native-*.whl"))
    sdists = sorted(directory.rglob("requests_native-*.tar.gz"))
    evidence = sorted(directory.rglob("free-threaded-evidence-*.json"))
    files = {path for path in directory.rglob("*") if path.is_file()}
    if len(sdists) != 1:
        raise ValueError(f"expected one sdist, found {len(sdists)}")
    if sdists[0].name != f"{ARTIFACT_STEM}.tar.gz":
        raise ValueError(f"unexpected sdist project/version: {sdists[0].name}")
    if (
        len(evidence) != len(EXPECTED_FREE_THREADED_EVIDENCE)
        or {path.name for path in evidence} != EXPECTED_FREE_THREADED_EVIDENCE
    ):
        raise ValueError(
            "free-threaded evidence matrix mismatch: "
            f"found={sorted(path.name for path in evidence)!r}"
        )
    for path in evidence:
        free_threaded = json.loads(path.read_text())
        if (
            set(free_threaded) != {"Py_GIL_DISABLED", "before_import", "after_import"}
            or free_threaded["Py_GIL_DISABLED"] != 1
            or type(free_threaded["before_import"]) is not bool
            or type(free_threaded["after_import"]) is not bool
        ):
            raise ValueError(f"invalid free-threaded evidence: {path.name}")
        system = path.name.removeprefix("free-threaded-evidence-").removesuffix(".json")
        sibling_wheels = list(path.parent.glob("requests_native-*.whl"))
        if len(sibling_wheels) != 1 or wheel_key(sibling_wheels[0]) != (
            "3.14t",
            system,
        ):
            raise ValueError(f"orphaned free-threaded evidence: {path.name}")
    keys = [wheel_key(path) for path in wheels]
    if len(keys) != len(set(keys)):
        raise ValueError("duplicate wheel matrix key")
    missing = EXPECTED_WHEEL_KEYS - set(keys)
    unexpected = set(keys) - EXPECTED_WHEEL_KEYS
    if missing or unexpected:
        raise ValueError(
            f"wheel matrix mismatch: missing={sorted(missing)!r} unexpected={sorted(unexpected)!r}"
        )
    windows = [wheel for wheel in wheels if wheel_key(wheel)[1] == "windows-latest"]
    reports = {wheel.parent / WINDOWS_REPORT for wheel in windows}
    junit = {wheel.parent / WINDOWS_JUNIT for wheel in windows}
    if (
        set(directory.rglob(WINDOWS_REPORT)) != reports
        or set(directory.rglob(WINDOWS_JUNIT)) != junit
    ):
        raise ValueError("Windows validation evidence matrix mismatch")
    if len(reports) != len(windows) or len(junit) != len(windows):
        raise ValueError("Windows validation evidence must belong to one wheel")
    if files != {*wheels, *sdists, *evidence, *reports, *junit}:
        raise ValueError("unexpected release artifact")
    for wheel in windows:
        verify_windows_report(wheel, source_commit)
    artifacts = [sdists[0], *wheels]
    return {
        path.name: hashlib.sha256(path.read_bytes()).hexdigest() for path in artifacts
    }


def build_publish_manifest(
    directory: Path,
    *,
    source_commit: str,
    matrix_result: str,
    artifact_metadata: dict | None = None,
) -> dict:
    if not re.fullmatch(r"[0-9a-fA-F]{40}", source_commit):
        raise ValueError("source commit must be a 40-character hexadecimal SHA")
    if matrix_result not in {"success", "failure", "cancelled", "skipped", "local"}:
        raise ValueError(f"unexpected matrix result: {matrix_result}")

    hashes = verify_manifest(directory, source_commit)
    paths = {
        path.name: path
        for path in directory.rglob("requests_native-*")
        if path.is_file() and path.name in hashes
    }
    source_names = {
        "sdist" if path.name.endswith(".tar.gz") else path.parent.name
        for path in paths.values()
    }
    github_artifacts = {}
    if artifact_metadata is not None:
        artifacts = artifact_metadata.get("artifacts")
        if not isinstance(artifacts, list):
            raise ValueError("GitHub artifact metadata must contain an artifacts list")
        for artifact in artifacts:
            if not isinstance(artifact, dict):
                raise ValueError("GitHub artifact metadata entries must be objects")
            name = artifact.get("name")
            if not isinstance(name, str) or not name:
                raise ValueError("GitHub artifact name must be a non-empty string")
            if name in github_artifacts:
                raise ValueError(f"duplicate GitHub artifact metadata: {name}")
            _validate_github_artifact_provenance(
                artifact.get("id"), artifact.get("digest"), context="GitHub artifact"
            )
            github_artifacts[name] = artifact
        if set(github_artifacts) != source_names:
            raise ValueError("GitHub artifact metadata does not match release fan-out")

    manifest_artifacts = []
    for filename, sha256 in sorted(hashes.items()):
        path = paths[filename]
        source_artifact = "sdist" if filename.endswith(".tar.gz") else path.parent.name
        github = github_artifacts.get(source_artifact, {})
        manifest_artifacts.append(
            {
                "filename": filename,
                "github_archive_digest": github.get("digest"),
                "github_artifact_id": github.get("id"),
                "sha256": sha256,
                "source_artifact": source_artifact,
            }
        )
        if filename.endswith(".whl") and wheel_key(path)[1] == "windows-latest":
            manifest_artifacts[-1]["windows_validation"] = verify_windows_report(
                path, source_commit
            )
    return {
        "artifacts": manifest_artifacts,
        "matrix_result": matrix_result,
        "source_commit": source_commit.lower(),
    }


def _validate_github_artifact_provenance(
    artifact_id: object, archive_digest: object, *, context: str
) -> None:
    if (
        isinstance(artifact_id, bool)
        or not isinstance(artifact_id, int)
        or artifact_id <= 0
    ):
        raise ValueError(f"{context} id must be a positive integer")
    if not isinstance(archive_digest, str) or not re.fullmatch(
        r"sha256:[0-9a-f]{64}", archive_digest
    ):
        raise ValueError(
            f"{context} digest must be sha256 followed by 64 lowercase hex digits"
        )


def verify_release_set(
    directory: Path, manifest_path: Path, source_commit: str
) -> None:
    files = {path.resolve() for path in directory.rglob("*") if path.is_file()}
    wheels = sorted(directory.rglob("requests_native-*.whl"))
    sdists = sorted(directory.rglob("requests_native-*.tar.gz"))
    if len(wheels) != 23 or len(sdists) != 1:
        raise ValueError(
            f"expected 23 wheels and one sdist, found {len(wheels)} and {len(sdists)}"
        )
    if files != {
        manifest_path.resolve(),
        *(path.resolve() for path in wheels),
        sdists[0].resolve(),
    }:
        raise ValueError(
            "release set must contain exactly 23 wheels, one sdist, and one manifest"
        )
    keys = [wheel_key(path) for path in wheels]
    if len(keys) != len(set(keys)) or set(keys) != EXPECTED_WHEEL_KEYS:
        raise ValueError("release-set wheel matrix mismatch")

    manifest = json.loads(manifest_path.read_text())
    if set(manifest) != {"artifacts", "matrix_result", "source_commit"}:
        raise ValueError("unexpected release manifest fields")
    if manifest["matrix_result"] != "success":
        raise ValueError("release matrix did not succeed")
    if manifest["source_commit"] != source_commit.lower():
        raise ValueError("release manifest source commit mismatch")
    records = manifest["artifacts"]
    if not isinstance(records, list) or len(records) != 24:
        raise ValueError("release manifest must contain exactly 24 archives")
    records_by_name = {record.get("filename"): record for record in records}
    archives = [sdists[0], *wheels]
    if len(records_by_name) != 24 or set(records_by_name) != {
        path.name for path in archives
    }:
        raise ValueError("release manifest archive inventory mismatch")
    for path in archives:
        record = records_by_name[path.name]
        expected_fields = {
            "filename",
            "github_archive_digest",
            "github_artifact_id",
            "sha256",
            "source_artifact",
        }
        if path.suffix == ".whl" and wheel_key(path)[1] == "windows-latest":
            expected_fields.add("windows_validation")
            validate_windows_summary(
                record.get("windows_validation"), path, source_commit
            )
            python, system = wheel_key(path)
            if record["source_artifact"] != f"wheel-{python}-{system}":
                raise ValueError("Windows validation source artifact mismatch")
        if set(record) != expected_fields:
            raise ValueError(f"unexpected manifest record fields: {path.name}")
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        if record["sha256"] != digest:
            raise ValueError(f"release manifest hash mismatch: {path.name}")
        _validate_github_artifact_provenance(
            record["github_artifact_id"],
            record["github_archive_digest"],
            context="GitHub artifact provenance",
        )
    verify_sdist(sdists[0], source_commit)
    for wheel in wheels:
        verify_wheel(wheel, source_commit)


def write_complete_manifest_fixture(directory: Path) -> None:
    (directory / f"{ARTIFACT_STEM}.tar.gz").touch()
    for python, system in sorted(EXPECTED_WHEEL_KEYS):
        python_tag = {
            "3.10": "cp310-cp310",
            "3.11": "cp311-cp311",
            "3.12": "cp312-cp312",
            "3.13": "cp313-cp313",
            "3.14": "cp314-cp314",
            "3.14t": "cp314-cp314t",
            "3.15-dev": "cp315-cp315",
            "pypy-3.11": "pp311-pypy311_pp73",
        }[python]
        platform = {
            "ubuntu-22.04": "manylinux_2_34_x86_64",
            "macos-latest": "macosx_11_0_x86_64",
            "windows-latest": "win_amd64",
        }[system]
        artifact = directory / f"wheel-{python}-{system}"
        artifact.mkdir()
        wheel = artifact / f"{ARTIFACT_STEM}-{python_tag}-{platform}.whl"
        wheel.touch()
        if system == "windows-latest":
            write_windows_validation_fixture(wheel)
        if python == "3.14t":
            (artifact / f"free-threaded-evidence-{system}.json").write_text(
                '{"Py_GIL_DISABLED": 1, "after_import": true, "before_import": false}\n'
            )


def write_windows_validation_fixture(wheel: Path, signature: str | None = None) -> dict:
    junit = wheel.parent / "windows-upstream.xml"
    write_windows_junit_fixture(junit, signature)
    report = {
        "schema": 1,
        "issue": "https://github.com/puneet-chandna/requests-native/issues/1",
        "source_commit": "a" * 40,
        "wheel_filename": wheel.name,
        "wheel_sha256": hashlib.sha256(wheel.read_bytes()).hexdigest(),
        "junit_filename": "windows-upstream.xml",
        "junit_sha256": hashlib.sha256(junit.read_bytes()).hexdigest(),
        "upstream_returncode": int(signature is not None),
        "remaining_groups_passed": 4,
        "status": "accepted-failures" if signature else "passed",
        "tests": 3,
        "skipped": 0,
        "accepted_failures": [
            {
                "nodeid": "tests/test_requests.py::TestRequests::test_pyopenssl_redirect",
                "signature": "remote-disconnected-server-requestline-timeout",
            }
        ]
        if signature
        else [],
    }
    (wheel.parent / "windows-validation.json").write_text(
        json.dumps(report), encoding="utf-8"
    )
    return report


def test_windows_issue1_manifest_requires_bound_and_recomputed_evidence(
    tmp_path: Path,
) -> None:
    write_complete_manifest_fixture(tmp_path)
    wheel = next(tmp_path.rglob("*cp312-cp312-win_amd64.whl"))
    expected = write_windows_validation_fixture(wheel, "read")
    manifest = build_publish_manifest(
        tmp_path, source_commit="a" * 40, matrix_result="success"
    )
    record = next(
        item for item in manifest["artifacts"] if item["filename"] == wheel.name
    )
    assert record["windows_validation"] == expected
    assert sum("windows_validation" in item for item in manifest["artifacts"]) == 7
    report_path = wheel.parent / "windows-validation.json"
    for field, value in (
        ("source_commit", "b" * 40),
        ("wheel_filename", "other.whl"),
        ("wheel_sha256", "b" * 64),
        ("junit_sha256", "b" * 64),
        ("status", "passed"),
        ("accepted_failures", []),
        ("remaining_groups_passed", 3),
        ("tests", 999),
        ("unknown", "runner private path"),
    ):
        report = {**expected, field: value}
        report_path.write_text(json.dumps(report))
        with unittest.TestCase().assertRaises(ValueError, msg=field):
            build_publish_manifest(
                tmp_path, source_commit="a" * 40, matrix_result="success"
            )
    report_path.unlink()
    with unittest.TestCase().assertRaisesRegex(ValueError, "Windows validation"):
        verify_manifest(tmp_path)
    report_path.write_text("not-json")
    with unittest.TestCase().assertRaises(ValueError):
        verify_manifest(tmp_path)
    report_path.write_text(json.dumps(expected))
    junit = wheel.parent / "windows-upstream.xml"
    junit.unlink()
    with unittest.TestCase().assertRaises(ValueError):
        verify_manifest(tmp_path)
    write_windows_junit_fixture(junit)
    expected["junit_sha256"] = hashlib.sha256(junit.read_bytes()).hexdigest()
    report_path.write_text(json.dumps(expected))
    with unittest.TestCase().assertRaises(ValueError):
        verify_manifest(tmp_path)


def github_metadata_for(directory: Path) -> dict:
    names = ["sdist", *sorted(path.name for path in directory.glob("wheel-*"))]
    return {
        "artifacts": [
            {"name": name, "id": index, "digest": f"sha256:{index:064x}"}
            for index, name in enumerate(names, 1)
        ]
    }


def test_publish_manifest_accepts_only_the_complete_unique_matrix(
    tmp_path: Path,
) -> None:
    write_complete_manifest_fixture(tmp_path)
    manifest = verify_manifest(tmp_path)
    assert len(manifest) == 24

    next(tmp_path.rglob("requests_native-*cp310-cp310*linux*.whl")).unlink()
    with unittest.TestCase().assertRaisesRegex(ValueError, "wheel matrix mismatch"):
        verify_manifest(tmp_path)

    duplicate = tmp_path / "duplicate"
    duplicate.mkdir()
    source = next(tmp_path.rglob("requests_native-*cp311-cp311*linux*.whl"))
    (duplicate / source.name).touch()
    with unittest.TestCase().assertRaisesRegex(
        ValueError, "duplicate wheel matrix key"
    ):
        verify_manifest(tmp_path)


def test_publish_manifest_records_commit_matrix_and_github_artifacts(
    tmp_path: Path,
) -> None:
    write_complete_manifest_fixture(tmp_path)
    metadata = github_metadata_for(tmp_path)

    manifest = build_publish_manifest(
        tmp_path,
        source_commit="a" * 40,
        matrix_result="success",
        artifact_metadata=metadata,
    )

    assert manifest["source_commit"] == "a" * 40
    assert manifest["matrix_result"] == "success"
    assert len(manifest["artifacts"]) == 24
    assert manifest["artifacts"] == sorted(
        manifest["artifacts"], key=lambda artifact: artifact["filename"]
    )
    sdist = next(
        artifact
        for artifact in manifest["artifacts"]
        if artifact["filename"].endswith(".tar.gz")
    )
    assert sdist["source_artifact"] == "sdist"
    assert sdist["github_artifact_id"] == 1
    assert sdist["github_archive_digest"] == f"sha256:{1:064x}"
    assert re.fullmatch(r"[0-9a-f]{64}", sdist["sha256"])


def test_publish_manifest_rejects_invalid_github_artifact_provenance(
    tmp_path: Path,
) -> None:
    write_complete_manifest_fixture(tmp_path)
    invalid_values = (
        ("id", 0),
        ("id", -1),
        ("id", True),
        ("id", "1"),
        ("digest", None),
        ("digest", "sha256:abcd"),
        ("digest", "sha256:" + "A" * 64),
        ("digest", "SHA256:" + "a" * 64),
    )
    for field, value in invalid_values:
        metadata = github_metadata_for(tmp_path)
        metadata["artifacts"][0][field] = value
        with unittest.TestCase().assertRaisesRegex(
            ValueError, f"GitHub artifact {field}"
        ):
            build_publish_manifest(
                tmp_path,
                source_commit="a" * 40,
                matrix_result="success",
                artifact_metadata=metadata,
            )


def test_release_set_verifies_one_manifest_and_all_24_archives(
    monkeypatch, tmp_path: Path
) -> None:
    artifacts = tmp_path / "artifacts"
    artifacts.mkdir()
    write_complete_manifest_fixture(artifacts)
    source_commit = "a" * 40
    manifest = build_publish_manifest(
        artifacts,
        source_commit=source_commit,
        matrix_result="success",
        artifact_metadata=github_metadata_for(artifacts),
    )
    release = tmp_path / "release"
    release.mkdir()
    for path in artifacts.rglob("requests_native-*"):
        if path.is_file():
            shutil.copy2(path, release / path.name)
    manifest_path = release / "artifact-manifest.json"
    manifest_path.write_text(json.dumps(manifest, sort_keys=True) + "\n")
    monkeypatch.setitem(globals(), "verify_wheel", lambda *args: None)
    monkeypatch.setitem(globals(), "verify_sdist", lambda *args: None)

    verify_release_set(release, manifest_path, source_commit)

    windows = next(
        item for item in manifest["artifacts"] if "windows_validation" in item
    )
    for mutation in (
        "missing",
        "source",
        "hash",
        "status",
        "signature",
        "extra",
        "artifact",
    ):
        invalid = copy.deepcopy(manifest)
        record = next(
            item
            for item in invalid["artifacts"]
            if item["filename"] == windows["filename"]
        )
        if mutation == "missing":
            del record["windows_validation"]
        elif mutation == "source":
            record["windows_validation"]["source_commit"] = "b" * 40
        elif mutation == "hash":
            record["windows_validation"]["wheel_sha256"] = "b" * 64
        elif mutation == "status":
            record["windows_validation"]["status"] = "accepted-failures"
        elif mutation == "signature":
            record["windows_validation"]["accepted_failures"] = [
                {"nodeid": "unrelated", "signature": "unknown"}
            ]
        elif mutation == "artifact":
            record["source_artifact"] = "wheel-other"
        else:
            record["windows_validation"]["private_path"] = "/private/runner/path"
        manifest_path.write_text(json.dumps(invalid))
        with unittest.TestCase().assertRaises(ValueError, msg=mutation):
            verify_release_set(release, manifest_path, source_commit)
    manifest_path.write_text(json.dumps(manifest))

    (release / "unexpected.txt").touch()
    with unittest.TestCase().assertRaisesRegex(ValueError, "exactly 23 wheels"):
        verify_release_set(release, manifest_path, source_commit)


def test_release_set_rejects_invalid_github_artifact_provenance(
    monkeypatch, tmp_path: Path
) -> None:
    artifacts = tmp_path / "artifacts"
    artifacts.mkdir()
    write_complete_manifest_fixture(artifacts)
    source_commit = "a" * 40
    manifest = build_publish_manifest(
        artifacts,
        source_commit=source_commit,
        matrix_result="success",
        artifact_metadata=github_metadata_for(artifacts),
    )
    release = tmp_path / "release"
    release.mkdir()
    for path in artifacts.rglob("requests_native-*"):
        if path.is_file():
            shutil.copy2(path, release / path.name)
    manifest_path = release / "artifact-manifest.json"
    monkeypatch.setitem(globals(), "verify_wheel", lambda *args: None)
    monkeypatch.setitem(globals(), "verify_sdist", lambda *args: None)

    invalid_values = (
        ("github_artifact_id", 0),
        ("github_artifact_id", True),
        ("github_archive_digest", "sha256:abcd"),
        ("github_archive_digest", "sha256:" + "A" * 64),
    )
    for field, value in invalid_values:
        invalid_manifest = copy.deepcopy(manifest)
        invalid_manifest["artifacts"][0][field] = value
        manifest_path.write_text(json.dumps(invalid_manifest, sort_keys=True) + "\n")
        with unittest.TestCase().assertRaisesRegex(
            ValueError, "GitHub artifact provenance"
        ):
            verify_release_set(release, manifest_path, source_commit)


def test_wheel_key_accepts_qualified_pypy_311_abi() -> None:
    assert wheel_key(
        Path(f"{ARTIFACT_STEM}-pp311-pypy311_pp80-macosx_11_0_arm64.whl")
    ) == ("pypy-3.11", "macos-latest")


def test_wheel_key_rejects_wrong_version_abi_and_platform() -> None:
    cases = [
        ("requests-9.9.9-cp310-cp310-manylinux_2_17_x86_64.whl", "project/version"),
        (f"{ARTIFACT_STEM}-cp310-abi3-manylinux_2_17_x86_64.whl", "Python wheel tag"),
        (f"{ARTIFACT_STEM}-py3-none-any.whl", "Python wheel tag"),
        (f"{ARTIFACT_STEM}-cp310-cp310-any.whl", "platform wheel tag"),
        (
            f"{ARTIFACT_STEM}-cp310-cp310-linux_x86_64.whl",
            "platform wheel tag",
        ),
        (
            f"{ARTIFACT_STEM}-cp310-cp310-musllinux_1_2_x86_64.whl",
            "platform wheel tag",
        ),
    ]
    for filename, message in cases:
        with unittest.TestCase().assertRaisesRegex(ValueError, message):
            wheel_key(Path(filename))


def test_publish_manifest_rejects_extra_artifacts(tmp_path: Path) -> None:
    write_complete_manifest_fixture(tmp_path)
    (tmp_path / "unexpected.txt").touch()
    with unittest.TestCase().assertRaisesRegex(
        ValueError, "unexpected release artifact"
    ):
        verify_manifest(tmp_path)


def test_publish_manifest_requires_all_free_threaded_evidence(tmp_path: Path) -> None:
    write_complete_manifest_fixture(tmp_path)
    next(tmp_path.rglob("free-threaded-evidence-macos-latest.json")).unlink()
    with unittest.TestCase().assertRaisesRegex(
        ValueError, "free-threaded evidence matrix mismatch"
    ):
        verify_manifest(tmp_path)


def test_publish_manifest_rejects_invalid_free_threaded_evidence(
    tmp_path: Path,
) -> None:
    write_complete_manifest_fixture(tmp_path)
    next(tmp_path.rglob("free-threaded-evidence-windows-latest.json")).write_text(
        "{}\n"
    )
    with unittest.TestCase().assertRaisesRegex(
        ValueError, "invalid free-threaded evidence"
    ):
        verify_manifest(tmp_path)


def test_publish_manifest_rejects_duplicate_and_orphaned_free_threaded_evidence(
    tmp_path: Path,
) -> None:
    write_complete_manifest_fixture(tmp_path)
    evidence = next(tmp_path.rglob("free-threaded-evidence-ubuntu-22.04.json"))
    duplicate = tmp_path / "duplicate" / evidence.name
    duplicate.parent.mkdir()
    shutil.copy2(evidence, duplicate)
    with unittest.TestCase().assertRaisesRegex(
        ValueError, "free-threaded evidence matrix mismatch"
    ):
        verify_manifest(tmp_path)

    duplicate.unlink()
    evidence.replace(tmp_path / evidence.name)
    with unittest.TestCase().assertRaisesRegex(
        ValueError, "orphaned free-threaded evidence"
    ):
        verify_manifest(tmp_path)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--verify-manifest", type=Path)
    parser.add_argument("--source-commit")
    parser.add_argument("--matrix-result")
    parser.add_argument("--artifact-metadata", type=Path)
    parser.add_argument("--verify-release-set", type=Path)
    parser.add_argument("--manifest", type=Path)
    parser.add_argument("--verify-wheel", type=Path)
    parser.add_argument("--verify-sdist", type=Path)
    parser.add_argument("--installed-smoke", type=Path)
    parser.add_argument("--installed-suite", type=Path)
    parser.add_argument("--accept-windows-tls-issue-1", type=Path, metavar="WHEEL")
    parser.add_argument("--oracle", type=Path)
    parser.add_argument("--compatibility-smoke", choices=["no-detector", "urllib3-1"])
    parser.add_argument("--backend", choices=["default", "trial"])
    parser.add_argument("checkout", nargs="?", type=Path, default=ROOT)
    arguments = parser.parse_args()
    if arguments.accept_windows_tls_issue_1 is not None and (
        arguments.installed_suite is None
        or any(
            (
                arguments.verify_manifest,
                arguments.verify_release_set,
                arguments.verify_wheel,
                arguments.verify_sdist,
                arguments.installed_smoke,
                arguments.compatibility_smoke,
            )
        )
    ):
        parser.error(
            "--accept-windows-tls-issue-1 requires only --installed-suite mode"
        )
    if arguments.verify_manifest:
        if arguments.source_commit is None or arguments.matrix_result is None:
            parser.error(
                "--verify-manifest requires --source-commit and --matrix-result"
            )
        metadata = (
            json.loads(arguments.artifact_metadata.read_text())
            if arguments.artifact_metadata
            else None
        )
        print(
            json.dumps(
                build_publish_manifest(
                    arguments.verify_manifest,
                    source_commit=arguments.source_commit,
                    matrix_result=arguments.matrix_result,
                    artifact_metadata=metadata,
                ),
                sort_keys=True,
            )
        )
        return 0
    if arguments.verify_release_set:
        if arguments.manifest is None or arguments.source_commit is None:
            parser.error("--verify-release-set requires --manifest and --source-commit")
        verify_release_set(
            arguments.verify_release_set,
            arguments.manifest,
            arguments.source_commit,
        )
        return 0
    if arguments.verify_wheel:
        if arguments.source_commit is None:
            parser.error("--verify-wheel requires --source-commit")
        verify_wheel(arguments.verify_wheel, arguments.source_commit)
        return 0
    if arguments.verify_sdist:
        if arguments.source_commit is None:
            parser.error("--verify-sdist requires --source-commit")
        verify_sdist(arguments.verify_sdist, arguments.source_commit)
        return 0
    if arguments.installed_smoke:
        run_installed_smoke(
            arguments.installed_smoke,
            editable=False,
            checkout=arguments.checkout.resolve(),
        )
        return 0
    if arguments.installed_suite:
        if arguments.oracle is None:
            parser.error("--installed-suite requires --oracle")
        run_installed_suite(
            arguments.installed_suite,
            arguments.oracle,
            arguments.checkout.resolve(),
            accept_windows_issue1_wheel=arguments.accept_windows_tls_issue_1,
            source_commit=arguments.source_commit,
        )
        return 0
    if arguments.compatibility_smoke and arguments.backend:
        compatibility_smoke(arguments.compatibility_smoke, arguments.backend)
        return 0
    parser.error("one verification mode is required")
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
