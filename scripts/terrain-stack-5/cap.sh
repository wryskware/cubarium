#!/usr/bin/env bash
# cap.sh <command...>: run under a hard 16 GB memory cap with no swap (a cap kill is a
# finding: exit 137 in the logs). The command keeps its own pinning (scripts/run-study.py).
exec systemd-run --user --scope --quiet -p MemoryMax=16G -p MemorySwapMax=0 -- "$@"
