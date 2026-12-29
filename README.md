<!-- Requests Native modification notice: this retained file differs from Requests 2.34.2. -->
<p align="center">
  <img src="https://raw.githubusercontent.com/puneet-chandna/requests-native/main/docs/assets/logo.png" alt="Requests Native" width="250">
</p>

<h1 align="center">Requests Native</h1>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/blob/main/README.md">English</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.es.md">Español</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.zh-CN.md">简体中文</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.fr.md">Français</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.hi.md">हिन्दी</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.ja.md">日本語</a>
</p>

<p align="center">
Requests Native brings the familiar Python <code>requests</code> API to a shared Rust HTTP core.
The same core is available directly as native async and blocking clients for Rust.
Both Rust clients support connection pooling, configurable timeouts, proxy and TLS settings,
and streaming request and response bodies.
</p>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.0">1.1.0 release</a> ·
<a href="https://crates.io/crates/requests-native">crates.io</a> ·
<a href="https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst">Installation</a> · <a href="https://github.com/puneet-chandna/requests-native/issues">Issues</a>

</p>

## Rust: stable 1.1.0

This release lowers per-request cost in the blocking and Python paths. The public API is unchanged.

Use **Rust 1.98.1 or newer** and add:

```toml
[dependencies]
requests-native = "1.1.0"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

The crate name is `requests-native`; the library import is `requests_native`.
Tokio is needed for the async example. The blocking client is included by default.

### Async

```rust
use requests_native::Client;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new()?;
    let response = client.get("https://httpbin.org/get").send().await?;
    println!("{}", response.text().await?);
    Ok(())
}
```

### Blocking

```rust
use requests_native::blocking::Client;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new()?;
    let response = client.get("https://httpbin.org/get").send()?;
    println!("{}", response.text()?);
    Ok(())
}
```

Reuse a client to reuse its connection pool.

## Python: install the 1.1.0 source

PyPI publication is planned for the coming days; publishing setup is being
finalized. The Python distribution is **not published to PyPI** yet; use the
`v1.1.0` source now. This release does not include stable Python wheels.

You need **CPython 3.10+**, Git, the repository-pinned **Rust 1.98.1** toolchain,
and a native C/C++ compiler (MSVC Build Tools on Windows). Install Rust through
[rustup](https://rustup.rs/), then create a fresh environment:

```console
rustup toolchain install 1.98.1 --profile minimal
python -m venv .venv
```

Activate it on Linux/macOS:

```console
source .venv/bin/activate
```

Or in Windows PowerShell:

```powershell
.venv\Scripts\Activate.ps1
```

Install the tagged source:

```console
python -m pip install "requests-native @ git+https://github.com/puneet-chandna/requests-native.git@v1.1.0"
```

Use the familiar API:

```python
import requests

with requests.Session() as session:
    response = session.get("https://httpbin.org/get", timeout=10)
    response.raise_for_status()
    print(response.json())
```

The distribution is `requests-native` **1.1.0**; `import requests` and
`requests.__version__ == "2.34.2"` retain the Requests compatibility identity.

**Use a separate environment from upstream `requests`.** Both distributions
own the same import paths; dependencies on the package named `requests` can
reinstall upstream Requests. See [installation details](https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst).

Current Windows checks passed without accepted TLS failures; the unreproduced historical [issue #1](https://github.com/puneet-chandna/requests-native/issues/1) remains open.

## Performance

The published 1.0.0 Rust core was measured in a local loopback comparison in five pairs, with 16 matched workloads per native client.
Version [1.1.0](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.0) changes the runtime; these figures describe 1.0.0, not a new measurement.

| Native client | Median throughput ratio vs original Requests | Max observed throughput ratio vs original Requests | Peak observed throughput (requests/s) | Median throughput ratio vs beta |
| --- | --- | --- | --- | --- |
| Async | 2.65x | 11.92x | 13,479 | 1.005x |
| Blocking | 2.23x | 9.96x | 10,513 | 1.055x |

Median ratios summarize the 16 per-workload median ratios across five pairs.
Peaks are the highest single-report observations, not typical performance; the maximum ratio and peak requests/s can come from different observations.
Gains vary by workload; unstable oracle controls leave statistical uncertainty.
These figures are for the native Rust clients. Called from Python, 1.1.0 is still slower than original Requests: about half its throughput in one local run. The unreleased source on `main` changes that: in a local run it reached 1.1 to 1.5 times the throughput of original Requests on reused connections, and 0.94 to 1.09 times for one-off requests.
See the [methodology](https://github.com/puneet-chandna/requests-native/blob/main/benchmarks/README.md) and [exact-source evidence](https://github.com/puneet-chandna/requests-native/blob/main/docs/dev/release-readiness.md).

## Compatibility and development

Built-in `Session`/`HTTPAdapter` traffic uses the native transport. Custom
adapters, subclasses, monkeypatched or reconfigured urllib3 objects and
unsupported extension behavior fall back to Python before native I/O. Rewriting
an existing function's `__code__` in place is only detected with
`REQUESTS_NATIVE_STRICT_ADMISSION=1`; see the [porting guide](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md).
Test integrations with your own workload.

See the [API compatibility inventory](https://github.com/puneet-chandna/requests-native/blob/main/API_COMPATIBILITY.tsv),
[porting guide](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md) and
[contributing guide](https://github.com/puneet-chandna/requests-native/blob/main/.github/CONTRIBUTING.md).
Report vulnerabilities through the [security policy](https://github.com/puneet-chandna/requests-native/blob/main/.github/SECURITY.md).

## Attribution

Requests Native is an **unofficial, independent** rewrite of
[PSF Requests](https://github.com/psf/requests), maintained by
[Puneet Chandna](https://github.com/puneet-chandna). It is not affiliated with or
endorsed by the Python Software Foundation or upstream Requests maintainers.

The derivative retains Apache-2.0 licensing, notices, history and the original
contributor record. See [LICENSE](LICENSE), [NOTICE](NOTICE),
[AUTHORS.rst](AUTHORS.rst), [runtime notices](RUST_RUNTIME_NOTICES.html) and
[HISTORY.md](https://github.com/puneet-chandna/requests-native/blob/main/HISTORY.md).
