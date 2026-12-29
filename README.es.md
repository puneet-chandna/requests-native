<!-- Requests Native modification notice: this retained file differs from Requests 2.34.2. -->
<p align="center">
  <img src="https://raw.githubusercontent.com/puneet-chandna/requests-native/main/docs/assets/logo.png" alt="Requests Native" width="250">
</p>

<h1 align="center">Requests Native</h1>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/blob/main/README.md">English</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.es.md">Español</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.zh-CN.md">简体中文</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.fr.md">Français</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.hi.md">हिन्दी</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.ja.md">日本語</a>
</p>

<p align="center">
La API de Python <code>requests</code> sobre un motor HTTP en Rust, disponible también directamente como clientes de Rust asíncronos y bloqueantes.<br>
Grupos de conexiones, tiempos de espera configurables, proxies, ajustes de TLS y cuerpos de solicitud y respuesta en streaming.
</p>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.2">Versión 1.1.2</a> ·
<a href="https://pypi.org/project/requests-native/">PyPI</a> ·
<a href="https://crates.io/crates/requests-native">crates.io</a> ·
<a href="https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst">Instalación</a> ·
<a href="https://github.com/puneet-chandna/requests-native/issues">Incidencias</a>
</p>

> **Novedades de 1.1.2:** primera versión en PyPI. Ejecuta el mismo código que [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1), que corrigió un fallo de seguridad provocado por respuestas anticipadas del servidor durante las subidas y aceleró las conexiones reutilizadas en Python y en el cliente bloqueante de Rust.

## Rust

Usa **Rust 1.98.1 o posterior** y añade:

```toml
[dependencies]
requests-native = "1.1.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] } # solo para el cliente asíncrono
```

El crate se llama `requests-native`; impórtalo como `requests_native`.
El cliente bloqueante está incluido de forma predeterminada.

### Asíncrono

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

### Bloqueante

```rust
use requests_native::blocking::Client;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new()?;
    let response = client.get("https://httpbin.org/get").send()?;
    println!("{}", response.text()?);
    Ok(())
}
```

Usa un mismo `Client` para todas las solicitudes y aprovecharás su grupo de conexiones.

## Python

Requiere **Python 3.10 o posterior**. Instálalo en un entorno virtual nuevo:

```console
python -m venv .venv
source .venv/bin/activate
# en Windows PowerShell, ejecuta esto en su lugar: .venv\Scripts\Activate.ps1
python -m pip install requests-native
```

Hay wheels precompilados para:

- **CPython 3.10 a 3.15:** Linux x86-64 (glibc 2.34 o posterior), Windows x86-64 y macOS con Apple silicon
- **PyPy 3.11:** Linux x86-64 (glibc 2.34 o posterior) y macOS con Apple silicon

En otros sistemas, pip compila el código fuente, para lo que se necesita [Rust 1.98.1 o posterior](https://rustup.rs/) y un compilador de C/C++.

Después, usa la API de `requests` que ya conoces:

```python
import requests

with requests.Session() as session:
    response = session.get("https://httpbin.org/get", timeout=10)
    response.raise_for_status()
    print(response.json())
```

El paquete instalado es `requests-native` **1.1.2**. `import requests` y
`requests.__version__ == "2.34.2"` no cambian, por compatibilidad con Requests.

> [!IMPORTANT]
> **Mantén este entorno separado del paquete `requests` original.** Ambos paquetes se instalan en la misma ruta de importación `requests`, así que una dependencia que requiera `requests` puede sobrescribir este paquete con Requests original. Consulta los [detalles de instalación](https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst).

Las comprobaciones actuales de Windows pasan sin fallos de TLS. Un fallo intermitente anterior, la [incidencia #1](https://github.com/puneet-chandna/requests-native/issues/1), nunca se reprodujo y sigue abierto.

## Rendimiento

**Desde Python, la velocidad mediana por carga de trabajo fue de 1.26x a 1.64x la de Requests original con conexiones reutilizadas y de 0.95x a 1.15x en solicitudes aisladas.**

La versión [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1), que ejecuta el mismo código que 1.1.2, se comparó con Requests original 2.34.2 y con la versión 1.1.0 por loopback local: cinco pares de mediciones, con 16 cargas de trabajo equivalentes por cliente.

| Cliente | Mediana vs. Requests | Mejor vs. Requests | Pico (solicitudes/s) | Mediana vs. 1.1.0 |
| --- | --- | --- | --- | --- |
| Rust asíncrono | 3.25x | 11.35x | 20,216 | 1.02x |
| Rust bloqueante | 3.50x | 11.53x | 17,557 | 1.16x |
| Python | 1.20x | 2.33x | 3,195 | 1.97x |

- Cada mediana resume las 16 razones medianas de rendimiento por carga de trabajo en los cinco pares.
- Los valores de mejor y pico son las mediciones individuales más altas, no el rendimiento típico, y pueden proceder de mediciones distintas.
- Las mejoras varían según la carga. Algunas mediciones de referencia fueron inestables, por lo que los resultados tienen incertidumbre estadística.
- Consulta la [metodología](https://github.com/puneet-chandna/requests-native/blob/main/benchmarks/README.md) y las [pruebas de la versión](https://github.com/puneet-chandna/requests-native/blob/main/docs/dev/release-readiness.md).

## Compatibilidad y desarrollo

El tráfico de los componentes integrados `Session` y `HTTPAdapter` usa el transporte nativo en Rust. Los adaptadores
personalizados, las subclases, los objetos de `requests` y urllib3 modificados con monkeypatching o reconfigurados
y las extensiones no compatibles recurren a Python antes de la E/S nativa, con dos excepciones conocidas:

- Reemplazar `socket.socket`, `socket.getaddrinfo` o `create_connection` de urllib3 **no se detecta**. Las herramientas que bloquean, redirigen o registran el acceso a la red de esta forma no ven las solicitudes nativas.
- Reescribir en el sitio el `__code__` de una función existente solo se detecta con `REQUESTS_NATIVE_STRICT_ADMISSION=1`; consulta la [guía de migración](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md).

Prueba tus integraciones con tu propia carga de trabajo antes de desplegarlas.

Consulta el [inventario de compatibilidad de la API](https://github.com/puneet-chandna/requests-native/blob/main/API_COMPATIBILITY.tsv),
la [guía de migración](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md) y
la [guía de contribución](https://github.com/puneet-chandna/requests-native/blob/main/.github/CONTRIBUTING.md).
Informa de vulnerabilidades siguiendo la [política de seguridad](https://github.com/puneet-chandna/requests-native/blob/main/.github/SECURITY.md).

## Atribución

Requests Native es una reescritura **no oficial e independiente** de
[PSF Requests](https://github.com/psf/requests), mantenida por
[Puneet Chandna](https://github.com/puneet-chandna). No está afiliada a la Python Software Foundation
ni a los responsables de Requests original, ni cuenta con su respaldo.

La obra derivada conserva la licencia Apache-2.0, los avisos, el historial y el registro
original de colaboradores. Consulta [LICENSE](https://github.com/puneet-chandna/requests-native/blob/main/LICENSE), [NOTICE](https://github.com/puneet-chandna/requests-native/blob/main/NOTICE),
[AUTHORS.rst](https://github.com/puneet-chandna/requests-native/blob/main/AUTHORS.rst), los [avisos del entorno de ejecución](https://github.com/puneet-chandna/requests-native/blob/main/RUST_RUNTIME_NOTICES.html) e
[HISTORY.md](https://github.com/puneet-chandna/requests-native/blob/main/HISTORY.md).
