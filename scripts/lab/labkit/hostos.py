"""The execution host's operating system: the one seam between Linux hosts and macOS (Darwin) hosts.

hosts.toml `os` ("linux", the default, or "darwin") picks a host's side. Linux hosts keep exactly the
scripts they had; a Darwin host (the MacBook, `space-puter`) gets these instead:

  - probe (`probe_script`): no /proc or /sys. `sysctl hw.logicalcpu` for the threads, `vm.loadavg`
    for the load, `vm_stat` (free + inactive + speculative pages) for available memory, `top -l 2`'s
    second sample (busy = 100 % - idle, over `cpu_s`) for busy cores, and one CPU group over every
    core: macOS has no L3 groups labd can pin to (`l3 0-N`).
  - launcher: launch.DarwinLauncher (no setsid or systemd: a Python fork + setsid detaches the
    wrapper; ps replaces /proc for liveness and stop state; `sysctl kern.bootsessionuuid` is the boot id).
    hosts.toml `caffeinate = true` runs the wrapper under `caffeinate -i`, so the laptop does not idle-
    sleep while a task runs (a closed lid on battery still sleeps it: the task's host then reads as
    down and the task waits, like vesper's).
  - pinning (`pins`): none. taskwrap.py skips affinity and SCHED_IDLE (neither exists there; idle
    is nice 19 alone) and says so in wrap.log; `lab hosts` notes NO_PIN.
  - liveness (`output_signature_script`): BSD find has no -printf; `stat -f '%z %m'` gives size and mtime.
  - cargo (`cargo_prelude`): the CommandLineTools clang on PATH has no sysroot, so cargo runs with
    SDKROOT from `xcrun`, CC/CXX = /usr/bin/cc, c++ and -isysroot flags; release debug info and
    incremental builds stay off to keep the target small.
"""

LINUX = "linux"
DARWIN = "darwin"
OSES = (LINUX, DARWIN)

NO_PIN = "no CPU pinning (macOS)"


def is_darwin(host):
    return getattr(host, "os", LINUX) == DARWIN


def pins(host):
    """Does labd pin this host's tasks to CPU groups (taskwrap affinity, run-study slots)?"""
    return not is_darwin(host)


def probe_script(host, cpu_s, toolchain_lines):
    """The remote probe: `word value` lines that daemon.parse_probe reads."""
    if is_darwin(host):
        return ('echo "home $HOME"; echo "os darwin"; labd_n=$(sysctl -n hw.logicalcpu); echo "nproc $labd_n"; '
                'echo "load $(sysctl -n vm.loadavg | awk \'{print $2}\')"; '
                'echo "mem $(vm_stat | awk \'/page size of/ {p=$8} /^Pages free/ {f=$3} '
                '/^Pages inactive/ {i=$3} /^Pages speculative/ {s=$3} END {printf "%d", (f+i+s)*p/1024}\')"; '
                f'labd_idle=$(top -l 2 -n 0 -s {cpu_s} | awk \'/^CPU usage/ {{v=$7}} END {{sub("%", "", v); print v}}\'); '
                # cores busy = (100 - idle %) * n / 100, written as `busy TICKS CLK SECS` (TICKS/CLK/SECS cores)
                'echo "busy $(awk -v i="$labd_idle" -v n="$labd_n" \'BEGIN {printf "%.2f", (100 - i) * n}\') 100 1"; '
                + toolchain_lines +
                'echo "l3 0-$((labd_n - 1))"\n')
    # Busy CPU over cpu_s (user nice system irq softirq steal, as `external_cpu`): loadavg
    # also counts threads asleep in the kernel, so a device poller read as 2.5 busy threads and
    # held every 12-thread task off an idle eidolon for hours (openrgb, 2026-10-23).
    busy = "awk '/^cpu /{print $2+$3+$4+$7+$8+$9}' /proc/stat"
    return ('echo "home $HOME"; echo "nproc $(nproc)"; '
            'echo "load $(cut -d" " -f1 /proc/loadavg)"; '
            'echo "mem $(awk \'/MemAvailable/ {print $2}\' /proc/meminfo)"; '
            f'a=$({busy}); sleep {cpu_s}; b=$({busy}); '
            f'echo "busy $((b - a)) $(getconf CLK_TCK) {cpu_s}"; '
            + toolchain_lines +
            'for f in /sys/devices/system/cpu/cpu*/cache/index3/shared_cpu_list; do echo "l3 $(cat $f)"; done | sort -u\n')


# Bash 3.2 safe (macOS /bin/bash). The SDK path comes from xcrun at run time, so an Xcode or
# CommandLineTools update needs nothing here.
DARWIN_CARGO = ('SDKROOT=$(xcrun --show-sdk-path); export SDKROOT CC=/usr/bin/cc CXX=/usr/bin/c++ '
                'CFLAGS="-isysroot $SDKROOT" CXXFLAGS="-isysroot $SDKROOT" '
                'CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_INCREMENTAL=0; ')


def cargo_prelude(host):
    """Shell exports a cargo command needs on this host before labd's toolchain runs it ("" on Linux)."""
    return DARWIN_CARGO if is_darwin(host) else ""


def output_signature_script(host, path):
    """Prints `files bytes newest-mtime` of the files under `path` (a remote task's liveness signature)."""
    import shlex
    listing = (f"find {shlex.quote(path)} -type f -exec stat -f '%z %m' {{}} + 2>/dev/null" if is_darwin(host)
               else f"find {shlex.quote(path)} -type f -printf '%s %T@\\n' 2>/dev/null")
    return listing + " | awk '{n++; s+=$1; if ($2>m) m=$2} END {print n+0, s+0, m+0}'\n"
