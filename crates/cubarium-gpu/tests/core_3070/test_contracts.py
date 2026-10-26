#!/usr/bin/env python3
"""Independent CPU contracts. Run: timeout 270 python3 THIS_FILE -v.

The Rust probe compiles the production trace functions verbatim against a device
that stops *inside* creation. Each probe is a fresh process (trace_on is cached).
The ordered-predicate check uses IEEE comparisons on source-extracted guards;
nonfinite arithmetic is not a portable GPU-output oracle.
"""
import os
from pathlib import Path
import re
import select
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent


def definition(source, kind, name):
    match = re.search(rf"(?m)^(?:pub )?{kind} {name}(?:[<(\s])", source)
    assert match, (kind, name)
    # Blank comments without moving offsets: braces in prose aren't syntax.
    syntax = re.sub(r"//[^\n]*", lambda m: " " * len(m[0]), source)
    begin = syntax.index("{", match.end())
    depth = 1
    end = begin + 1
    while depth:
        depth += (syntax[end] == "{") - (syntax[end] == "}")
        end += 1
    return source[match.start():end]


MOCK = r'''
use std::sync::OnceLock;
mod wgpu {
    pub struct Device;
    pub struct ComputePipeline;
    pub struct RenderPipeline;
    pub struct Options<'a> { pub constants: &'a [(&'a str, f64)] }
    pub struct ComputePipelineDescriptor<'a> {
        pub label: Option<&'a str>, pub entry_point: Option<&'a str>,
        pub compilation_options: Options<'a>,
    }
    pub struct Stage<'a> { pub entry_point: Option<&'a str>, pub compilation_options: Options<'a> }
    pub struct RenderPipelineDescriptor<'a> {
        pub label: Option<&'a str>, pub vertex: Stage<'a>, pub fragment: Option<Stage<'a>>,
    }
    fn driver(kind: &str) {
        eprintln!("DRIVER {kind}");
        if std::env::var_os("PROBE_GATE").is_some() {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).unwrap();
            assert_eq!(line, "go\n");
        }
        if std::env::var_os("PROBE_PANIC").is_some() { panic!("driver failed"); }
    }
    impl Device {
        pub fn create_compute_pipeline(&self, _: &ComputePipelineDescriptor<'_>) -> ComputePipeline {
            driver("compute"); ComputePipeline
        }
        pub fn create_render_pipeline(&self, d: &RenderPipelineDescriptor<'_>) -> RenderPipeline {
            // Read the specialization fields as a real device would.
            let _n = d.vertex.compilation_options.constants.len()
                + d.fragment.as_ref().map_or(0, |f| f.compilation_options.constants.len());
            driver("render"); RenderPipeline
        }
    }
}
fn main() {
    use wgpu::*;
    let c = [("a", 2.0)];
    let f = [("b", 3.0), ("c", 4.0)];
    if std::env::args().nth(1).unwrap() == "compute" {
        compute_pipeline(&Device, &ComputePipelineDescriptor {
            label: Some("independent compute"), entry_point: Some("work"),
            compilation_options: Options { constants: &c },
        });
    } else {
        render_pipeline(&Device, &RenderPipelineDescriptor {
            label: Some("independent render"),
            vertex: Stage { entry_point: Some("vs"), compilation_options: Options { constants: &c } },
            fragment: Some(Stage { entry_point: Some("fs"), compilation_options: Options { constants: &f } }),
        });
    }
}
'''


