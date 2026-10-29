#!/usr/bin/env python3
r"""The paired fork reader: tip minus base for every pair of an `ab` job forked from the library.

    python3 scripts/studies/fork_read.py read JOB_DIR [--band FILE] [--k 2] [--readouts PATTERNS]
                                         [--base ARM --tip ARM] [--json OUT]
    python3 scripts/studies/fork_read.py band JOB_DIR --out config/lab/bands/<world config stem>.json

Wrysk, 2026-10-28 ("go with A"): ecology checks fork both arms from warm library saves, read them
early against a measured noise band and stop early (design/7_Research/run-speed-opus-2026-10-28.md
§2 A-C; WORKING_POLICY.md "Verification runs"). Stdlib only; it reads files and never waits.

Pairs. An `ab` job made with `start_library` (labkit/kinds/ab.py) names each unit `<seed>a<age>`;
its runs are `early/<arm>/s<unit>/` then `continuation/<arm>/s<unit>/`. A pair is one unit's base
and tip arm (the job's first two arms unless --base/--tip). The fork minute is the library save's
minute (ab.json). A partial job is fine: a pair is read up to the last minute both arms reached.

Horizons: +1, +2 and +3 h after the fork, and the last common minute ("last"). Each cell is the
paired delta tip - base, absolute and relative to the base.

Readouts:
- census columns at the horizon minute: founders_* (live count), body_*, stands_*, film_organic,
  film_sites, litter;
- vitals states at the horizon minute: vitals_<column>_<lineage> for n_juvenile, n_adult,
  fullness_mean, stomach_fill_mean and fullness_p50_juvenile;
- rates over (fork, horizon], from vitals/: births_per_adult_h_<lineage> (bodies born in the window
  over adult-hours), deaths_per_body_h_<lineage> and deaths_<cause>_per_body_h_<lineage> (deaths by
  cause over body-hours).
  - Events are counted by their own minute, once per body id. A resumed run appends a segment
    (vitals/meta.json): rows a later segment supersedes (events at or after its start, on the
    abandoned timeline) are dropped, and a body seen again after a resume as "observed" keeps its
    born_minute, so it is neither lost nor counted twice (eco_read.py booked it by origin and
    missed births across resumes).
  - Adult- and body-hours integrate vitals' per-minute n_adult and n over the window.

The Veilhound's code identifier (`chorister`) is read from the census and life files and shown as
`veilhound`; readout names use `veilhound` (the code name is accepted too).

The band (config/lab/bands/<world config stem>.json) is sigma_pair per age, horizon and readout,
measured by `band` from an A/A fork job (config/lab/specs/fork-noise.toml: the same save at two
thread counts). sigma = 1.25 x mean |paired difference| (the research note's estimator; for a
normal difference sqrt(pi/2) = 1.2533), relative to the base where the base is nonzero. A cell
leaves the band when |delta| > k sigma (k = 2 by default). Pairs needed for a 20 % change are
(2 sigma / 0.2)^2, per age. "last" uses the band of the first tabulated horizon at or after it
(the noise grows with time, so that is the cautious one). labd's band stop rule
(scripts/lab/labkit/stops.py) uses `band_verdict` below.
"""

import argparse
import csv
import datetime
import fnmatch
import io
import json
import math
from pathlib import Path
import re
import sys

REPO = Path(__file__).resolve().parents[2]
VH, VH_NAME = "chorister", "veilhound"  # the Veilhound's code identifier, and its name
HORIZONS = (60, 120, 180)
STAGES = ("early", "continuation", "full")
CENSUS_PREFIXES = ("founders_", "body_", "stands_")
# Per-lineage vitals states read at the horizon minute, as vitals_<column>_<lineage>.
VITALS_COLUMNS = ("n_juvenile", "n_adult", "fullness_mean", "stomach_fill_mean", "fullness_p50_juvenile")
CENSUS_COLUMNS = ("film_organic", "film_sites", "litter")
DELTA = 0.20
SIGMA_PER_MEAN_ABS = 1.25
ESTIMATOR = ("sigma = 1.25 x mean |tip - base| over the pairs that reached the horizon (for a normal "
             "difference sqrt(pi/2) = 1.2533); sigma_rel uses (tip - base) / base over pairs with a nonzero base")
