<!-- Requests Native modification notice: this retained file differs from Requests 2.34.2. -->
<p align="center">
  <img src="https://raw.githubusercontent.com/puneet-chandna/requests-native/main/docs/assets/logo.png" alt="Requests Native" width="250">
</p>

<h1 align="center">Requests Native</h1>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/blob/main/README.md">English</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.es.md">Español</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.zh-CN.md">简体中文</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.fr.md">Français</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.hi.md">हिन्दी</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.ja.md">日本語</a>
</p>

<p align="center">
The Python <code>requests</code> API on a Rust HTTP engine, also available directly as async and blocking Rust clients.<br>
Connection pooling, configurable timeouts, proxies, TLS settings, and streaming request and response bodies.
</p>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.2">1.1.2 release</a> ·
<a href="https://pypi.org/project/requests-native/">PyPI</a> ·
<a href="https://crates.io/crates/requests-native">crates.io</a> ·
<a href="https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst">Installation</a> ·
<a href="https://github.com/puneet-chandna/requests-native/issues">Issues</a>
</p>

> **New in 1.1.2:** first release on PyPI. It runs the same code as [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1), which fixed a security bug triggered by early server responses during uploads and made reused connections faster for Python and blocking Rust.

## Rust

Use **Rust 1.98.1 or newer** and add:

```toml
[dependencies]
requests-native = "1.1.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] } # only needed for async
```

The crate name is `requests-native`; import it as `requests_native`.
The blocking client is included by default.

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

Keep one `Client` and use it for all requests to benefit from connection pooling.

## Python

Requires **Python 3.10 or newer**. Install into a fresh virtual environment:

```console
python -m venv .venv
source .venv/bin/activate
# on Windows PowerShell, run this instead: .venv\Scripts\Activate.ps1
python -m pip install requests-native
```

Prebuilt wheels are available for:

- **CPython 3.10 to 3.15:** Linux x86-64 (glibc 2.34 or newer), Windows x86-64 and macOS on Apple silicon
- **PyPy 3.11:** Linux x86-64 (glibc 2.34 or newer) and macOS on Apple silicon

On other systems pip builds from source, which needs [Rust 1.98.1 or newer](https://rustup.rs/) and a C/C++ compiler.

Then use the `requests` API you already know:

```python
import requests

with requests.Session() as session:
    response = session.get("https://httpbin.org/get", timeout=10)
    response.raise_for_status()
    print(response.json())
```

The installed package is `requests-native` **1.1.2**. `import requests` and
`requests.__version__ == "2.34.2"` stay the same for compatibility with Requests.

> [!IMPORTANT]
> **Keep this environment separate from upstream `requests`.** Both packages install to the same `requests` import path, so a dependency that requires `requests` can overwrite this package with upstream Requests. See [installation details](https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst).

Current Windows checks pass with no TLS failures. An older intermittent failure, [issue #1](https://github.com/puneet-chandna/requests-native/issues/1), was never reproduced and remains open.

## Performance

**From Python, median speed by workload was 1.26x to 1.64x original Requests on reused connections and 0.95x to 1.15x on one-off requests.**

Version [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1), which runs the same code as 1.1.2, was compared with original Requests 2.34.2 and version 1.1.0 over local loopback: five paired runs, with 16 matched workloads per client.

| Client | Median vs Requests | Best vs Requests | Peak requests/s | Median vs 1.1.0 |
| --- | --- | --- | --- | --- |
| Rust async | 3.25x | 11.35x | 20,216 | 1.02x |
| Rust blocking | 3.50x | 11.53x | 17,557 | 1.16x |
| Python | 1.20x | 2.33x | 3,195 | 1.97x |

- Each median summarizes the 16 per-workload median throughput ratios across the five pairs.
- Best and peak values are the highest single measurements, not typical performance, and can come from different measurements.
- Gains vary by workload. Some baseline runs were unstable, so the results carry statistical uncertainty.
- See the [methodology](https://github.com/puneet-chandna/requests-native/blob/main/benchmarks/README.md) and the [release evidence](https://github.com/puneet-chandna/requests-native/blob/main/docs/dev/release-readiness.md).

## Compatibility and development

Built-in `Session` and `HTTPAdapter` traffic uses the native Rust transport. Custom
adapters, subclasses, monkeypatched or reconfigured `requests` and urllib3 objects,
and unsupported extensions fall back to Python before native I/O, with two known exceptions:

- Replacing `socket.socket`, `socket.getaddrinfo` or urllib3's `create_connection` is **not detected**. Tools that block, redirect or record network access this way do not see native requests.
- Rewriting an existing function's `__code__` in place is only detected with `REQUESTS_NATIVE_STRICT_ADMISSION=1`; see the [porting guide](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md).

Test integrations with your own workload before deploying.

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
contributor record. See [LICENSE](https://github.com/puneet-chandna/requests-native/blob/main/LICENSE), [NOTICE](https://github.com/puneet-chandna/requests-native/blob/main/NOTICE),
[AUTHORS.rst](https://github.com/puneet-chandna/requests-native/blob/main/AUTHORS.rst), [runtime notices](https://github.com/puneet-chandna/requests-native/blob/main/RUST_RUNTIME_NOTICES.html) and
[HISTORY.md](https://github.com/puneet-chandna/requests-native/blob/main/HISTORY.md).
