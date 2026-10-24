#!/usr/bin/env bash
# RAISED-LAKES' 30-minute probe matrix on the fixture worlds, four instances side by side, each
# pinned to one L3 group by run-study.py and sized to 4 threads.
set -uo pipefail
bin="$1"; out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
CFG="config=$W/config/desktop/terrarium.toml"
run() {  # $1 slot, $2 name, rest: probe args
  local slot="$1" name="$2"; shift 2
  "$W/scripts/run-study.py" --slot "$slot" -- "$bin" "$CFG" seed=1 threads=4 minutes=30 "$@" \
    > "$out/$name.csv" 2> "$out/$name.err"
  echo "$name rc=$?" >> "$out/status.txt"
}
( run 0 rock-soil cases=rock,soil inits=share,dry arms=direct,simulate variants=base
  run 0 rock-soil-variants cases=rock,soil inits=share arms=direct variants=noevap,lined ) &
( run 1 chain cases=chain inits=share,dry arms=direct,simulate variants=base
  run 1 chain-variants cases=chain inits=share arms=direct variants=noevap,lined ) &
( run 2 spring cases=spring inits=share,dry arms=direct,simulate variants=base ) &
( run 3 declared cases=soil-declared,declared,fed inits=share arms=direct,simulate variants=base ) &
wait
printf 'probe finished: one CSV per group (rock-soil, chain, spring, declared, *-variants); status.txt\n' > "$out/DONE"