BIRTHS = re.compile(r"^births_per_adult_h_(?P<lin>[^_]+)$")
DEATHS = re.compile(r"^deaths_(?:(?P<cause>.+)_)?per_body_h_(?P<lin>[^_]+)$")
VITAL = re.compile(r"^vitals_(?P<col>.+)_(?P<lin>[^_]+)$")


def display(name):
    return name.replace(VH, VH_NAME)


def code(name):
    return name.replace(VH_NAME, VH)


def number(value):
    try:
        result = float(value)
    except (TypeError, ValueError):
        return None
    return result if math.isfinite(result) else None


_CACHE = {}


def complete_rows(path):
    """(header, rows as lists) of a CSV, ignoring an in-flight final line; cached by size and mtime."""
    path = Path(path)
    try:
        stat = path.stat()
    except FileNotFoundError:
        return None, []
    key = (str(path), stat.st_size, stat.st_mtime_ns)
    if key not in _CACHE:
        text = path.read_text(errors="replace")
        rows = list(csv.reader(io.StringIO(text[:text.rfind("\n") + 1])))
        header = rows[0] if rows else None
        body = [r for r in rows[1:] if header and len(r) == len(header)]
        if len(_CACHE) > 96:
            _CACHE.clear()
        _CACHE[key] = (header, body)
    return _CACHE[key]


def last_index(header):
    """Column -> index; a repeated column name reads its last copy (csv.DictReader's rule)."""
    return {name: i for i, name in enumerate(header)}


