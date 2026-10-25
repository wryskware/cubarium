#!/usr/bin/env bash
# One snapshot/slot lease: touched tests once, then both requested checks.
set -euo pipefail
cargo nextest run -p cubarium-voxel-colony -p cubarium-voxel-fauna -p cubarium-voxel \
  -E 'package(cubarium-voxel-colony) | (package(cubarium-voxel-fauna) & (test(/path_s2_tests::/) | test(/path_s3_tests::/))) | (package(cubarium-voxel) & (kind(test) & test(/^support_lookup::/)))' --no-fail-fast
printf '%s\n' 'PASS touched colony, graph-pool and support-lookup tests'
cargo check --workspace --all-targets
printf '%s\n' 'PASS cargo check --workspace --all-targets'
cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets
printf '%s\n' 'PASS cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets'
