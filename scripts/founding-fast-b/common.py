"""FOUNDING-FAST-B harness helpers: config variants, a child run with its peak RSS, a table."""
import json
import os
from pathlib import Path
import subprocess
import threading
import time


def variant(config, mode, out):
    """`config` with `[world.founding] water_preroll = mode` appended (no key is set there)."""
    text = Path(config).read_text()
    assert "[world.founding]" not in text, config
    path = Path(out) / f"{Path(config).stem}-{mode}.toml"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text + f'\n\n[world.founding]\nwater_preroll = "{mode}"\n')
    return path


def run(command, out, env=None, wall_s=None):
    """Run `command` with stdout/stderr into `out`; its wall time, rc and peak RSS (KiB)."""
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    start = time.monotonic()
    with (out / "stdout.log").open("w") as so, (out / "stderr.log").open("w") as se:
        child = subprocess.Popen(command, stdout=so, stderr=se, env=os.environ | (env or {}), start_new_session=True)
        peak = [0]

        def watch():
            while child.poll() is None:
                for pid in [child.pid, *children(child.pid)]:
                    try:
                        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
                            if line.startswith("VmHWM:"):
                                peak[0] = max(peak[0], int(line.split()[1]))
                    except (FileNotFoundError, ProcessLookupError):
                        pass
                time.sleep(1)

        t = threading.Thread(target=watch, daemon=True)
        t.start()
        try:
            rc = child.wait(timeout=wall_s)
        except subprocess.TimeoutExpired:
            child.kill()
            rc = "timeout"
        t.join(timeout=3)
    result = dict(command=[str(c) for c in command], rc=rc, wall_s=time.monotonic() - start, peak_rss_kib=peak[0])
    (out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    return result


def children(pid):
    todo, found = [pid], []
    while todo:
        n = todo.pop()
        try:
            kids = [int(c) for c in Path(f"/proc/{n}/task/{n}/children").read_text().split()]
        except (FileNotFoundError, ProcessLookupError):
            kids = []
        found += kids
        todo += kids
    return found
