# HARVEST-PROBE scripts (copies)

The live copies run from `art/gen/runs/harvest-probe-2026-10-19/` (untracked): `gen.py` wrote the
arms (`arms.json`, `specs/`), `read.py` reads them (`python3 -I read.py`; `--finish` writes the batch
`DONE`), `soak_rates.py` took the budget's fluxes from the colony soak. Both resolve paths from their
own directory, so run them there.