class Run:
    """One arm's run of one unit: its stage roots in time order (early, then continuation)."""

    def __init__(self, roots):
        self.roots = [Path(r) for r in roots]
        self._census = None
        self._events = None
        self._rates = {}

    # -- census --------------------------------------------------------------------------------
    def census(self):
        """{minute: (index, row)}; a later stage wins a shared minute (the continuation's first row)."""
        if self._census is None:
            rows = {}
            for root in self.roots:
                header, body = complete_rows(root / "census.csv")
                if not header:
                    continue
                index = last_index(header)
                column = index.get("sim_min", index.get("minute"))
                if column is None:
                    continue
                for row in body:
                    minute = number(row[column])
                    if minute is not None:
                        rows[minute] = (index, row)
            self._census = dict(sorted(rows.items()))
        return self._census

    def census_header(self):
        names = set()
        for index, _ in list(self.census().values())[:1]:
            names = set(index)
        return names

    def last(self):
        rows = self.census()
        return max(rows) if rows else None

    def census_value(self, column, minute):
        """The column at the last census row at or before `minute`, once the run has reached it."""
        rows = self.census()
        if not rows or max(rows) < minute:
            return None
        best = None
        for m in rows:
            if m > minute:
                break
            best = m
        if best is None:
            return None
        index, row = rows[best]
        return number(row[index[column]]) if column in index else None

    def census_series(self, column):
        return [(m, number(row[index[column]])) for m, (index, row) in self.census().items() if column in index]

    # -- vitals and life -------------------------------------------------------------------------
    def segments(self):
        """[(root, segment, start, valid_until)] in time order. A later segment (a resume, or the next
        stage's load) supersedes everything at or after its start."""
        entries = []
        for i, root in enumerate(self.roots):
            meta = root / "vitals" / "meta.json"
            listed = []
            try:
                listed = [(int(s["segment"]), float(s["minute_start"]))
                          for s in json.loads(meta.read_text()).get("segments", [])]
            except (OSError, ValueError, KeyError, TypeError):
                header, body = complete_rows(root / "vitals" / "vitals.csv")
                if header and "segment" in header and "minute" in header:
                    starts = {}
                    for row in body:
                        seg, minute = row[header.index("segment")], number(row[header.index("minute")])
                        if minute is not None and seg.isdigit():
                            starts[int(seg)] = min(starts.get(int(seg), minute), minute)
                    listed = sorted(starts.items())
            entries.extend((i, seg, start) for seg, start in sorted(listed))
        result = []
        for j, (i, seg, start) in enumerate(entries):
            later = [s for _, _, s in entries[j + 1:]]
            result.append((i, seg, start, min(later) if later else math.inf))
        return result

    def events(self):
        """Valid vitals rows {lineage: [(minute, n, n_adult)]}, births {lineage: {id: minute}},
        deaths {lineage: {id: (minute, cause)}} and the last valid vitals minute."""
        if self._events is not None:
            return self._events
        valid = {(i, seg): (start, until) for i, seg, start, until in self.segments()}
        vitals, births, deaths, last = {}, {}, {}, None
        for i, root in enumerate(self.roots):
            header, body = complete_rows(root / "vitals" / "vitals.csv")
            if header:
                h = last_index(header)
                for row in body:
                    minute = number(row[h["minute"]])
                    seg = int(row[h["segment"]]) if "segment" in h and row[h["segment"]].isdigit() else 1
                    start, until = valid.get((i, seg), (-math.inf, math.inf))
                    if minute is None or not start <= minute < until:
                        continue
                    lineage = row[h["lineage"]]
                    vitals.setdefault(lineage, {})[minute] = (
                        number(row[h["n"]]) or 0.0, number(row[h.get("n_adult", h["n"])]) or 0.0,
                        {c: number(row[h[c]]) for c in VITALS_COLUMNS if c in h})
                    last = minute if last is None else max(last, minute)
            header, body = complete_rows(root / "vitals" / "life.csv")
            if not header:
                continue
            h = last_index(header)
            for row in body:
                seg = int(row[h["segment"]]) if "segment" in h and row[h["segment"]].isdigit() else 1
                _, until = valid.get((i, seg), (-math.inf, math.inf))
                lineage, body_id = row[h["lineage"]], row[h["id"]]
                born = number(row[h["born_minute"]])
                if born is not None and born < until:
                    births.setdefault(lineage, {})[body_id] = born
                died = number(row[h["died_minute"]])
                if died is not None and died < until:
                    deaths.setdefault(lineage, {})[body_id] = (died, row[h["cause"]] or "unknown")
        self._events = dict(vitals={k: sorted(v.items()) for k, v in vitals.items()}, births=births,
                            deaths=deaths, last=last)
        return self._events

    def rates(self, fork, end):
        """Rate readouts over (fork, end]; None until the vitals reach `end`."""
        key = (fork, end)
        if key in self._rates:
            return self._rates[key]
        data = self.events()
        if data["last"] is None or data["last"] < end:
            return None
        out = {}
        for lineage, rows in data["vitals"].items():
            body_h = adult_h = 0.0
            previous = fork
            for minute, (n, adult, _) in rows:
                if minute <= fork:
                    continue
                if minute > end:
                    break
                dt = (minute - previous) / 60
                body_h, adult_h, previous = body_h + n * dt, adult_h + adult * dt, minute
            name = display(lineage)
            born = sum(1 for m in data["births"].get(lineage, {}).values() if fork < m <= end)
            out[f"births_per_adult_h_{name}"] = born / adult_h if adult_h > 0 else None
            dead = [cause for m, cause in data["deaths"].get(lineage, {}).values() if fork < m <= end]
            out[f"deaths_per_body_h_{name}"] = len(dead) / body_h if body_h > 0 else None
            for cause in set(dead):
                out[f"deaths_{display(cause)}_per_body_h_{name}"] = dead.count(cause) / body_h
            out[f"_body_h_{name}"] = body_h
            state = [values for minute, (_, _, values) in rows if minute <= end]
            for column, value in (state[-1] if state else {}).items():
                out[f"vitals_{column}_{name}"] = value
        self._rates[key] = out
        return out

    def rate_names(self):
        names = set()
        data = self.events()
        for lineage in data["vitals"]:
            name = display(lineage)
            names |= {f"births_per_adult_h_{name}", f"deaths_per_body_h_{name}"}
            names |= {f"vitals_{c}_{name}" for c in (data["vitals"][lineage][0][1][2] if data["vitals"][lineage] else {})}
            names |= {f"deaths_{display(c)}_per_body_h_{name}" for _, c in data["deaths"].get(lineage, {}).values()}
        return names

    # -- readouts --------------------------------------------------------------------------------
    def readout_names(self):
        census = {display(c) for c in self.census_header()
                  if c.startswith(CENSUS_PREFIXES) or c in CENSUS_COLUMNS}
        return census | self.rate_names()

    def value(self, readout, fork, minute):
        if is_rate(readout):
            rates = self.rates(fork, minute)
            if rates is None:
                return None
            if readout in rates:
                return rates[readout]
            match = BIRTHS.match(readout) or DEATHS.match(readout)
            # A cause this run never saw is zero wherever its lineage was present.
            return 0.0 if match and rates.get(f"_body_h_{match['lin']}", 0) > 0 else None
        return self.census_value(code(readout), minute)

    def reached(self, readout, minute):
        if is_rate(readout):
            last = self.events()["last"]
            return last is not None and last >= minute and (self.last() or -1) >= minute
        last = self.last()
        return last is not None and last >= minute


