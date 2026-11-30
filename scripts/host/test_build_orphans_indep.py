"""Independent tests for the build pruner's orphan rules (labkit.build_cache.prune).

    cd scripts/host && python3 -m pytest test_build_orphans_indep.py -q

Written from the ARTIFACT-CAP brief, not the implementation. Fixtures are tiny fake Cargo
targets under pytest's tmp_path (like the build_cache tests in test_build_subvol.py); nothing
here touches /build, labd's slots or a real target. Every mtime is an explicit small Unix
stamp, so ranks and cutoffs never depend on the wall clock.
"""

import os
from pathlib import Path
import sys

import pytest

SCRIPTS = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(SCRIPTS / "lab"))
from labkit import build_cache  # noqa: E402

OURS = {"our-pkg", "my-test", "our_lib"}


def put(path, data=b"x", stamp=10, mode=0o644):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    path.chmod(mode)
    os.utime(path, (stamp, stamp))
    return path


def program(target, profile, sub, name, key, package, stamp=10, size=(1, 1, 1)):
    """A test/bin/example unit: executable, its .d, its package-named fingerprint dir.
    Returns the unit's top-level entries."""
    root = target / profile
    exe = put(root / sub / f"{name}-{key}", b"p" * size[0], stamp, 0o755)
    dep = put(root / sub / f"{name}-{key}.d", b"d" * size[1], stamp)
    put(root / ".fingerprint" / f"{package}-{key}" / f"test-bin-{name}", b"f" * size[2], stamp)
    return [exe, dep, root / ".fingerprint" / f"{package}-{key}"]


def library(target, profile, crate, key, package=None, stamp=10, kinds=("rlib", "rmeta")):
    """A library unit: lib<crate>-<key>.<kind> files, <crate>-<key>.d, fingerprint and build dirs."""
    root, package = target / profile, package or crate
    libs = [put(root / "deps" / f"lib{crate}-{key}.{kind}", b"l", stamp) for kind in kinds]
    dep = put(root / "deps" / f"{crate}-{key}.d", b"d", stamp)
    put(root / ".fingerprint" / f"{package}-{key}" / f"lib-{crate}", b"f", stamp)
    put(root / "build" / f"{package}-{key}" / "out" / "gen.rs", b"g", stamp)
    return libs, [dep, root / ".fingerprint" / f"{package}-{key}", root / "build" / f"{package}-{key}"]


def incremental(target, profile, dirname, stamp=10, size=1):
    put(target / profile / "incremental" / dirname / "s-session" / "query.bin", b"q" * size, stamp)
    return target / profile / "incremental" / dirname


def tree(root):
    """Every entry under root (not following symlinks) with its kind and file bytes."""
    seen = {}
    for base, dirs, files in os.walk(root, followlinks=False):
        for name in dirs + files:
            path = Path(base) / name
            if path.is_symlink():
                seen[path] = ("link", os.readlink(path))
            elif path.is_dir():
                seen[path] = ("dir", None)
            else:
                seen[path] = ("file", path.read_bytes())
    return seen


@pytest.mark.parametrize("settings", ["keep", "env-keep", "keep-and-cutoffs"])
def test_orphan_programs_and_incremental_dirs_go_whatever_keep_or_cutoffs(tmp_path, monkeypatch, settings):
    """R1, R2 (and R4's dash/underscore equivalence): renamed test and example programs go whole,
    fingerprint included, even when keep and the cutoffs would keep every unit."""
    target = tmp_path / "target"
    new = 1000  # every unit is the newest of its name and newer than any cutoff below
    # A test renamed away inside a package we still have: its fingerprint carries our package name.
    gone_test = program(target, "debug", "deps", "old_test", "00000000000000a1", "our-pkg", new)
    gone_build = put(target / "debug" / "build" / "our-pkg-00000000000000a1" / "out" / "x", b"b", new).parent.parent
    gone_example = program(target, "release", "examples", "old_example", "00000000000000a2", "our-pkg", new)
    gone_incremental = incremental(target, "debug", "old_test-1qx7", new)
    # Owned programs and incremental dirs: cargo writes target names with underscores.
    kept = program(target, "debug", "deps", "my_test", "00000000000000b1", "our-pkg", new)
    kept += [incremental(target, "debug", "my_test-2abc", new), incremental(target, "debug", "our_pkg-3abc", new)]

    kwargs = dict(keep=100)
    if settings == "env-keep":
        monkeypatch.setenv("WRYSK_BUILD_KEEP", "100")
        kwargs = {}
    elif settings == "keep-and-cutoffs":
        kwargs.update(artifact_cutoff=500, incremental_cutoff=500)
    result = build_cache.prune(target, OURS, **kwargs)

    for path in gone_test + [gone_build] + gone_example + [gone_incremental]:
        assert not os.path.lexists(path), f"orphan entry left behind: {path}"
    for path in kept:
        assert path.exists(), f"owned entry deleted: {path}"
    assert result["units"] == 3  # two orphan programs (one hash each) and one incremental dir


