#!/usr/bin/env python3
"""Run a tree job's command on a host that is not the desktop (standalone, stdlib only).

    portrun.py --paths JOB/.portable/TASK.json -- COMMAND ...

labd (kinds/command.py, a job with `tree`; daemon.prepare) runs this inside snaprun.py, whose working
directory is the commit's tree unpacked under the host's labd root. The paths file says:
  map      {local path: its copy here}: the job's tree ("{TREE}": this tree), its outputs folder (the
           task's out here) and every staged file (saves, configs, the fine models);
  scripts  the job's scripts as staged here: each literal local path in them is rewritten to its copy
           (a whole path only: /build/scratch/X never matches /build/scratch/X-sheet.png);
  links    {path in the tree: staged copy}: files the source archive leaves out (the voxel textures,
           the fine models under art/gen/runs), linked into the tree;
  out      the task's out here.
The command then runs with LAB_TREE (this tree), LAB_OUT and its argv's local paths rewritten too.
Wrysk 2026-12-06: "make the capture jobs able to run on the remote cards too!!! stop depending on
local files! we can copy them!"
"""

import argparse
import json
import os
from pathlib import Path
import re
import sys

BOUNDARY = r"(?=$|[/\s'\"`;:|&<>()$=,\]}])"


def expand(value, tree):
    return os.path.expanduser(str(value).replace("{TREE}", tree))


def rewriter(mapping):
    """A function rewriting every whole local path of `mapping` in a text, longest first."""
    items = sorted(mapping.items(), key=lambda item: len(item[0]), reverse=True)
    if not items:
        return lambda text: text
    pattern = re.compile("|".join(f"(?:{re.escape(source)}){BOUNDARY}" for source, _ in items))
    table = dict(items)
    return lambda text: pattern.sub(lambda m: table[m.group(0)], text)


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--paths", required=True)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    command = args.command[1:] if args.command[:1] == ["--"] else args.command
    if not command:
        parser.error("no command")
    tree = os.getcwd()
    spec = json.loads(Path(os.path.expanduser(args.paths)).read_text())
    mapping = {source: expand(target, tree) for source, target in spec.get("map", {}).items()}
    rewrite = rewriter(mapping)
    for rel, staged in spec.get("links", {}).items():
        place = Path(tree) / rel
        if place.is_symlink():
            place.unlink()   # an earlier job's copy: this job's staged one replaces it
        elif place.exists():
            continue         # the commit has it itself
        place.parent.mkdir(parents=True, exist_ok=True)
        place.symlink_to(expand(staged, tree))
    for script in spec.get("scripts", []):
        path = Path(expand(script, tree))
        try:
            text = path.read_text()
        except (OSError, UnicodeDecodeError):
            continue
        changed = rewrite(text)
        if changed != text:
            path.write_text(changed)
    env = dict(os.environ, LAB_TREE=tree, LAB_OUT=expand(spec.get("out", ""), tree))
    command = [rewrite(word) for word in command]
    sys.stdout.flush()
    os.execvpe(command[0], command, env)


if __name__ == "__main__":
    main()
