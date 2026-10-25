#!/usr/bin/env python3
"""Labd-only build/list comparison; temporary base checkout and cache are removed."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

BASE = "82d3d79307c57af81ec6aa77a2b095cf94e92965"
OUT = Path("/home/wrysk/wryskware/cubarium/runs/one-test-binary-2026-10-24b")
GUARD = ("cubarium-surface", "test", "it",
         "integration_layout::integration_tests_share_one_target", False)
CHECKS = {
    "workspace": ["cargo", "check", "--workspace", "--all-targets"],
    "rtx": ["cargo", "check", "-p", "cubarium", "--features", "rtx", "--all-targets"],
}


def git(tree, *args):
    return subprocess.check_output(["git", "-C", str(tree), *args], text=True).strip()


def moved_targets(tree):
    files = git(tree, "ls-tree", "-r", "--name-only", BASE, "--", "crates").splitlines()
    return {tuple(path.split("/")[1:2] + [Path(path).stem]) for path in files
            if re.fullmatch(r"crates/[^/]+/tests/[^/]+\.rs", path)}


def static_counts(tree):
    """Compare attribute counts for every original integration source, file by file.

    proptest's #[test] declarations and macro template attributes count once in
    both trees. Runtime expansion counts are checked by the nextest comparison.
    """
    files = git(tree, "ls-tree", "-r", "--name-only", BASE, "--", "crates").splitlines()
    pattern = re.compile(r"^\s*#\[\s*(?:test\s*\]|(?:tokio::test|rstest(?:::\w+)?|test_case)\b)", re.M)
    counts = {}
    for name in files:
        if not re.fullmatch(r"crates/[^/]+/tests/.+\.rs", name):
            continue
        before = git(tree, "show", f"{BASE}:{name}")
        old = Path(name)
        after_path = tree / old
        if not after_path.exists():
            after_path = tree / old.parent / "it" / old.name
            if not after_path.exists():
                # Shared common/support directories moved with the suites.
                parts = old.parts
                after_path = tree / Path(*parts[:3], "it", *parts[3:])
        after = after_path.read_text()
        pair = (len(pattern.findall(before)), len(pattern.findall(after)))
        if pair[0] != pair[1]:
            raise RuntimeError(f"static test count changed in {name}: {pair}")
        row = counts.setdefault(old.parts[1], [0, 0])
        row[0] += pair[0]
        row[1] += pair[1]
    for crate, (_, original) in counts.items():
        current = sum(len(pattern.findall(path.read_text()))
                      for path in (tree / "crates" / crate / "tests").rglob("*.rs"))
        expected = original + (crate == GUARD[0])
        if current != expected:
            raise RuntimeError(f"unexpected new test attributes in {crate}: {current} != {expected}")
    return counts


def run(argv, cwd, log, *, stdout=None):
    started = time.monotonic()
    with log.open("wb") as err:
        if stdout is None:
            subprocess.run(argv, cwd=cwd, stdout=err, stderr=err, check=True, timeout=3600)
        else:
            with stdout.open("wb") as output:
                subprocess.run(argv, cwd=cwd, stdout=output, stderr=err, check=True, timeout=3600)
    return time.monotonic() - started


def inventory(tree, label):
    elapsed = run(["cargo", "nextest", "list", "--workspace", "--message-format", "json",
                   "--run-ignored", "all"], tree, OUT / f"{label}-build.log",
                  stdout=OUT / f"{label}-list.json")
    data = json.loads((OUT / f"{label}-list.json").read_text())
    suites = data["rust-suites"]
    # Only current nextest artifacts count: seeded deps also contain stale executables.
    deps = (tree / "target/debug/deps").resolve()
    # Harness-enabled examples live in debug/examples; the requested size is deps only.
    binaries = {Path(suite["binary-path"]).resolve() for suite in suites.values()
                if Path(suite["binary-path"]).resolve().parent == deps}
    size = {"executables": len(binaries),
            "apparent_bytes": sum(path.stat().st_size for path in binaries),
            "allocated_bytes": sum(path.stat().st_blocks * 512 for path in binaries)}
    integration = {Path(s["binary-path"]).resolve() for s in suites.values() if s["kind"] == "test"}
    size["integration_executables"] = len(integration)
    size["integration_apparent_bytes"] = sum(p.stat().st_size for p in integration)
    size["integration_allocated_bytes"] = sum(p.stat().st_blocks * 512 for p in integration)
    return suites, elapsed, size


def identities(suites, moved, *, base):
    result = Counter()
    for suite in suites.values():
        package, kind, binary = suite["package-name"], suite["kind"], suite["binary-name"]
        for name, case in suite["testcases"].items():
            target, test = binary, name
            if base and kind == "test" and (package, binary) in moved:
                target, test = "it", f"{binary}::{name}"
            result[(package, kind, target, test, case["ignored"])] += 1
    return result


def compare(before, after, moved):
    expected = identities(before, moved, base=True)
    actual = identities(after, moved, base=False)
    if actual[GUARD] != 1:
        raise RuntimeError("new integration layout guard absent or duplicated")
    actual.subtract({GUARD: 1})
    missing, extra = expected - actual, actual - expected
    lines = ["Runtime test counts (new layout guard excluded):", "crate base tip"]
    for package in sorted({key[0] for key in expected | actual}):
        lines.append(f"{package} {sum(n for k, n in expected.items() if k[0] == package)} "
                     f"{sum(n for k, n in actual.items() if k[0] == package)}")
    lines.append("Integration executables per crate (base -> tip):")
    for package in sorted({key[0] for key in moved}):
        counts = [sum(s["package-name"] == package and s["kind"] == "test" for s in suites.values())
                  for suites in (before, after)]
        lines.append(f"{package}: {counts[0]} -> {counts[1]}")
    lines += [f"MISSING: {sum(missing.values())}", f"EXTRA: {sum(extra.values())}"]
    for label, differences in (("missing", missing), ("extra", extra)):
        lines += [f"{label}: {key} x{count}" for key, count in sorted(differences.items())]
    return lines, not missing and not extra


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--static-only", action="store_true")
    parser.add_argument("--check", action="append", choices=CHECKS, default=[])
    parser.add_argument("--tip", default="HEAD", help="commit to compare; pin the SHA when submitting")
    parser.add_argument("--task-out", type=Path, help="labd {out}, where its DONE marker is checked")
    args = parser.parse_args()
    source_tree = Path(__file__).resolve().parents[2]
    if args.static_only:
        print(json.dumps(static_counts(source_tree), indent=2))
        return
    if not os.environ.get("LABD_TASK"):
        raise RuntimeError("submit this proof through labd; it performs long builds")
    OUT.mkdir(parents=True, exist_ok=True)
    if (OUT / "DONE").exists():
        raise RuntimeError("proof already completed; refusing to overwrite it")
    task_out = args.task_out or OUT
    task_out.mkdir(parents=True, exist_ok=True)
    lines = []
    worktrees = []
    ok = False
    try:
        tip = git(source_tree, "rev-parse", "--verify", f"{args.tip}^{{commit}}")
        if git(source_tree, "rev-parse", "HEAD") != tip:
            raise RuntimeError("submitted tip no longer matches checkout HEAD")
        if git(source_tree, "status", "--porcelain", "--untracked-files=no"):
            raise RuntimeError("proof requires a clean committed tip")
        tree = source_tree
        lines += [f"base {git(source_tree, 'rev-parse', BASE)}", f"tip {tip}"]
        base_tree = Path(tempfile.mkdtemp(prefix="one-test-binary-base-", dir=tree.parent))
        try:
            git(tree, "worktree", "add", "--detach", str(base_tree), BASE)
        except Exception:
            base_tree.rmdir()
            raise
        worktrees.append(base_tree)
        run([str(tree / "scripts/seed-target.sh"), str(base_tree), "--from", str(tree)],
            tree, OUT / "seed.log")
        counts = static_counts(tree)
        lines.append("Static integration-test attribute counts (base -> tip; new guard excluded):")
        lines += [f"{crate}: {a} -> {b}" for crate, (a, b) in sorted(counts.items())]
        before, base_seconds, base_size = inventory(base_tree, "base")
        after, tip_seconds, tip_size = inventory(tree, "tip")
        comparison, ok = compare(before, after, moved_targets(tree))
        lines += comparison
        for label, seconds, size in (("base", base_seconds, base_size), ("tip", tip_seconds, tip_size)):
            lines.append(f"{label} nextest list build+list wall_seconds={seconds:.3f}; "
                         f"target/debug/deps current test executables={json.dumps(size, sort_keys=True)}")
        # Exercise the new guard and the renamed CPU-only child-process invocation.
        run(["cargo", "nextest", "run", "-p", "cubarium-surface", "-p", "cubarium-gpu",
             "--test", "it", "-E", "test(/^integration_layout::/) | "
             "test(/^shader_inline::shader_inline_cache_keys_partition_settings_as_sets_and_include_version$/)"],
            tree, OUT / "focused-tests.log")
        lines.append("PASS layout guard and shader cache child-process test")
        for check in args.check:
            run(CHECKS[check], tree, OUT / f"check-{check}.log")
            lines.append(f"PASS deferred cargo check: {check}")
    except Exception as error:
        lines.append(f"FAILED: {error}")
        ok = False
    finally:
        for checkout in reversed(worktrees):
            try:
                run([str(source_tree / "scripts/remove-worktree.sh"), str(checkout), "--force"],
                    source_tree, OUT / f"cleanup-{checkout.name}.log")
            except Exception as error:
                lines.append(f"FAILED cleanup: {error}")
                ok = False
        (OUT / "compare.txt").write_text("\n".join(lines) + "\n")
        for folder in {OUT, task_out}:
            (folder / "DONE").write_text("PASS\n" if ok else f"FAIL: read {OUT / 'compare.txt'} and build logs\n")
    if not ok:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