def is_rate(readout):
    """Readouts read from vitals/ (rates over the window, and vitals states at its end)."""
    return bool(BIRTHS.match(readout) or DEATHS.match(readout) or VITAL.match(readout))


def is_count(readout):
    return readout.startswith(CENSUS_PREFIXES) or readout in CENSUS_COLUMNS


def delta(base, tip):
    if base is None or tip is None:
        return None
    return dict(base=base, tip=tip, abs=tip - base, rel=(tip - base) / base if base else None)


# -- jobs ----------------------------------------------------------------------------------------

class Pair:
    def __init__(self, unit, age, fork, base, tip):
        self.unit, self.age, self.fork, self.base, self.tip = unit, age, fork, base, tip

    def last(self):
        a, b = self.base.last(), self.tip.last()
        return None if a is None or b is None else min(a, b)

    def delta(self, readout, minute):
        if not (self.base.reached(readout, minute) and self.tip.reached(readout, minute)):
            return None
        return delta(self.base.value(readout, self.fork, minute), self.tip.value(readout, self.fork, minute))


def manifest(job):
    path = Path(job) / "ab.json"
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError) as error:
        raise SystemExit(f"{path}: {error} (an ab job folder made with start_library)")


def unit_age(unit):
    match = re.fullmatch(r"(\d+)a(\d+)", str(unit))
    return int(match[2]) if match else None


def roots(job, arm, unit):
    return [Path(job) / stage / arm / f"s{unit}" for stage in STAGES
            if (Path(job) / stage / arm / f"s{unit}").is_dir()]


def pairs(job, base=None, tip=None):
    data = manifest(job)
    args = data.get("args", {})
    saves = (args.get("start_library") or {}).get("saves")
    if not saves:
        raise SystemExit(f"{job}: not a start_library ab job (ab.json has no start_library saves)")
    arms = list(args.get("arms") or data.get("arms") or {})
    base, tip = base or arms[0], tip or arms[1]
    result = []
    for unit, save in saves.items():
        b, t = roots(job, base, unit), roots(job, tip, unit)
        if not b or not t:
            continue
        result.append(Pair(unit, int(save.get("age", unit_age(unit))), float(save["minute"]), Run(b), Run(t)))
    return (base, tip), result, args


def unpaired(job, base, tip):
    """The library units that only one arm (or neither) has a run for: never paired, always reported."""
    saves = (manifest(job).get("args", {}).get("start_library") or {}).get("saves") or {}
    lacking = {}
    for unit in saves:
        gone = [arm for arm in (base, tip) if not roots(job, arm, unit)]
        if gone:
            lacking[unit] = gone
    return lacking


# -- the band ------------------------------------------------------------------------------------

def default_band(args):
    return REPO / "config/lab/bands" / f"{Path(args.get('config_path', 'terrarium-wide')).stem}.json"


def load_band(path):
    try:
        return json.loads(Path(path).read_text())
    except FileNotFoundError:
        return None


