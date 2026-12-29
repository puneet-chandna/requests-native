.. Requests Native modification notice: this retained file differs from Requests 2.34.2.

.. _faq:

Frequently asked questions
==========================

Is this official Requests?
--------------------------

No. Requests Native is an unofficial, independent rewrite and is not affiliated
with PSF Requests or the Python Software Foundation. Upstream Requests remains
at `github.com/psf/requests <https://github.com/psf/requests>`_.

Can I install it from PyPI?
---------------------------

Yes, with ``python -m pip install requests-native``. Version ``1.1.2`` is the
first release on `PyPI <https://pypi.org/project/requests-native/>`_. Use a fresh
environment without upstream ``requests``, because both own the same import
paths. The Rust crate of the same name is on
`crates.io <https://crates.io/crates/requests-native>`_. See :ref:`install`.

Why does it report version 2.34.2?
----------------------------------

The import surface reports ``requests.__version__ == "2.34.2"`` for strict
compatibility. The distinct ``requests-native`` distribution uses version
``1.1.2`` metadata; the Cargo package also uses ``1.1.2``.
The existing ``v1.0.0-beta`` release retains its original ``1.0.0b1`` /
``1.0.0-beta.1`` archives and manifest.

Does every request use Rust?
----------------------------

Pristine built-in ``Session`` and ``HTTPAdapter`` traffic uses the native Rust
transport. Unsupported custom adapters, subclasses, monkeypatches, and dynamic
extension behavior fall back before native I/O begins. Replacing
``socket.socket``, ``socket.getaddrinfo`` or urllib3's ``create_connection`` is
a known exception: it is not detected, so tools that block, redirect or record
network access that way do not see native requests. See ``PORTING.md`` in the
repository for the current evidence and boundary.

Are all Requests integrations supported?
----------------------------------------

Not every extension behavior is qualified. Current Windows checks pass
with no TLS failures. Historical
`issue #1 <https://github.com/puneet-chandna/requests-native/issues/1>`_ remains
open without a reproduced cause; those checks do not prove it fixed. Test
integrations with your own workload. The `readiness record
<https://github.com/puneet-chandna/requests-native/blob/main/docs/dev/release-readiness.md>`_ retains the complete qualification details.

Is it faster than Requests?
---------------------------

No general performance claim is made. The checked-in loopback result found the
Rust-backed Python surface slower than the frozen Python oracle while both
native Rust surfaces were faster. See the benchmark README and raw result;
repeat representative workloads before drawing conclusions.

Where should I ask a general Requests question?
------------------------------------------------

Use the `upstream Requests documentation <https://requests.readthedocs.io/>`_
or the `python-requests Stack Overflow tag
<https://stackoverflow.com/questions/tagged/python-requests>`_. This issue
tracker is for rewrite-specific defects and improvements.