def test_external_libraries_survive_any_keep_and_cutoff(tmp_path):
    """R3: lib files, their unprefixed .d, fingerprint and build dirs of external crates stay,
    however old; an owned library just as old does go (the prune is not a no-op)."""
    target = tmp_path / "target"
    external = []
    for key in ("00000000000000c1", "00000000000000c2"):  # two versions of one crate
        libs, rest = library(target, "debug", "serde", key)
        external += libs + rest
    libs, rest = library(target, "debug", "proc_macro2", "00000000000000c3", package="proc-macro2")
    external += libs + rest
    libs, rest = library(target, "debug", "serde_derive", "00000000000000c4", kinds=("so",))
    external += libs + rest
    # An external build script: its executable lives inside build/<pkg>-<hash>/, not in deps/.
    script = target / "debug" / "build" / "serde-00000000000000c5"
    put(script / "build-script-build", b"s", 10, 0o755)
    put(script / "build_script_build-00000000000000c5", b"s", 10, 0o755)
    put(target / "debug" / ".fingerprint" / "serde-00000000000000c5" / "build-script", b"f", 10)
    external += [script, target / "debug" / ".fingerprint" / "serde-00000000000000c5"]
    owned_libs, owned_rest = library(target, "debug", "our_lib", "00000000000000d1")

    build_cache.prune(target, OURS, keep=1, artifact_cutoff=10**9, incremental_cutoff=10**9)

    for path in external:
        assert path.exists(), f"external entry deleted: {path}"
    for path in owned_libs + owned_rest:
        assert not path.exists(), f"owned entry older than the cutoff kept: {path}"


@pytest.mark.parametrize("program_name", ["old_test", "my_test"])
def test_a_hash_shared_with_an_external_library_never_takes_its_lib_files(tmp_path, program_name):
    """R3, collision clause: a program unit that must go (an orphan, or an owned hash past keep)
    shares its hash with an external library. The program side goes; the lib files stay."""
    target = tmp_path / "target"
    key = "00000000000000e1"
    libs, (lib_dep, _, _) = library(target, "debug", "extcrate", key)
    exe, exe_dep, _ = program(target, "debug", "deps", program_name, key, "our-pkg", stamp=10)
    # Two newer hashes of the owned program put the shared hash past keep=1.
    program(target, "debug", "deps", "my_test", "00000000000000e2", "our-pkg", stamp=20)
    program(target, "debug", "deps", "my_test", "00000000000000e3", "our-pkg", stamp=30)

    build_cache.prune(target, OURS, keep=1)

    assert not exe.exists() and not exe_dep.exists(), "program side of the hash kept"
    for path in libs + [lib_dep]:
        assert path.exists(), f"external library entry deleted with a colliding program: {path}"


