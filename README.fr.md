<!-- Requests Native modification notice: this retained file differs from Requests 2.34.2. -->
<p align="center">
  <img src="https://raw.githubusercontent.com/puneet-chandna/requests-native/main/docs/assets/logo.png" alt="Requests Native" width="250">
</p>

<h1 align="center">Requests Native</h1>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/blob/main/README.md">English</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.es.md">Español</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.zh-CN.md">简体中文</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.fr.md">Français</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.hi.md">हिन्दी</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.ja.md">日本語</a>
</p>

<p align="center">
L'API Python <code>requests</code> sur un moteur HTTP en Rust, aussi disponible directement sous forme de clients Rust asynchrones et bloquants.<br>
Pools de connexions, délais d'attente configurables, proxys, réglages TLS et transmission en flux des corps de requêtes et de réponses.
</p>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.2">Version 1.1.2</a> ·
<a href="https://pypi.org/project/requests-native/">PyPI</a> ·
<a href="https://crates.io/crates/requests-native">crates.io</a> ·
<a href="https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst">Installation</a> ·
<a href="https://github.com/puneet-chandna/requests-native/issues">Signalement de problèmes</a>
</p>

> **Nouveau dans la 1.1.2 :** première version publiée sur PyPI. Elle exécute le même code que la [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1), qui corrigeait une faille de sécurité déclenchée par une réponse anticipée du serveur pendant un envoi et accélérait les connexions réutilisées pour Python et le client Rust bloquant.

## Rust

Utilisez **Rust 1.98.1 ou une version plus récente** et ajoutez :

```toml
[dependencies]
requests-native = "1.1.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] } # uniquement pour le client asynchrone
```

La crate s'appelle `requests-native` ; importez-la sous le nom `requests_native`.
Le client bloquant est inclus par défaut.

### Asynchrone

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

### Bloquant

```rust
use requests_native::blocking::Client;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new()?;
    let response = client.get("https://httpbin.org/get").send()?;
    println!("{}", response.text()?);
    Ok(())
}
```

Gardez un même `Client` pour toutes vos requêtes afin de profiter de son pool de connexions.

## Python

Nécessite **Python 3.10 ou plus récent**. Installez le paquet dans un nouvel environnement virtuel :

```console
python -m venv .venv
source .venv/bin/activate
# sous Windows PowerShell, exécutez plutôt : .venv\Scripts\Activate.ps1
python -m pip install requests-native
```

Des wheels précompilés sont disponibles pour :

- **CPython 3.10 à 3.15 :** Linux x86-64 (glibc 2.34 ou plus récente), Windows x86-64 et macOS sur Apple silicon
- **PyPy 3.11 :** Linux x86-64 (glibc 2.34 ou plus récente) et macOS sur Apple silicon

Sur les autres systèmes, pip compile les sources, ce qui demande [Rust 1.98.1 ou plus récent](https://rustup.rs/) et un compilateur C/C++.

Utilisez ensuite l'API `requests` que vous connaissez déjà :

```python
import requests

with requests.Session() as session:
    response = session.get("https://httpbin.org/get", timeout=10)
    response.raise_for_status()
    print(response.json())
```

Le paquet installé est `requests-native` **1.1.2**. `import requests` et
`requests.__version__ == "2.34.2"` ne changent pas, pour rester compatibles avec Requests.

> [!IMPORTANT]
> **Gardez cet environnement séparé de `requests` amont.** Les deux paquets s'installent sous le même chemin d'importation `requests` : une dépendance qui exige `requests` peut donc remplacer ce paquet par Requests amont. Consultez les [détails d'installation](https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst).

Les vérifications Windows actuelles réussissent sans aucun échec TLS. Un ancien échec intermittent, le [problème #1](https://github.com/puneet-chandna/requests-native/issues/1), n'a jamais été reproduit et reste ouvert.

## Performances

**Depuis Python, la vitesse médiane par charge de travail a atteint 1.26x à 1.64x celle de Requests d'origine avec des connexions réutilisées et 0.95x à 1.15x pour des requêtes isolées.**

La version [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1), qui exécute le même code que la 1.1.2, a été comparée à Requests d'origine 2.34.2 et à la version 1.1.0 en boucle locale : cinq paires de mesures, avec 16 charges de travail correspondantes pour chaque client.

| Client | Médiane vs Requests | Meilleur vs Requests | Pic (requêtes/s) | Médiane vs 1.1.0 |
| --- | --- | --- | --- | --- |
| Rust asynchrone | 3.25x | 11.35x | 20,216 | 1.02x |
| Rust bloquant | 3.50x | 11.53x | 17,557 | 1.16x |
| Python | 1.20x | 2.33x | 3,195 | 1.97x |

- Chaque médiane résume les 16 rapports de débit médians par charge de travail sur les cinq paires.
- Les valeurs « meilleur » et « pic » sont les mesures individuelles les plus élevées, pas les performances typiques, et peuvent provenir de mesures différentes.
- Les gains varient selon la charge de travail. Certaines mesures de référence étaient instables ; les résultats comportent donc une incertitude statistique.
- Consultez la [méthodologie](https://github.com/puneet-chandna/requests-native/blob/main/benchmarks/README.md) et les [preuves de la version](https://github.com/puneet-chandna/requests-native/blob/main/docs/dev/release-readiness.md).

## Compatibilité et développement

Les requêtes des classes intégrées `Session` et `HTTPAdapter` utilisent le transport natif en Rust. Les adaptateurs
personnalisés, les sous-classes, les objets `requests` et urllib3 modifiés par monkeypatching ou reconfigurés
et les extensions non prises en charge reviennent à Python avant les E/S natives, à deux exceptions connues près :

- Le remplacement de `socket.socket`, de `socket.getaddrinfo` ou de `create_connection` d'urllib3 **n'est pas détecté**. Les outils qui bloquent, redirigent ou enregistrent ainsi l'accès au réseau ne voient pas les requêtes natives.
- La réécriture sur place du `__code__` d'une fonction existante n'est détectée qu'avec `REQUESTS_NATIVE_STRICT_ADMISSION=1` ; consultez le [guide de portage](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md).

Testez vos intégrations avec votre propre charge de travail avant de les déployer.

Consultez l'[inventaire de compatibilité de l'API](https://github.com/puneet-chandna/requests-native/blob/main/API_COMPATIBILITY.tsv),
le [guide de portage](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md) et
le [guide de contribution](https://github.com/puneet-chandna/requests-native/blob/main/.github/CONTRIBUTING.md).
Signalez les vulnérabilités en suivant la [politique de sécurité](https://github.com/puneet-chandna/requests-native/blob/main/.github/SECURITY.md).

## Attribution

Requests Native est une réécriture **non officielle et indépendante** de
[PSF Requests](https://github.com/psf/requests), maintenue par
[Puneet Chandna](https://github.com/puneet-chandna). Le projet n'est affilié ni à la
Python Software Foundation ni aux mainteneurs de Requests amont, et n'est pas approuvé par eux.

Ce projet dérivé conserve la licence Apache-2.0, les notices, l'historique et la liste
des contributeurs d'origine. Consultez [LICENSE](https://github.com/puneet-chandna/requests-native/blob/main/LICENSE), [NOTICE](https://github.com/puneet-chandna/requests-native/blob/main/NOTICE),
[AUTHORS.rst](https://github.com/puneet-chandna/requests-native/blob/main/AUTHORS.rst), les [notices des composants d'exécution](https://github.com/puneet-chandna/requests-native/blob/main/RUST_RUNTIME_NOTICES.html) et
[HISTORY.md](https://github.com/puneet-chandna/requests-native/blob/main/HISTORY.md).
