#!/usr/bin/env python3
"""Stream one cost run; verify every thread once after its settled-world line."""
import os
from pathlib import Path
import subprocess
import sys


def cpus(value):
    result = set()
    for span in value.split(","):
        ends = list(map(int, span.split("-")))
        result.update(range(ends[0], ends[-1] + 1))
    return result


def main():
    allowed = os.sched_getaffinity(0)
    if len(allowed) < 8:
        raise RuntimeError("eight workers need at least eight assigned CPUs")
    # labd pins this entire timing pair to one L3; run-study must retain that mask.
    groups = set()
    for cpu in allowed:
        for index in Path(f"/sys/devices/system/cpu/cpu{cpu}/cache").glob("index*"):
            if (index / "level").read_text().strip() == "3":
                groups.add((index / "shared_cpu_list").read_text().strip())
    if len(groups) != 1:
        raise RuntimeError(f"timing task spans {len(groups)} L3 groups")
    checked = False
    with subprocess.Popen(sys.argv[2:], stdout=subprocess.PIPE, text=True) as child:
        try:
            for line in child.stdout:
                if not checked and " world " in line:
                    rows = []
                    for task in sorted(Path(f"/proc/{child.pid}/task").iterdir()):
                        status = (task / "status").read_text().splitlines()
                        mask = next(s.split(":", 1)[1].strip() for s in status
                                    if s.startswith("Cpus_allowed_list:"))
                        if not cpus(mask) <= allowed:
                            raise RuntimeError(f"thread {task.name} widened affinity: {mask}")
                        rows.append(f"{task.name} Cpus_allowed_list: {mask}")
                    Path(sys.argv[1]).write_text("\n".join(rows) + "\n")
                    checked = True
                print(line, end="", flush=True)
        except BaseException:
            child.kill()
            raise
    if child.returncode:
        raise SystemExit(child.returncode)
    if not checked:
        raise RuntimeError("cost run never emitted its settled-world line")


if __name__ == "__main__":
    main()
