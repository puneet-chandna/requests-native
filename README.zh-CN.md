<!-- Requests Native modification notice: this retained file differs from Requests 2.34.2. -->
<p align="center">
  <img src="https://raw.githubusercontent.com/puneet-chandna/requests-native/main/docs/assets/logo.png" alt="Requests Native" width="250">
</p>

<h1 align="center">Requests Native</h1>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/blob/main/README.md">English</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.es.md">Español</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.zh-CN.md">简体中文</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.fr.md">Français</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.hi.md">हिन्दी</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.ja.md">日本語</a>
</p>

<p align="center">
在 Rust HTTP 引擎上运行 Python <code>requests</code> API，也可以直接作为异步和阻塞 Rust 客户端使用。<br>
支持连接池、可配置的超时、代理、TLS 设置，以及流式请求体和响应体。
</p>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.2">1.1.2 版本</a> ·
<a href="https://pypi.org/project/requests-native/">PyPI</a> ·
<a href="https://crates.io/crates/requests-native">crates.io</a> ·
<a href="https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst">安装</a> ·
<a href="https://github.com/puneet-chandna/requests-native/issues">问题反馈</a>
</p>

> **1.1.2 新变化：** 首次发布到 PyPI。代码与 [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1) 相同；1.1.1 修复了上传期间服务器提前响应时触发的安全漏洞，并加快了 Python 和阻塞 Rust 客户端复用连接时的速度。

## Rust

请使用 **Rust 1.98.1 或更高版本**，并添加：

```toml
[dependencies]
requests-native = "1.1.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] } # 仅异步客户端需要
```

crate 名称为 `requests-native`，导入时使用 `requests_native`。
默认已包含阻塞客户端。

### 异步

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

### 阻塞

```rust
use requests_native::blocking::Client;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new()?;
    let response = client.get("https://httpbin.org/get").send()?;
    println!("{}", response.text()?);
    Ok(())
}
```

所有请求使用同一个 `Client`，即可利用连接池。

## Python

需要 **Python 3.10 或更高版本**。请安装到新的虚拟环境中：

```console
python -m venv .venv
source .venv/bin/activate
# 在 Windows PowerShell 中改为运行： .venv\Scripts\Activate.ps1
python -m pip install requests-native
```

预编译 wheel 支持：

- **CPython 3.10 至 3.15：** Linux x86-64（glibc 2.34 或更高版本）、Windows x86-64 和搭载 Apple 芯片的 macOS
- **PyPy 3.11：** Linux x86-64（glibc 2.34 或更高版本）和搭载 Apple 芯片的 macOS

在其他系统上，pip 会从源码构建，需要 [Rust 1.98.1 或更高版本](https://rustup.rs/)和 C/C++ 编译器。

然后照常使用您熟悉的 `requests` API：

```python
import requests

with requests.Session() as session:
    response = session.get("https://httpbin.org/get", timeout=10)
    response.raise_for_status()
    print(response.json())
```

安装的软件包是 `requests-native` **1.1.2**。为保持与 Requests 兼容，`import requests` 和
`requests.__version__ == "2.34.2"` 保持不变。

> [!IMPORTANT]
> **请将此环境与上游 `requests` 分开。** 两个软件包都安装到同一个 `requests` 导入路径，因此依赖 `requests` 的软件包可能会用上游 Requests 覆盖本软件包。请参阅[安装说明](https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst)。

当前 Windows 检查全部通过，没有 TLS 失败。早期的一个偶发失败（[问题 #1](https://github.com/puneet-chandna/requests-native/issues/1)）一直未能复现，目前仍未关闭。

## 性能

**从 Python 调用时，各工作负载的速度中位数在复用连接时为原版 Requests 的 1.26x 至 1.64x，单次请求时为 0.95x 至 1.15x。**

[1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1) 的代码与 1.1.2 相同。我们通过本地回环将其与原版 Requests 2.34.2 及 1.1.0 版进行了比较：共五组配对测量，每个客户端各有 16 项对应的工作负载。

| 客户端 | 中位数（对比 Requests） | 最高（对比 Requests） | 峰值（请求/秒） | 中位数（对比 1.1.0） |
| --- | --- | --- | --- | --- |
| Rust 异步 | 3.25x | 11.35x | 20,216 | 1.02x |
| Rust 阻塞 | 3.50x | 11.53x | 17,557 | 1.16x |
| Python | 1.20x | 2.33x | 3,195 | 1.97x |

- 每个中位数汇总了五组配对测量中 16 项工作负载各自的吞吐量比值中位数。
- 最高值和峰值是单次测量的最高结果，不代表典型性能，并且可能来自不同测量。
- 提升幅度随工作负载而异。部分基准测量不稳定，因此结果存在统计不确定性。
- 请参阅[测量方法](https://github.com/puneet-chandna/requests-native/blob/main/benchmarks/README.md)和[发布证据](https://github.com/puneet-chandna/requests-native/blob/main/docs/dev/release-readiness.md)。

## 兼容性与开发

内置 `Session` 和 `HTTPAdapter` 的请求使用 Rust 原生传输。自定义适配器、子类、
经过猴子补丁或重新配置的 `requests` 和 urllib3 对象，以及不受支持的扩展，
会在原生 I/O 开始前回退到 Python，但有两种已知例外：

- 替换 `socket.socket`、`socket.getaddrinfo` 或 urllib3 的 `create_connection` **不会被检测到**。以这种方式拦截、重定向或记录网络访问的工具看不到原生请求。
- 原地改写现有函数的 `__code__` 只有在设置 `REQUESTS_NATIVE_STRICT_ADMISSION=1` 时才会被检测到；请参阅[移植指南](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md)。

部署前，请使用自己的工作负载测试集成。

请参阅 [API 兼容性清单](https://github.com/puneet-chandna/requests-native/blob/main/API_COMPATIBILITY.tsv)、
[移植指南](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md)和
[贡献指南](https://github.com/puneet-chandna/requests-native/blob/main/.github/CONTRIBUTING.md)。
请通过[安全政策](https://github.com/puneet-chandna/requests-native/blob/main/.github/SECURITY.md)报告漏洞。

## 致谢与归属

Requests Native 是 [PSF Requests](https://github.com/psf/requests) 的**非官方、独立**重写版本，
由 [Puneet Chandna](https://github.com/puneet-chandna) 维护。
本项目与 Python Software Foundation 或上游 Requests 维护者没有隶属关系，
也未获得其背书。

本衍生项目保留 Apache-2.0 许可证、声明、历史记录和原始贡献者记录。
请参阅 [LICENSE](https://github.com/puneet-chandna/requests-native/blob/main/LICENSE)、[NOTICE](https://github.com/puneet-chandna/requests-native/blob/main/NOTICE)、
[AUTHORS.rst](https://github.com/puneet-chandna/requests-native/blob/main/AUTHORS.rst)、[运行时声明](https://github.com/puneet-chandna/requests-native/blob/main/RUST_RUNTIME_NOTICES.html)和
[HISTORY.md](https://github.com/puneet-chandna/requests-native/blob/main/HISTORY.md)。
