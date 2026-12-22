#!/usr/bin/env python3
"""Check that every required contract test exists and is not ignored.

The script reads talk/test-contracts.toml, asks cargo for the workspace test
list, and fails when a listed test is missing or ignored. With
--through-phase N, only tests whose phase is at or below N are required.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_MANIFEST = Path(__file__).resolve().parent / "test-contracts.toml"
REQUIRED_CONTRACTS = [f"C{index:02d}" for index in range(1, 11)]


class GateError(Exception):
    """A build-gate failure with a clear message."""


def parse_cargo_list(text: str) -> set[str]:
    """Return test basenames from `cargo test -- --list --format terse`."""
    names = set()
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        if not (line.endswith(": test") or line.endswith(": benchmark")):
            continue
        full = line.rsplit(":", 1)[0].strip()
        if not full:
            continue
        basename = full.split("::")[-1]
        names.add(basename)
    return names


def load_manifest(path: Path) -> dict[str, list[tuple[str, int]]]:
    if not path.exists():
        raise GateError(f"manifest not found: {path}")
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except tomllib.TOMLDecodeError as error:
        raise GateError(f"invalid manifest {path}: {error}") from error
    contracts = data.get("contracts")
    if not isinstance(contracts, dict):
        raise GateError(f"manifest {path}: missing [contracts] table")
    missing_ids = [cid for cid in REQUIRED_CONTRACTS if cid not in contracts]
    if missing_ids:
        raise GateError(f"manifest {path}: missing contracts {', '.join(missing_ids)}")
    parsed: dict[str, list[tuple[str, int]]] = {}
    for contract_id, contract in contracts.items():
        if not isinstance(contract, dict):
            raise GateError(f"manifest {path}: contract {contract_id} must be a table")
        tests = contract.get("tests")
        if not isinstance(tests, list) or not tests:
            raise GateError(
                f"manifest {path}: contract {contract_id} has an empty tests list"
            )
        entries: list[tuple[str, int]] = []
        for item in tests:
            if not isinstance(item, dict):
                raise GateError(
                    f"manifest {path}: contract {contract_id} has a non-table test entry"
                )
            name = item.get("name")
            phase = item.get("phase")
            if not isinstance(name, str) or not name.strip():
                raise GateError(
                    f"manifest {path}: contract {contract_id} has a test without a name"
                )
            if not isinstance(phase, int) or isinstance(phase, bool) or phase < 1:
                raise GateError(
                    f"manifest {path}: contract {contract_id} test {name} needs a positive integer phase"
                )
            entries.append((name.strip(), phase))
        parsed[contract_id] = entries
    return parsed


def run_cargo_list(ignored: bool) -> set[str]:
    command = [
        "cargo",
        "test",
        "--workspace",
        "--all-targets",
        "--",
        "--list",
        "--format",
        "terse",
    ]
    if ignored:
        command.append("--ignored")
    result = subprocess.run(
        command,
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        detail = (result.stderr or result.stdout).strip().splitlines()
        tail = "\n".join(detail[-12:])
        raise GateError(f"cargo test --list failed (exit {result.returncode}):\n{tail}")
    return parse_cargo_list(result.stdout)


def check(
    manifest_path: Path,
    through_phase: int | None,
    list_text: str | None = None,
    ignored_text: str | None = None,
) -> str:
    contracts = load_manifest(manifest_path)
    if list_text is not None:
        all_tests = parse_cargo_list(list_text)
    else:
        all_tests = run_cargo_list(ignored=False)
    if ignored_text is not None:
        ignored_tests = parse_cargo_list(ignored_text)
    else:
        ignored_tests = run_cargo_list(ignored=True)

    checked = 0
    missing: list[str] = []
    ignored: list[str] = []
    for contract_id in sorted(contracts):
        for name, phase in contracts[contract_id]:
            if through_phase is not None and phase > through_phase:
                continue
            checked += 1
            if name in ignored_tests:
                ignored.append(f"{contract_id} {name} (phase {phase}) is ignored")
                continue
            if name not in all_tests:
                missing.append(f"{contract_id} {name} (phase {phase}) is missing")

    problems = missing + ignored
    if problems:
        raise GateError(
            "contract gate failed:\n" + "\n".join(f"  - {problem}" for problem in problems)
        )
    scope = (
        f"through phase {through_phase}" if through_phase is not None else "all phases"
    )
    return f"contracts: ok ({checked} tests, {scope})"


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--manifest",
        type=Path,
        default=DEFAULT_MANIFEST,
        help="Path to test-contracts.toml",
    )
    parser.add_argument(
        "--through-phase",
        type=int,
        default=None,
        metavar="N",
        help="Only require tests whose phase is at or below N",
    )
    parser.add_argument(
        "--list-file",
        type=Path,
        default=None,
        help="Use a saved cargo test list instead of running cargo (for self-tests)",
    )
    parser.add_argument(
        "--ignored-list-file",
        type=Path,
        default=None,
        help="Use a saved ignored-test list instead of running cargo (for self-tests)",
    )
    args = parser.parse_args(argv)
    if args.through_phase is not None and args.through_phase < 1:
        print("test_contracts: --through-phase must be at least 1", file=sys.stderr)
        return 2
    if (args.list_file is None) != (args.ignored_list_file is None):
        print(
            "test_contracts: --list-file and --ignored-list-file must be given together",
            file=sys.stderr,
        )
        return 2
    list_text = (
        args.list_file.read_text(encoding="utf-8") if args.list_file is not None else None
    )
    ignored_text = (
        args.ignored_list_file.read_text(encoding="utf-8")
        if args.ignored_list_file is not None
        else None
    )
    try:
        report = check(
            args.manifest,
            args.through_phase,
            list_text=list_text,
            ignored_text=ignored_text,
        )
    except GateError as error:
        print(f"test_contracts: {error}", file=sys.stderr)
        return 1
    print(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
