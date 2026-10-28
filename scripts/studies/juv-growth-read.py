#!/usr/bin/env python3
"""Read a juv-growth A/B directory; also serves as labd's non-stopping analysis hook.

    python3 scripts/studies/juv-growth-read.py JOB_OUT

Writes juvenile-summary.md and young-over-time.csv. Run once after DONE for an exact
final refresh if the last asynchronous progress hook overlapped task completion.
"""
import csv
import fcntl
import json
import math
from pathlib import Path
import statistics
import sys

from juv_growth_ecology import census, life, num, runs_of

YOUNG = ("rider", "pup", "juvenile")
STAGES = (*YOUNG, "adult")
TARGET_MIN = 300


def display(lineage):
    # The input CSV and config use this existing lineage identifier.
    return "Veilhound" if lineage == "chorister" else lineage


def finite(value):
    value = num(value)
    return value if math.isfinite(value) else None


def fmt(value):
    return "NA" if value is None else f"{value:.4g}"


def weighted_quantile_readout(rows, stage, percentile):
    """A time mean of recorded minute quantiles, never a pooled-body quantile."""
    pairs = []
    for row in rows:
        value = finite(row.get(f"fullness_p{percentile}_{stage}"))
        count = finite(row.get(f"n_fullness_{stage}"))
        if value is not None and count is not None and count > 0:
            pairs.append((value, count))
    weight = sum(count for _, count in pairs)
    return sum(value * count for value, count in pairs) / weight if weight else None


def load_vitals(paths):
    by = {}
    for path in paths:
        with path.open() as stream:
            for row in csv.DictReader(stream):
                minute = finite(row.get("minute"))
                if minute is not None:
                    by[row["lineage"], minute] = row
    return by


def atomic(path, text):
    temporary = path.with_name(path.name + ".tmp")
    temporary.write_text(text)
    temporary.replace(path)


