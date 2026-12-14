"""Revert proofs: undo each fix in a scratch copy of the crate and check that its test fails.

revert-proof.py ENTRIES.json [--crate DIR] [--scratch DIR]
revert-proof.py --self-test

ENTRIES.json is a list of {"name", "file", "find", "replace", "test"}: `find` is exact text that must
occur exactly once in `file` (relative to the crate), `test` the arguments after `cargo test`.
Exits 0 only when every entry was applied, its test passed unmodified and failed reverted.
"""

import argparse
import json
import os
import pathlib
import re
import shlex
import shutil
import subprocess
import sys
from dataclasses import dataclass

REPO = pathlib.Path(__file__).resolve().parent.parent
SELF_TEST = pathlib.Path(__file__).resolve().parent / "revert-proof" / "selftest"
SKIP = {"target", ".git", ".qa", "tmp", "node_modules", "work"}
RESULT = re.compile(r"^test result: \w+\. (\d+) passed; (\d+) failed", re.M)


@dataclass
class Run:
    built: bool
    passed: int = 0
    failed: int = 0

    def describe(self) -> str:
        if not self.built:
            return "does not build"
        if self.passed + self.failed == 0:
            return "no test ran"
        if self.failed:
            return f"fails ({self.failed} of {self.passed + self.failed})"
        return f"passes ({self.passed})"


@dataclass
class Outcome:
    name: str
    applied: str
    baseline: Run
    reverted: Run | None

    @property
    def test_failed(self) -> bool:
        return self.reverted is not None and self.reverted.built and self.reverted.failed > 0

    @property
    def proven(self) -> bool:
        return (
            self.applied == "yes"
            and self.baseline.built
            and self.baseline.passed > 0
            and self.baseline.failed == 0
            and self.test_failed
        )

    def verdict(self) -> str:
        if self.applied != "yes":
            return "not applied"
        if not (self.baseline.built and self.baseline.passed > 0 and self.baseline.failed == 0):
            return "test does not pass unmodified"
        if self.reverted is not None and not self.reverted.built:
            return "revert does not build"
        if not self.test_failed:
            return "test still passes"
        return "proven"


def copy_crate(crate: pathlib.Path, dest: pathlib.Path) -> None:
    shutil.rmtree(dest, ignore_errors=True)
    shutil.copytree(crate, dest, ignore=lambda _dir, names: [n for n in names if n in SKIP])


def cargo_test(crate: pathlib.Path, target: pathlib.Path, args: list[str], log: pathlib.Path) -> Run:
    env = {**os.environ, "CARGO_TARGET_DIR": str(target)}
    with log.open("a") as out:
        out.write(f"$ cargo test {shlex.join(args)}\n")
        out.flush()
        build = subprocess.run(["cargo", "test", "--no-run", *args], cwd=crate, env=env, stdout=out, stderr=out)
        if build.returncode != 0:
            return Run(built=False)
        proc = subprocess.run(["cargo", "test", *args], cwd=crate, env=env, capture_output=True, text=True)
        out.write(proc.stdout + proc.stderr)
    counts = [(int(p), int(f)) for p, f in RESULT.findall(proc.stdout)]
    passed, failed = sum(p for p, _ in counts), sum(f for _, f in counts)
    if proc.returncode != 0 and failed == 0:
        failed = 1
    return Run(built=True, passed=passed, failed=failed)


def test_args(entry: dict) -> list[str]:
    test = entry["test"]
    return shlex.split(test) if isinstance(test, str) else list(test)


def prove(entries: list[dict], crate: pathlib.Path, scratch: pathlib.Path) -> list[Outcome]:
    copy = scratch / "crate"
    target = scratch / "target"
    logs = scratch / "logs"
    copy_crate(crate, copy)
    shutil.rmtree(logs, ignore_errors=True)
    logs.mkdir(parents=True)
    baselines: dict[tuple[str, ...], Run] = {}
    outcomes = []
    for i, entry in enumerate(entries):
        args = test_args(entry)
        log = logs / f"{i:02d}.log"
        if tuple(args) not in baselines:
            baselines[tuple(args)] = cargo_test(copy, target, args, log)
        baseline = baselines[tuple(args)]
        path = copy / entry["file"]
        original = path.read_text() if path.is_file() else None
        count = original.count(entry["find"]) if original is not None else 0
        if original is None:
            outcomes.append(Outcome(entry["name"], "no: file missing", baseline, None))
            continue
        if count != 1:
            applied = "no: pattern missing" if count == 0 else f"no: pattern found {count} times"
            outcomes.append(Outcome(entry["name"], applied, baseline, None))
            continue
        try:
            path.write_text(original.replace(entry["find"], entry["replace"]))
            reverted = cargo_test(copy, target, args, log)
        finally:
            path.write_text(original)
        outcomes.append(Outcome(entry["name"], "yes", baseline, reverted))
    return outcomes


def table(outcomes: list[Outcome]) -> str:
    rows = [
        "| name | applied | test failed | unmodified | reverted | verdict |",
        "|---|---|---|---|---|---|",
    ]
    for o in outcomes:
        reverted = o.reverted.describe() if o.reverted else "-"
        failed = "yes" if o.test_failed else "no"
        rows.append(f"| {o.name} | {o.applied} | {failed} | {o.baseline.describe()} | {reverted} | {o.verdict()} |")
    proven = sum(o.proven for o in outcomes)
    rows.append("")
    rows.append(f"{proven} of {len(outcomes)} reverts proven")
    return "\n".join(rows)


def exit_code(outcomes: list[Outcome]) -> int:
    return 0 if outcomes and all(o.proven for o in outcomes) else 1


def run(entries_path: pathlib.Path, crate: pathlib.Path, scratch: pathlib.Path) -> tuple[list[Outcome], list[dict]]:
    entries = json.loads(entries_path.read_text())
    outcomes = prove(entries, crate.resolve(), scratch.resolve())
    print(table(outcomes))
    print(f"logs: {scratch / 'logs'}")
    return outcomes, entries


def self_test(scratch: pathlib.Path) -> int:
    outcomes, entries = run(SELF_TEST / "entries.json", SELF_TEST, scratch)
    expected = {e["name"]: e["expect"] for e in entries}
    wrong = [f"{o.name}: expected {expected[o.name]}, got {o.verdict()}" for o in outcomes if o.verdict() != expected[o.name]]
    if (code := exit_code(outcomes)) != 1:
        wrong.append(f"exit code {code}, expected 1")
    for line in wrong:
        print(f"self-test: {line}", file=sys.stderr)
    print("self-test failed" if wrong else "self-test passed: every verdict as expected, exit code 1")
    return 1 if wrong else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("entries", nargs="?", type=pathlib.Path)
    parser.add_argument("--crate", type=pathlib.Path, default=REPO)
    parser.add_argument("--scratch", type=pathlib.Path)
    parser.add_argument("--self-test", action="store_true")
    opts = parser.parse_args()
    if opts.self_test:
        return self_test(opts.scratch or REPO / "target" / "revert-proof" / "selftest")
    if opts.entries is None:
        parser.error("ENTRIES is required")
    scratch = opts.scratch or REPO / "target" / "revert-proof" / opts.crate.resolve().name
    outcomes, _ = run(opts.entries, opts.crate, scratch)
    return exit_code(outcomes)


sys.exit(main())