def band_cell(band, age, horizon_min, readout):
    """The band for (age, horizon, readout); a horizon between rows takes the next tabulated one."""
    if not band:
        return None
    table = band.get("bands", {}).get(str(age), {})
    for h in sorted(int(k) for k in table):
        if h >= horizon_min - 1e-9:
            return table[str(h)].get(readout) or table[str(h)].get(display(readout))
    return None


def sigma_of(cell, scale="rel"):
    if not cell:
        return None
    value = cell.get(f"sigma_{scale}")
    return value if value is not None and cell.get("n_rel" if scale == "rel" else "n", 0) >= 1 else None


def pairs_needed(sigma, delta_=DELTA):
    """(2 sigma / delta)^2 pairs for a change delta; undefined (None) when no noise was measured."""
    return None if not sigma else max(1, math.ceil((2 * sigma / delta_) ** 2))


def outside(change, cell, k):
    """True/False when a band is measured for this cell; None when it cannot say."""
    if change is None or not cell:
        return None
    if change["rel"] is not None and sigma_of(cell, "rel"):
        return abs(change["rel"]) > k * cell["sigma_rel"]
    if sigma_of(cell, "abs"):
        return abs(change["abs"]) > k * cell["sigma_abs"]
    return None


def short(value):
    return float(f"{value:.6g}")


def measure_band(job, base=None, tip=None):
    (base, tip), found, args = pairs(job, base, tip)
    readouts = sorted(set().union(*(p.base.readout_names() | p.tip.readout_names() for p in found)) if found else [])
    pair_info, bands = {}, {}
    for p in found:
        last = p.last()
        pair_info[p.unit] = dict(age=p.age, fork_minute=p.fork, last_minute=last,
                                 complete=last is not None and last >= p.fork + HORIZONS[-1])
    for age in sorted({p.age for p in found}):
        for h in HORIZONS:
            cells = {}
            for readout in readouts:
                changes = [c for p in found if p.age == age for c in [p.delta(readout, p.fork + h)] if c is not None]
                if not changes:
                    continue
                rel = [abs(c["rel"]) for c in changes if c["rel"] is not None]
                cells[readout] = dict(
                    sigma_abs=short(SIGMA_PER_MEAN_ABS * sum(abs(c["abs"]) for c in changes) / len(changes)),
                    sigma_rel=short(SIGMA_PER_MEAN_ABS * sum(rel) / len(rel)) if rel else None,
                    n=len(changes), n_rel=len(rel),
                    base_mean=short(sum(c["base"] for c in changes) / len(changes)))
            bands.setdefault(str(age), {})[str(h)] = cells
    complete = sum(1 for v in pair_info.values() if v["complete"])
    cells = [c for t in bands.values() for cs in t.values() for c in cs.values()]
    zero = sum(1 for c in cells if not c["sigma_abs"])
    verdict = (f"{zero} of {len(cells)} cells have sigma 0: the arms are identical in those readouts at those "
               f"horizons, so the job measured no noise there and no band stop rule can use them")
    if cells and zero == len(cells):
        verdict = (f"NO NOISE MEASURED: every paired difference is zero in all {len(cells)} cells (the arms are "
                   f"byte-identical in every readout); the A/A perturbation did not perturb, so this file holds "
                   f"no usable band")
    return dict(verdict=verdict, zero_cells=zero, cells=len(cells),
        world_config=args.get("config_path"), source_job=Path(job).resolve().name,
        source_out=str(Path(job).resolve()), source_spec="config/lab/specs/fork-noise.toml",
        arms=[base, tip], estimator=ESTIMATOR, created=datetime.date.today().isoformat(),
        pair_count=dict(complete=complete, partial=len(pair_info) - complete, total=len(pair_info)),
        note=("Partial pairs (both arms stopped early by the run check) count at every horizon they reached "
              "(pairs: last_minute); n is each cell's pair count. A cell with sigma 0 saw no difference: no band."),
        pairs=pair_info, horizons_min=list(HORIZONS), bands=bands)


# -- the band stop rule (labd) -------------------------------------------------------------------