def report(root):
    found = runs_of([root])
    lines = ["# Juvenile growth: main versus tip", "",
             "Young means every non-adult animal body: rider, pup, or juvenile. Adult is the",
             "observatory's breeding-size transition, rather than reaching body_max. Bellwing",
             "field larvae are counted separately and do not use the body-growth rule.", "",
             "Reserve quantiles below are exact within each stage at each census minute.",
             "The stage's time summary is the body-minute-weighted mean of those minute",
             "quantiles. It is not a pooled quantile across ages, stages, seeds, or time;",
             "those cannot be reconstructed from existing summary telemetry. Raw per-minute",
             "stage p10/p50 and counts are in young-over-time.csv.", "",
             "Time to adult uses completed native-born cohorts only (matured_minute minus",
             "born_minute); missing maturation is reported, so survivor bias is visible.",
             "Young starvation share uses known-cause young deaths. Unknown departures may",
             "be dispersal and are listed separately rather than assumed to be deaths.", ""]
    timeline = []
    complete = True
    if set(found) != {(arm, str(seed)) for arm in ("main", "tip") for seed in (1, 2)}:
        complete = False
    for (arm, seed), files in sorted(found.items()):
        c = census(files["census"])
        rows = life(files["life"])
        by = load_vitals(files["vitals"])
        last = max(c, default=0)
        terminal = root / "continuation" / arm / f"s{seed}" / "run" / "DONE"
        complete &= last >= TARGET_MIN and terminal.is_file()
        lines += [f"## {arm}, seed {seed}: through {last:g} simulated minutes", "",
                  "| Lineage | Young deaths: starved / known | Share | Unknown young departures | Native born | Matured | No recorded maturation | Time to adult p50 / p10 (min) |",
                  "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"]
        lineages = sorted({lineage for lineage, _ in by} | {row["lineage"] for row in rows})
        for lineage in lineages:
            mine = [row for row in rows if row["lineage"] == lineage]
            young_dead = [row for row in mine if row.get("alive") == "false" and row.get("adult") != "true"]
            known = [row for row in young_dead if row.get("cause") not in ("", "unknown")]
            starved = sum(row.get("cause") == "starved" for row in known)
            born = [row for row in mine if row.get("origin") == "born"]
            durations = sorted(m - b for row in born
                               if (m := finite(row.get("matured_minute"))) is not None
                               and (b := finite(row.get("born_minute"))) is not None and m >= b)
            median = statistics.median(durations) if durations else None
            p10 = durations[round((len(durations) - 1) * .1)] if durations else None
            share = starved / len(known) if known else None
            lines.append(f"| {display(lineage)} | {starved} / {len(known)} | {fmt(share)} | "
                         f"{len(young_dead) - len(known)} | {len(born)} | {len(durations)} | "
                         f"{len(born) - len(durations)} | {fmt(median)} / {fmt(p10)} |")
        lines += ["", "| Lineage | Young stage | Sampled body-minutes | Time-mean p50 / p10 | Last stage p50 / p10 | Last sampled minute |",
                  "| --- | --- | ---: | ---: | ---: | ---: |"]
        for lineage in lineages:
            samples = [row for (name, _), row in sorted(by.items()) if name == lineage]
            for stage in YOUNG:
                active = [row for row in samples if (finite(row.get(f"n_fullness_{stage}")) or 0) > 0]
                count = sum(finite(row.get(f"n_fullness_{stage}")) or 0 for row in active)
                last_row = active[-1] if active else {}
                p50 = weighted_quantile_readout(active, stage, 50)
                p10 = weighted_quantile_readout(active, stage, 10)
                lines.append(f"| {display(lineage)} | {stage} | {count:g} | {fmt(p50)} / {fmt(p10)} | "
                             f"{fmt(finite(last_row.get(f'fullness_p50_{stage}')))} / "
                             f"{fmt(finite(last_row.get(f'fullness_p10_{stage}')))} | "
                             f"{fmt(finite(last_row.get('minute')))} |")
            for row in samples:
                young = sum(finite(row.get(f"n_{stage}")) or 0 for stage in YOUNG)
                item = dict(arm=arm, seed=seed, minute=row["minute"], lineage=display(lineage),
                            young=young, adult=row.get("n_adult", ""),
                            field_larvae=row.get("n_larva", ""))
                for stage in YOUNG:
                    for column in (f"n_{stage}", f"fullness_p10_{stage}", f"fullness_p50_{stage}"):
                        item[column] = row.get(column, "")
                timeline.append(item)
        lines += ["", "| Minute | Lineage | Young | Adult | Field larvae |",
                  "| ---: | --- | ---: | ---: | ---: |"]
        for minute in (0, 20, 60, 120, 180, 240, 300):
            for lineage in lineages:
                choices = [(m, row) for (name, m), row in by.items() if name == lineage and m <= minute]
                if not choices or minute > last:
                    continue
                actual, row = max(choices, key=lambda pair: pair[0])
                young = sum(finite(row.get(f"n_{stage}")) or 0 for stage in YOUNG)
                lines.append(f"| {actual:g} | {display(lineage)} | {young:g} | "
                             f"{row.get('n_adult', 'NA')} | {row.get('n_larva', 'NA')} |")
        lines.append("")
    state = "COMPLETE" if complete else "PARTIAL: run or telemetry not yet complete"
    lines.insert(2, f"Reader state: {state}")
    if not found:
        lines += ["No run CSV files yet.", ""]
    atomic(root / "juvenile-summary.md", "\n".join(lines))
    fields = ["arm", "seed", "minute", "lineage", "young", "adult", "field_larvae",
              *(column for stage in YOUNG for column in (f"n_{stage}", f"fullness_p10_{stage}", f"fullness_p50_{stage}"))]
    path = root / "young-over-time.csv"
    temporary = path.with_name(path.name + ".tmp")
    with temporary.open("w") as stream:
        writer = csv.DictWriter(stream, fields)
        writer.writeheader()
        writer.writerows(sorted(timeline, key=lambda item: (item["arm"], int(item["seed"]), float(item["minute"]), item["lineage"])))
    temporary.replace(path)
    atomic(root / "reader-state", state + "\n")


def main():
    root = Path(sys.argv[1]).resolve()
    root.mkdir(parents=True, exist_ok=True)
    # Acquire before reading; an older invocation cannot publish an older snapshot later.
    with (root / ".reader.lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        report(root)
    # Valid non-stopping lab hook response. labd owns the final DONE marker.
    print(json.dumps({"stop": False}))


if __name__ == "__main__":
    main()
