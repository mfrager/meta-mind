#!/usr/bin/env python3
"""Self-tests for talk/test_contracts.py.

Proves the gate fails on a missing test, an ignored test, a test whose phase
is not yet included, an empty contract list, and a missing contract ID.
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "test_contracts.py"
CONTRACTS = [f"C{index:02d}" for index in range(1, 11)]


def make_manifest(extra: dict[str, list[tuple[str, int]]] | None = None) -> str:
    extra = extra or {}
    lines: list[str] = []
    for contract_id in CONTRACTS:
        tests = [(f"base_{contract_id.lower()}", 1)] + extra.get(contract_id, [])
        entries = ", ".join(
            f"{{ name = {json.dumps(name)}, phase = {phase} }}"
            for name, phase in tests
        )
        lines.append(f"[contracts.{contract_id}]")
        lines.append(f'name = "test {contract_id}"')
        lines.append(f"tests = [{entries}]")
        lines.append("")
    return "\n".join(lines)


def make_empty_manifest() -> str:
    return make_manifest().replace(
        'tests = [{ name = "base_c01", phase = 1 }]',
        "tests = []",
        1,
    )


def make_missing_contract_manifest() -> str:
    parts = make_manifest().split("[contracts.C10]")
    return parts[0]


def cargo_list(names: list[str]) -> str:
    return "".join(f"suite::module::{name}: test\n" for name in names)


def base_names() -> list[str]:
    return [f"base_{contract_id.lower()}" for contract_id in CONTRACTS]


def run_gate(
    manifest: str,
    listed: list[str],
    ignored: list[str],
    through_phase: int | None = None,
) -> subprocess.CompletedProcess[str]:
    with tempfile.TemporaryDirectory(prefix="talk-contracts-selftest-") as raw:
        tmp = Path(raw)
        manifest_path = tmp / "test-contracts.toml"
        list_path = tmp / "list.txt"
        ignored_path = tmp / "ignored.txt"
        manifest_path.write_text(manifest, encoding="utf-8")
        list_path.write_text(cargo_list(listed), encoding="utf-8")
        ignored_path.write_text(cargo_list(ignored), encoding="utf-8")
        command = [
            sys.executable,
            str(SCRIPT),
            "--manifest",
            str(manifest_path),
            "--list-file",
            str(list_path),
            "--ignored-list-file",
            str(ignored_path),
        ]
        if through_phase is not None:
            command.extend(["--through-phase", str(through_phase)])
        return subprocess.run(command, capture_output=True, text=True, check=False)


def expect(condition: bool, message: str) -> None:
    if not condition:
        raise AssertionError(message)


def main() -> int:
    # Complete list passes.
    result = run_gate(make_manifest(), base_names(), [])
    expect(result.returncode == 0, f"complete list failed: {result.stderr}")

    # Missing test fails.
    result = run_gate(make_manifest(), base_names()[:-1], [])
    expect(result.returncode != 0, "missing test must fail")
    expect("C10" in result.stderr and "base_c10" in result.stderr, result.stderr)
    expect("missing" in result.stderr, result.stderr)

    # Ignored test fails.
    result = run_gate(make_manifest(), base_names(), ["base_c03"])
    expect(result.returncode != 0, "ignored test must fail")
    expect("C03" in result.stderr and "base_c03" in result.stderr, result.stderr)
    expect("ignored" in result.stderr, result.stderr)

    # A phase-2 test is not required through phase 1, but fails through phase 2.
    manifest = make_manifest({"C01": [("late_test", 2)]})
    result = run_gate(manifest, base_names(), [], through_phase=1)
    expect(result.returncode == 0, f"phase 1 must skip phase 2 test: {result.stderr}")
    result = run_gate(manifest, base_names(), [], through_phase=2)
    expect(result.returncode != 0, "phase 2 must require phase 2 test")
    expect("late_test" in result.stderr and "C01" in result.stderr, result.stderr)

    # Empty contract list fails.
    result = run_gate(make_empty_manifest(), base_names(), [])
    expect(result.returncode != 0, "empty contract list must fail")
    expect("empty" in result.stderr, result.stderr)

    # Missing contract ID fails.
    result = run_gate(make_missing_contract_manifest(), base_names(), [])
    expect(result.returncode != 0, "missing contract must fail")
    expect("C10" in result.stderr, result.stderr)

    print("contract selftest: ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
