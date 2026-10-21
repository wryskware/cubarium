# Lab terminal

Run `lab` to open the live dashboard. `lab top` also works; `lab top --once`
prints a plain-text snapshot. Redirecting output automatically uses plain text.

Install the command from this checkout with `scripts/lab/lab install-cli`.
It creates `~/.local/bin/lab`, pointing to the current checkout, so edits take
effect the next time you launch it. It leaves existing commands alone and does
not restart or reconfigure the daemon. Use `--bin-dir DIR` for another directory
on your PATH.

The dashboard shows host allocations, selectable jobs, progress and ETA. Wide
terminals show jobs beside the inspector; narrower terminals stack the panes or
show the focused pane. Colors follow the terminal background; `NO_COLOR` disables
color.

| Key | Action |
| --- | --- |
| Up/Down or j/k | Select a job, or scroll the focused inspector |
| Tab or Enter | Switch between jobs and inspector |
| Page Up/Down, Home/End | Page or jump through the focused pane |
| f | Cycle active jobs, all jobs, finished jobs, failures |
| / | Search by name, ID, state, host or reason; Enter applies, Esc clears |
| 1 / 2 / 3 | Task details, log tails, job events |
| [ / ] | Select the previous or next task for log inspection |
| r | Refresh immediately |
| p | Pause or resume automatic refresh |
| c | Request cancellation of the selected job; y confirms |
| ? | Show keyboard help |
| q | Quit |

The inspector includes task commands, placement, resource requests, output paths,
stop rules and completion reasons. Logs and events are bounded local tails;
remote output appears when labd syncs it. Host load for remote machines is cached.
Threads and memory are labd allocations, not measured process usage. `~` marks
time-based estimates, and `?` means progress or ETA is unknown.

Browsing reads the database without writing it or contacting remote hosts.
Confirmed cancellation uses labd's existing control queue; it never edits job
state directly. Other CLI commands remain available through `lab --help`.

## Scheduling

Tasks blocked by outside CPU load (including L3 group room) hold no reservation, so smaller tasks can run.
Once a task would fit with labd's own work gone, it reserves capacity as usual to prevent starvation.
