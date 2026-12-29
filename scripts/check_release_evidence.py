"""Check that measured performance evidence qualifies a release source.

The raw paired reports are measured once for a runtime. A later release may
reuse them only when it packages that same runtime, so this check recomputes the
decision from the reports and compares the runtime sources of both commits.
"""

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RUNTIME_PATHS = (
    "Cargo.lock",
    "Cargo.toml",
    "crates/requests-python",
    "crates/requests/Cargo.toml",
    "crates/requests/src",
    "pyproject.toml",
    "rust-toolchain.toml",
    "src",
)


def git(repository: Path, *arguments: str) -> str:
    return subprocess.run(
        ["git", "-C", str(repository), *arguments],
        check=True,
        capture_output=True,
        text=True,
    ).stdout


def without_own_version(name: str, text: str) -> str:
    """Hide the version of this project, but of no dependency."""
    if name == "Cargo.lock":
        return re.sub(
            r'(name = "requests-native(?:-python)?"\nversion = )"[^"]+"', r"\1", text
        )
    if name == "Cargo.toml":
        return re.sub(
            r'(\[workspace\.package\]\n(?:[^\[\n].*\n)*?version = )"[^"]+"',
            r"\1",
            text,
        )
    return text


def runtime_changes(repository: Path, measured: str, source: str) -> list[str]:
    names = git(
        repository, "diff", "--name-only", measured, source, "--", *RUNTIME_PATHS
    ).splitlines()
    changed = []
    for name in names:
        if name in ("Cargo.lock", "Cargo.toml"):
            before, after = (
                without_own_version(name, git(repository, "show", f"{commit}:{name}"))
                for commit in (measured, source)
            )
            if before == after:
                continue
        changed.append(name)
    return changed


def check_reports(evidence: Path, measured: str) -> None:
    """Recompute the decision with the evaluator beside this script."""
    sys.path.insert(0, str(ROOT))
    from benchmarks.evaluate import compare_pairs, evaluator_digest

    bases = sorted(evidence.glob("pair-*-base.json"))
    candidates = [
        path.with_name(path.name.replace("-base.json", "-candidate.json"))
        for path in bases
    ]
    if not bases or candidates != sorted(evidence.glob("pair-*-candidate.json")):
        raise SystemExit("evidence does not contain complete pairs")
    pairs = [
        (json.loads(base.read_text()), json.loads(candidate.read_text()))
        for base, candidate in zip(bases, candidates)
    ]
    if any(
        report["evaluator_sha256"] != evaluator_digest()
        for pair in pairs
        for report in pair
    ):
        raise SystemExit("evidence was measured by a different evaluator")
    result = compare_pairs(pairs, budget=0.20, gate=True)
    if json.loads((evidence / "comparison.json").read_text()) != {
        **result,
        "smoke_only": False,
    }:
        raise SystemExit("recorded comparison differs from its raw reports")
    if result["sources"][1] != measured:
        raise SystemExit("evidence measures a different commit")
    if (
        result["status"] not in ("passed", "inconclusive")
        or result["insufficient_release_evidence"]
    ):
        raise SystemExit("evidence is insufficient")
    if any(
        metric["case"][0] != "python-oracle" and metric["status"] == "regression"
        for metric in result["metrics"]
    ):
        raise SystemExit("confirmed native regressions block publication")
    if result["status"] != "passed":
        print(
            "::warning::Complete performance evidence is inconclusive; release"
            " policy permits publication without a parity or superiority claim."
        )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--measured", required=True, help="commit in the reports")
    parser.add_argument("--source", required=True, help="commit to release")
    arguments = parser.parse_args()
    changed = runtime_changes(ROOT, arguments.measured, arguments.source)
    if changed:
        raise SystemExit("the runtime changed since it was measured: " + changed[0])
    check_reports(arguments.evidence, arguments.measured)
    print(f"evidence for {arguments.measured} qualifies {arguments.source}")


if __name__ == "__main__":
    main()