class TraceContracts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory(prefix="core-3070-trace-")
        source = (ROOT / "src/pipeline_cache.rs").read_text()
        # No private production access, env mutation, GPU, or changes to shipped code.
        functions = "\n".join(definition(source, "fn", n) for n in
                              ("trace_on", "trace", "traced", "compute_pipeline", "render_pipeline"))
        rust = Path(cls.temp.name) / "probe.rs"
        rust.write_text(MOCK + "\n" + functions)
        cls.probe = Path(cls.temp.name) / "probe"
        subprocess.run(["rustc", "--edition=2024", "-Dwarnings", str(rust), "-o", str(cls.probe)],
                       check=True, timeout=60, capture_output=True, text=True)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def run_probe(self, kind, setting=None, **extra):
        env = dict(os.environ, **extra)
        env.pop("CUBARIUM_PIPELINE_TRACE", None)
        if setting is not None:
            env["CUBARIUM_PIPELINE_TRACE"] = setting
        return subprocess.run([str(self.probe), kind], env=env, capture_output=True,
                              text=True, timeout=10)

    def test_default_is_silent_for_both_pipeline_kinds(self):
        for kind in ("compute", "render"):
            with self.subTest(kind=kind):
                p = self.run_probe(kind)
                self.assertEqual(p.returncode, 0, p.stderr)
                self.assertEqual(p.stderr, f"DRIVER {kind}\n")

    def test_create_is_visible_and_flushed_inside_creation_then_ok(self):
        for kind, entries in (("compute", ('"work"',)), ("render", ('"vs"', '"fs"'))):
            with self.subTest(kind=kind):
                env = dict(os.environ, CUBARIUM_PIPELINE_TRACE="1", PROBE_GATE="1")
                # Binary unbuffered pipe: wait for complete lines before releasing creation.
                p = subprocess.Popen([str(self.probe), kind], env=env, stdin=subprocess.PIPE,
                                     stderr=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)
                try:
                    pending = b""
                    while pending.count(b"\n") < 2:
                        ready, _, _ = select.select([p.stderr], [], [], 5)
                        self.assertTrue(ready, "create line was not flushed before blocked creation")
                        pending += os.read(p.stderr.fileno(), 4096)
                    lines = pending.decode().splitlines()
                    self.assertTrue(lines[0].startswith(f"pipeline-trace: create {kind} "), lines)
                    self.assertEqual(lines[1], f"DRIVER {kind}")
                    self.assertIn(f'"independent {kind}"', lines[0])
                    for entry in entries:
                        self.assertIn(entry, lines[0])
                    self.assertNotIn("pipeline-trace: ok", pending.decode())
                    tail, err = p.communicate(b"go\n", timeout=10)
                    self.assertEqual(p.returncode, 0, err)
                    self.assertEqual(tail, b"")
                    self.assertRegex(err.decode(), rf'^pipeline-trace: ok {kind} .* \d+ ms\n$')
                    self.assertIn(lines[0].removeprefix("pipeline-trace: create "), err.decode())
                finally:
                    if p.poll() is None:
                        p.kill()
                    p.communicate()

    def test_trace_names_specialization_constant_counts_for_each_kind(self):
        for kind, allowed in (("compute", ([1],)), ("render", ([3], [1, 2]))):
            with self.subTest(kind=kind):
                p = self.run_probe(kind, "1")
                self.assertEqual(p.returncode, 0, p.stderr)
                lines = [s for s in p.stderr.splitlines() if s.startswith("pipeline-trace:")]
                self.assertEqual(len(lines), 2, p.stderr)
                for line in lines:
                    counts = list(map(int, re.findall(r"constants\s+(\d+)", line)))
                    self.assertIn(counts, allowed, p.stderr)

    def test_a_creation_failure_leaves_create_without_ok(self):
        for kind in ("compute", "render"):
            with self.subTest(kind=kind):
                p = self.run_probe(kind, "1", PROBE_PANIC="1")
                self.assertNotEqual(p.returncode, 0)
                self.assertLess(p.stderr.index(f"pipeline-trace: create {kind}"),
                                p.stderr.index(f"DRIVER {kind}"))
                self.assertNotIn("pipeline-trace: ok", p.stderr)


class OrderedGuards(unittest.TestCase):
    def test_float_guard_complements_include_unordered_inputs(self):
        main = (HERE / "main.wgsl").read_text()
        # Test the actual two ordered predicates, not a guessed implementation.
        cases = (("rcore.wgsl", "rcProbeAt", "t0", "t1", ">=", "<"),
                 ("rcore_water.wgsl", "rcWaterWalk", "span.x", "span.y", ">=", "<"),
                 ("rcore_sky.wgsl", "skFogSpan", "tb", "ta", "<=", ">"))
        import operator
        compare = {">=": operator.ge, "<": operator.lt, "<=": operator.le, ">": operator.gt}
        values = (-float("inf"), -1.0, -0.0, 0.0, 2.0**-149, 1.0, float("inf"), float("nan"))
        for file, name, a, b, old_op, new_op in cases:
            with self.subTest(function=name):
                old = definition(main, "fn", name)
                new = definition((ROOT / "shaders" / file).read_text(), "fn", name)
                old_guard = re.search(rf"if \(({re.escape(a)}) (>=|<=|<|>) ({re.escape(b)})\)", old)
                # The continuation is written either `a op b` or `!(a op b)`.
                new_guard = re.search(rf"if \((?:live && )?(!\()?({re.escape(a)}) (>=|<=|<|>) ({re.escape(b)})\)?\)", new)
                self.assertIsNotNone(old_guard)
                self.assertIsNotNone(new_guard)
                negated = new_guard[1] is not None
                old_cmp, new_op = compare[old_guard[2]], compare[new_guard[3]]
                new_cmp = (lambda x, y: not new_op(x, y)) if negated else new_op
                witnesses = [(x, y) for x in values for y in values if (not old_cmp(x, y)) != new_cmp(x, y)]
                self.assertEqual(witnesses, [], f"{name}: old continuation !({a} {old_guard[2]} {b}), "
                                 f"new continuation {'!' if negated else ''}({a} {new_guard[3]} {b}); witnesses {witnesses}")


if __name__ == "__main__":
    unittest.main()
