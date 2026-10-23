#!/usr/bin/env bash
# Identical measurement-only source instrumentation in both immutable lab snapshots.
set -eu
out=$1
mkdir -p "$out"
python3 - "$out" <<'PY'
import hashlib,json,sys
from pathlib import Path
p=Path('crates/cubarium/examples/voxel_census.rs')
s=p.read_text()
anchor=') {\n    if summary_start.loaded {'
insert=') {\n    // FOUNDING-FAST-A: identical measurement-only hook in both source snapshots.\n    if let Some(dir) = std::env::var_os("CUBARIUM_FOUNDING_SAVE") {\n        assert_eq!(minute0, 0, "founding save requires a fresh world");\n        SaveAt { dir: dir.into(), minute: Some(0) }.write(sim, 0);\n        return;\n    }\n    if summary_start.loaded {'
if s.count(anchor)!=1:
    raise SystemExit('refusing ambiguous census instrumentation anchor')
p.write_text(s.replace(anchor,insert))
Path(sys.argv[1],'instrumentation.json').write_text(json.dumps(dict(
    source='crates/cubarium/examples/voxel_census.rs',before_sha256=hashlib.sha256(s.encode()).hexdigest(),
    after_sha256=hashlib.sha256(p.read_bytes()).hexdigest(),hook_sha256=hashlib.sha256(insert.encode()).hexdigest(),
    insertion=insert,checkpoint_minute=0,live_ticks=0),indent=2)+'\n')
PY
export CARGO_BUILD_JOBS=4
export RUSTFLAGS="${RUSTFLAGS:-} --cap-lints=warn"
timeout 3600 cargo build --release -p cubarium --example voxel_census > "$out/build.log" 2>&1