def test_dry_run_deletes_nothing_and_reports_what_the_real_run_deletes(tmp_path):
    """R5: same units, bytes and paths; plus the cutoff boundary (older than, not equal to)."""
    target = tmp_path / "target"
    doomed = program(target, "debug", "deps", "old_test", "00000000000000f1", "our-pkg", 900, (7, 3, 5))
    doomed += [incremental(target, "debug", "old_test-9zz", 900, size=17)]
    # Three owned hashes of one name, keep=2: the oldest goes (11 + 13 bytes, no executable).
    for stamp, key in ((100, "00000000000000f2"), (200, "00000000000000f3"), (300, "00000000000000f4")):
        dep = put(target / "debug" / "deps" / f"our_pkg-{key}.d", b"d" * 11, stamp)
        fp = put(target / "debug" / ".fingerprint" / f"our-pkg-{key}" / "lib-our_pkg", b"f" * 13, stamp).parent
        if stamp == 100:
            doomed += [dep, fp]
    # Cutoff 60: a unit at exactly 60 is not older and stays; one at 59 goes (19 bytes).
    at_cutoff = put(target / "debug" / "deps" / "libour_lib-00000000000000f5.rlib", b"r" * 23, 60)
    doomed += [put(target / "debug" / "deps" / "my_test-00000000000000f6.d", b"m" * 19, 59)]
    external_libs, external_rest = library(target, "debug", "serde", "00000000000000f7", stamp=1)
    before = tree(tmp_path)

    plan = build_cache.prune(target, OURS, keep=2, dry_run=True, artifact_cutoff=60)

    assert tree(tmp_path) == before, "dry run changed the target"
    assert sorted(plan["paths"]) == sorted(str(path) for path in doomed)
    assert plan["units"] == 4
    assert plan["bytes"] == (7 + 3 + 5) + 17 + (11 + 13) + 19

    done = build_cache.prune(target, OURS, keep=2, artifact_cutoff=60)

    assert done == plan
    gone = {str(path) for path in before if not os.path.lexists(path)}
    tops = {path for path in gone if str(Path(path).parent) not in gone}
    assert tops == set(plan["paths"]), "real run deleted something other than what dry run reported"
    assert at_cutoff.exists()
    assert all(path.exists() for path in external_libs + external_rest)


def test_symlinks_are_never_followed_out_of_the_target(tmp_path):
    """R6: symlinked deps and incremental dirs, a symlink named like a program, a symlinked
    incremental entry, and symlinks inside or as a doomed unit's dirs all leave outside alone."""
    target, outside = tmp_path / "target", tmp_path / "outside"
    # Outside content shaped exactly like orphans and owned-past-keep units.
    program(outside, "deps-home", "deps", "old_test", "0000000000000011", "our-pkg")
    put(outside / "deps-home" / "deps" / "libserde-0000000000000012.rlib")
    incremental(outside, "inc-home", "old_test-1abc")
    put(outside / "loose" / "tool", b"elf", 10, 0o755)
    put(outside / "incdir" / "s-1" / "query.bin")
    put(outside / "precious" / "keep.me")
    put(outside / "fpdir" / "keep.me")

    # release/: whole deps and incremental dirs are symlinks out of the target.
    (target / "release").mkdir(parents=True)
    (target / "release" / "deps").symlink_to(outside / "deps-home" / "deps")
    (target / "release" / "incremental").symlink_to(outside / "inc-home" / "incremental")
    put(target / "release" / ".fingerprint" / "our-pkg-0000000000000011" / "stamp")
    deps = target / "debug" / "deps"
    # A symlink named like an orphan program is not a program, so its hash is not an orphan.
    named_link = deps / "old_tool-0000000000000013"
    deps.mkdir(parents=True)
    named_link.symlink_to(outside / "loose" / "tool")
    named_dep = put(deps / "old_tool-0000000000000013.d")
    (target / "debug" / "incremental").mkdir(parents=True)
    (target / "debug" / "incremental" / "gone_test-9abc").symlink_to(outside / "incdir")
    # A real orphan whose fingerprint dir is a symlink out, and an owned unit past keep
    # whose fingerprint dir holds a symlink out: both must go without touching outside.
    put(deps / "gone-0000000000000014", b"p", 10, 0o755)
    fp_link = target / "debug" / ".fingerprint" / "gone-0000000000000014"
    fp_link.parent.mkdir(parents=True)
    fp_link.symlink_to(outside / "fpdir")
    old_fp = put(target / "debug" / ".fingerprint" / "our-pkg-0000000000000015" / "stamp", stamp=10).parent
    (old_fp / "link").symlink_to(outside / "precious")
    os.utime(old_fp / "link", (10, 10), follow_symlinks=False)  # rank by stamps, not by now
    put(deps / "our_pkg-0000000000000015.d", stamp=10)
    put(deps / "our_pkg-0000000000000016.d", stamp=20)
    outside_before = tree(outside)

    build_cache.prune(target, OURS, keep=1)

    assert tree(outside) == outside_before, "prune changed files outside the target"
    assert not (deps / "gone-0000000000000014").exists() and not os.path.lexists(fp_link)
    assert not os.path.lexists(old_fp)
    assert os.path.lexists(named_link) and named_dep.exists(), "a symlink was treated as a program"
