# ALLOC (design/memory-plan-2026-10-21.md §3.10): glibc malloc settings that hand freed
# memory back to the system, sourced by the launchers before they exec the app.
# - MALLOC_ARENA_MAX=2: two arenas, not one per pool thread holding its own freed pages;
# - MALLOC_MMAP_THRESHOLD_=1 MiB: a buffer of 1 MiB or more is its own mapping, unmapped
#   when freed (the default threshold climbs to 32 MiB, so founding's big scratch stayed);
# - MALLOC_TRIM_THRESHOLD_=32 MiB: free space at a heap's top past this goes back.
# Measured (labd 1021-094653 against 1021-094545, 512²): RSS after founding 4.83 GB against
# 5.73 GB. glibc reads these when the process starts, so they cannot be set from inside it.
# A value already in the environment wins; an empty one leaves glibc's default.
export MALLOC_ARENA_MAX="${MALLOC_ARENA_MAX-2}"
export MALLOC_MMAP_THRESHOLD_="${MALLOC_MMAP_THRESHOLD_-1048576}"
export MALLOC_TRIM_THRESHOLD_="${MALLOC_TRIM_THRESHOLD_-33554432}"