def band_verdict(base, tip, readout, fork, horizon_min, k, sigma, scale="rel"):
    """labd's band stop for one pair: dict(verdict="left"|"inside", minute, delta) or None (wait).

    A census readout leaves once |delta| > k sigma at any common minute up to the horizon (its noise
    grows with time, so the horizon's band is the cautious one before it); a rate is read at the
    horizon only (a short window's rate is noisier than the horizon's). Inside: the pair reached
    the horizon without leaving."""
    pair = Pair("", 0, fork, base, tip)
    end = fork + horizon_min
    last = pair.last()
    if last is None:
        return None
    limit = k * sigma

    def out(change):
        value = change and change["rel" if scale == "rel" else "abs"]
        return value is not None and abs(value) > limit

    if not is_rate(readout):
        column = code(readout)
        tips = dict(tip.census_series(column))
        for minute, value in base.census_series(column):
            if minute <= fork or minute > min(last, end):
                continue
            change = delta(value, tips.get(minute))
            if out(change):
                return dict(verdict="left", minute=minute, delta=change)
    if last < end:
        return None
    change = pair.delta(readout, end)
    if change is None or change["rel" if scale == "rel" else "abs"] is None:
        return None  # a zero base has no relative delta: the pair runs on
    if out(change):
        return dict(verdict="left", minute=end, delta=change)
    return dict(verdict="inside", minute=end, delta=change)


# -- the report ----------------------------------------------------------------------------------

def cell_text(change, flag):
    if change is None:
        return "-"
    a = change["abs"]
    text = f"{a:+.0f}" if abs(a) >= 10 or float(a).is_integer() else f"{a:+.3g}"
    text += f" ({change['rel'] * 100:+.0f}%)" if change["rel"] is not None else " (base 0)"
    return text + ("*" if flag else "")


