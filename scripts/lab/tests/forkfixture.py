"""Tiny synthetic start_library ab job folders for the fork reader and the band stop rule."""
import json
from pathlib import Path

LIFE = "id,lineage,origin,born_minute,died_minute,cause,segment"
VITALS = "minute,lineage,n,n_adult,segment"


def write(path, text):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    return path


def manifest(job, saves, arms=("main", "tip"), config="config/desktop/terrarium-wide.toml"):
    write(Path(job) / "ab.json", json.dumps(dict(args=dict(
        config_path=config, arms={a: {} for a in arms}, start_library=dict(saves=saves)))))


def census(root, rows, columns=("founders_bellwing",)):
    """rows: [(minute, value, ...)]"""
    lines = ["sim_min," + ",".join(columns)] + [",".join(str(v) for v in row) for row in rows]
    return write(Path(root) / "census.csv", "\n".join(lines) + "\n")


def vitals(root, rows, segments):
    """rows: [(minute, lineage, n, n_adult, segment)]; segments: [(segment, start)]."""
    write(Path(root) / "vitals/vitals.csv", "\n".join([VITALS] + [",".join(map(str, r)) for r in rows]) + "\n")
    write(Path(root) / "vitals/meta.json", json.dumps(dict(segments=[
        dict(segment=s, minute_start=start, minute_end=999) for s, start in segments])))


def life(root, rows):
    """rows: [(id, lineage, origin, born, died, cause, segment)]"""
    write(Path(root) / "vitals/life.csv", "\n".join([LIFE] + [",".join(map(str, r)) for r in rows]) + "\n")
