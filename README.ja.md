<!-- Requests Native modification notice: this retained file differs from Requests 2.34.2. -->
<p align="center">
  <img src="https://raw.githubusercontent.com/puneet-chandna/requests-native/main/docs/assets/logo.png" alt="Requests Native" width="250">
</p>

<h1 align="center">Requests Native</h1>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/blob/main/README.md">English</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.es.md">Español</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.zh-CN.md">简体中文</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.fr.md">Français</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.hi.md">हिन्दी</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.ja.md">日本語</a>
</p>

<p align="center">
Python の <code>requests</code> API を Rust 製の HTTP エンジンで動かします。同じエンジンを、非同期とブロッキングの Rust クライアントとして直接使うこともできます。<br>
接続プール、設定可能なタイムアウト、プロキシ、TLS 設定、リクエストとレスポンスのボディのストリーミングに対応しています。
</p>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.2">1.1.2 リリース</a> ·
<a href="https://pypi.org/project/requests-native/">PyPI</a> ·
<a href="https://crates.io/crates/requests-native">crates.io</a> ·
<a href="https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst">インストール</a> ·
<a href="https://github.com/puneet-chandna/requests-native/issues">Issue</a>
</p>

> **1.1.2 の新着情報：** PyPI で公開する最初のリリースです。コードは [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1) と同じです。1.1.1 では、アップロード中にサーバーが早期に応答すると発生するセキュリティ上の不具合を修正し、Python とブロッキング Rust で接続を再利用する場合の処理を高速化しました。

## Rust

**Rust 1.98.1 以降**を使い、次の依存関係を追加してください。

```toml
[dependencies]
requests-native = "1.1.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] } # 非同期の場合のみ必要
```

クレート名は `requests-native` で、`requests_native` としてインポートします。
ブロッキングクライアントはデフォルトで含まれています。

### 非同期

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

### ブロッキング

```rust
use requests_native::blocking::Client;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new()?;
    let response = client.get("https://httpbin.org/get").send()?;
    println!("{}", response.text()?);
    Ok(())
}
```

接続プールを活用するには、すべてのリクエストで同じ `Client` を使ってください。

## Python

**Python 3.10 以降**が必要です。新しい仮想環境にインストールしてください。

```console
python -m venv .venv
source .venv/bin/activate
# Windows PowerShell では、代わりに次を実行します： .venv\Scripts\Activate.ps1
python -m pip install requests-native
```

ビルド済みの wheel は次の環境に対応しています。

- **CPython 3.10～3.15：** Linux x86-64（glibc 2.34 以降）、Windows x86-64、Apple シリコンの macOS
- **PyPy 3.11：** Linux x86-64（glibc 2.34 以降）、Apple シリコンの macOS

それ以外の環境では pip がソースからビルドするため、[Rust 1.98.1 以降](https://rustup.rs/)と C/C++ コンパイラが必要です。

あとは、使い慣れた `requests` API をそのまま使えます。

```python
import requests

with requests.Session() as session:
    response = session.get("https://httpbin.org/get", timeout=10)
    response.raise_for_status()
    print(response.json())
```

インストールされるパッケージは `requests-native` **1.1.2** です。Requests との互換性のため、`import requests` と
`requests.__version__ == "2.34.2"` は変わりません。

> [!IMPORTANT]
> **この環境は元の `requests` と分けてください。** 両方のパッケージが同じ `requests` のインポートパスにインストールされるため、`requests` を必要とする依存関係によって、このパッケージが元の Requests で上書きされることがあります。[インストールの詳細](https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst)を参照してください。

現在の Windows 検証は、TLS の失敗なしで通過しています。過去に断続的に発生した失敗（[Issue #1](https://github.com/puneet-chandna/requests-native/issues/1)）は再現できておらず、未解決のままです。

## 性能

**Python から呼び出した場合、ワークロードごとの速度の中央値は、接続を再利用すると元の Requests の 1.26x～1.64x、単発リクエストでは 0.95x～1.15x でした。**

1.1.2 と同じコードの [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1) を、ローカルのループバック環境で元の Requests 2.34.2 およびバージョン 1.1.0 と比較しました。測定は五組で、各クライアントに対応する 16 種類のワークロードを使いました。

| クライアント | 中央値（対 Requests） | 最高値（対 Requests） | ピーク（リクエスト/秒） | 中央値（対 1.1.0） |
| --- | --- | --- | --- | --- |
| Rust 非同期 | 3.25x | 11.35x | 20,216 | 1.02x |
| Rust ブロッキング | 3.50x | 11.53x | 17,557 | 1.16x |
| Python | 1.20x | 2.33x | 3,195 | 1.97x |

- 中央値は、五組の測定でワークロードごとに求めた 16 個のスループット比の中央値をまとめたものです。
- 最高値とピークは単一測定での最大値であり、通常の性能ではありません。それぞれ異なる測定から得られる場合があります。
- 改善幅はワークロードによって異なります。基準側の測定の一部が不安定だったため、結果には統計的な不確実性があります。
- [測定方法](https://github.com/puneet-chandna/requests-native/blob/main/benchmarks/README.md)と[リリースの検証記録](https://github.com/puneet-chandna/requests-native/blob/main/docs/dev/release-readiness.md)を参照してください。

## 互換性と開発

組み込みの `Session` と `HTTPAdapter` の通信には、Rust のネイティブトランスポートが使われます。
カスタムアダプター、サブクラス、モンキーパッチや再設定をした `requests` と urllib3 のオブジェクト、未対応の拡張は、
ネイティブ I/O の前に Python にフォールバックします。ただし、次の二つの例外が確認されています。

- `socket.socket`、`socket.getaddrinfo`、urllib3 の `create_connection` の置き換えは**検出されません**。この方法でネットワークアクセスを遮断、転送、記録するツールからは、ネイティブのリクエストが見えません。
- 既存の関数の `__code__` を直接書き換えた場合は、`REQUESTS_NATIVE_STRICT_ADMISSION=1` を設定したときだけ検出されます。[移植ガイド](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md)を参照してください。

デプロイする前に、実際のワークロードで連携をテストしてください。

[API 互換性一覧](https://github.com/puneet-chandna/requests-native/blob/main/API_COMPATIBILITY.tsv)、
[移植ガイド](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md)、
[貢献ガイド](https://github.com/puneet-chandna/requests-native/blob/main/.github/CONTRIBUTING.md)を参照してください。
脆弱性は[セキュリティポリシー](https://github.com/puneet-chandna/requests-native/blob/main/.github/SECURITY.md)に従って報告してください。

## クレジット

Requests Native は、[PSF Requests](https://github.com/psf/requests) を
**非公式かつ独立して**書き直したプロジェクトで、
[Puneet Chandna](https://github.com/puneet-chandna) が保守しています。Python Software Foundation
や元の Requests のメンテナーとは提携しておらず、承認を受けているものでもありません。

この派生プロジェクトは、Apache-2.0 ライセンス、通知、履歴、元の貢献者の記録を保持しています。
[LICENSE](https://github.com/puneet-chandna/requests-native/blob/main/LICENSE)、[NOTICE](https://github.com/puneet-chandna/requests-native/blob/main/NOTICE)、
[AUTHORS.rst](https://github.com/puneet-chandna/requests-native/blob/main/AUTHORS.rst)、[ランタイムの通知](https://github.com/puneet-chandna/requests-native/blob/main/RUST_RUNTIME_NOTICES.html)、
[HISTORY.md](https://github.com/puneet-chandna/requests-native/blob/main/HISTORY.md)を参照してください。
