.. Requests Native modification notice: this retained file differs from Requests 2.34.2.

.. _install:

Installing Requests Native
==========================

Version ``1.1.2`` is the first release on PyPI. It runs the same code as
``1.1.1``, which fixed a security bug in uploads that a server answers early.
The Rust crate and the Python package share the name ``requests-native`` and
the version.

Install the stable Rust crate
-----------------------------

Use Rust 1.98.1 or newer and add this dependency to ``Cargo.toml``::

    [dependencies]
    requests-native = "1.1.2"

The Rust import is ``requests_native``. Async clients use Tokio; the blocking
client is available with default features. See the repository README for both
examples.

Install Python from PyPI
------------------------

Create a fresh environment with Python 3.10 or later::

    $ python -m venv .venv

Activate it on Linux or macOS::

    $ . .venv/bin/activate

On Windows, use ``.venv\Scripts\activate.bat`` in Command Prompt or
``.venv\Scripts\Activate.ps1`` in PowerShell. Then install the package::

    $ python -m pip install requests-native

Ready-made wheels cover CPython 3.10 to 3.15 on Linux x86-64 with glibc 2.34 or
later, Windows x86-64 and macOS on Apple silicon, and PyPy 3.11 on Linux and
macOS. On any other system pip builds the source distribution. That needs Rust
1.98.1 from `rustup <https://rustup.rs/>`_ and a native C/C++ compiler, which on
Windows means MSVC Build Tools.

To install an unreleased commit or a tag from source, install the same tools
and Git, then run::

    $ python -m pip install "requests-native @ git+https://github.com/puneet-chandna/requests-native.git@v1.1.2"

Confirm the installed distribution and compatibility identity::

    $ python -c "import requests; from importlib.metadata import version; print(version('requests-native'), requests.__version__, requests.__file__)"

The distribution version is ``1.1.2`` and ``requests.__version__`` is
``2.34.2``. Import it as ``requests``. Python distribution and Requests
compatibility versions intentionally identify different surfaces.

.. warning::

   Do not install this distribution alongside upstream ``requests``. Both own
   the same import paths and can overwrite each other's files. A dependency
   requiring the distribution named ``requests`` can reinstall upstream
   Requests; ``requests-native`` does not satisfy that package requirement.

Current Windows checks passed without accepted TLS failures. Historical
`issue #1 <https://github.com/puneet-chandna/requests-native/issues/1>`_ remains
open without a reproduced cause; those checks do not prove it fixed. Test
integrations with your own workload and see the `readiness record
<https://github.com/puneet-chandna/requests-native/blob/main/docs/dev/release-readiness.md>`_ for qualification details.

Historical Python beta wheels
-----------------------------

The older `v1.0.0-beta release
<https://github.com/puneet-chandna/requests-native/releases/tag/v1.0.0-beta>`_
retains its original ``1.0.0b1`` wheels for Linux x86-64, Windows x86-64 and
macOS Apple silicon, plus its original source archive and validation manifest.
These are historical beta artifacts, not stable 1.1.2 wheels. Prefer the
PyPI release above. To try a beta wheel, use a separate fresh environment
and install the downloaded file with ``python -m pip install /path/to/downloaded.whl``.

To install official PSF Requests from PyPI instead, follow the
`upstream installation guide <https://requests.readthedocs.io/en/latest/user/install/>`_.