def read(job, band_path=None, k=2.0, patterns=None, base=None, tip=None):
    (base, tip), found, args = pairs(job, base, tip)
    band_path = Path(band_path) if band_path else default_band(args)
    band = load_band(band_path)
    readouts = sorted(set().union(*(p.base.readout_names() | p.tip.readout_names() for p in found)) if found else [])
    if patterns:
        readouts = [r for r in readouts if any(fnmatch.fnmatch(r, pat) for pat in patterns)]
    ages = sorted({p.age for p in found})
    lines, result, left = [], dict(job=str(job), base=base, tip=tip, band=str(band_path), k=k, pairs={},
                                    horizons={}), []
    p = lines.append
    p(f"fork_read {Path(job).resolve().name}: tip {tip} - base {base}; k = {k:g}")
    p(f"band: {band_path}" + (f" (source {band['source_job']}, {band['pair_count']['complete']} complete + "
                               f"{band['pair_count']['partial']} partial pairs)" if band else " MISSING: no band column"))
    if band and band.get("verdict"):
        p(f"band verdict: {band['verdict']}")
    lacking = unpaired(job, base, tip)
    result["unpaired"] = lacking
    if lacking:
        p("unpaired (not read): " + ", ".join(f"{u} (no {' or '.join(arms)} run)" for u, arms in sorted(lacking.items())))
    if not found:
        p("no pair yet: no unit has both arms' runs in this job folder")
    for pair in found:
        last = pair.last()
        reach = "not started" if last is None else f"m{pair.fork:g} -> m{last:g} (+{(last - pair.fork) / 60:.2f} h)"
        p(f"  pair {pair.unit}: age {pair.age}, {reach}")
        result["pairs"][pair.unit] = dict(age=pair.age, fork=pair.fork, last=last)
    lasts = [pair.last() - pair.fork for pair in found if pair.last() is not None]
    horizons = [(f"+{h // 60} h", h) for h in HORIZONS]
    if lasts:
        horizons.append(("last", None))
    for label, h in horizons:
        rows = []
        for readout in readouts:
            cells, flags = [], []
            for pair in found:
                last = pair.last()
                minute = pair.fork + h if h is not None else last
                change = pair.delta(readout, minute) if minute is not None else None
                cell = band_cell(band, pair.age, (minute - pair.fork) if minute is not None else 0, readout)
                flag = outside(change, cell, k)
                cells.append(change)
                flags.append(flag)
                if flag:
                    left.append((label, readout, pair.unit, change, cell))
                result["horizons"].setdefault(label, {}).setdefault(readout, {})[pair.unit] = \
                    dict(change, out=flag, minute=minute) if change else None
            if all(c is None for c in cells):
                continue
            sig = []
            for age in ages:
                cell = band_cell(band, age, h if h is not None else 0, readout) if h is not None else None
                s = sigma_of(cell)
                sig.append(f"{s * 100:.0f}%/{pairs_needed(s)}" if s else ("0/-" if cell else "-"))
            rows.append((readout, cells, flags, sig))
        if not rows:
            continue
        p("")
        p(f"== {label}" + (" (each pair's last common minute)" if h is None else f" after the fork"))
        width = max(len(r[0]) for r in rows)
        head = " ".join(f"{pair.unit:>16}" for pair in found)
        sig_head = " ".join(f"{'s' + str(a) + '/n20':>9}" for a in ages) if h is not None else ""
        p(f"{'readout':<{width}} {head} {sig_head}")
        for readout, cells, flags, sig in rows:
            text = " ".join(f"{cell_text(c, f):>16}" for c, f in zip(cells, flags))
            p(f"{readout:<{width}} {text} " + (" ".join(f"{s:>9}" for s in sig) if h is not None else ""))
    p("")
    p(f"columns: delta tip - base (relative to base); * = outside {k:g} x band; s<age>/n20 = sigma_pair "
      f"(relative) and pairs needed for a 20 % change, (2 sigma / 0.2)^2")
    p("")
    if left:
        p(f"LEFT THE BAND ({len(left)} cells):")
        by = {}
        for label, readout, unit, change, cell in left:
            by.setdefault((readout, label), []).append((unit, change, cell))
        for (readout, label), items in sorted(by.items()):
            text = ", ".join(f"{u} {cell_text(c, False)} vs {k:g}s "
                             f"{(k * cell['sigma_rel'] * 100 if c['rel'] is not None and cell.get('sigma_rel') else k * cell['sigma_abs']):.3g}"
                             f"{'%' if c['rel'] is not None and cell.get('sigma_rel') else ''}"
                             for u, c, cell in items)
            p(f"  {readout} {label}: {text}")
    else:
        p("LEFT THE BAND: none" + ("" if band else " (no band loaded)"))
    result["left"] = [dict(horizon=l, readout=r, pair=u) for l, r, u, _, _ in left]
    return "\n".join(lines) + "\n", result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    r = sub.add_parser("read", help="paired deltas of an ab start_library job")
    r.add_argument("job")
    r.add_argument("--band", help="band file (default config/lab/bands/<world config stem>.json)")
    r.add_argument("--k", type=float, default=2.0)
    r.add_argument("--readouts", help="comma-separated fnmatch patterns, e.g. 'founders_*,births_*'")
    r.add_argument("--base")
    r.add_argument("--tip")
    r.add_argument("--json", help="also write the cells as JSON here")
    r.add_argument("--out", help="write the report here instead of stdout")
    b = sub.add_parser("band", help="measure the band from an A/A fork job")
    b.add_argument("job")
    b.add_argument("--out", required=True)
    b.add_argument("--base")
    b.add_argument("--tip")
    args = parser.parse_args(argv)
    if args.command == "band":
        data = measure_band(args.job, args.base, args.tip)
        Path(args.out).parent.mkdir(parents=True, exist_ok=True)
        Path(args.out).write_text(json.dumps(data, indent=1) + "\n")
        print(f"band: {args.out}: {data['pair_count']} from {data['source_job']}")
        return 0
    text, data = read(args.job, args.band, args.k, args.readouts.split(",") if args.readouts else None,
                      args.base, args.tip)
    if args.json:
        Path(args.json).write_text(json.dumps(data, indent=1, default=str) + "\n")
    if args.out:
        Path(args.out).write_text(text)
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
