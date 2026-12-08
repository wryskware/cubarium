#!/usr/bin/env bash
# Install the packages in scripts/host/lab-packages.txt on the lab machines, only those missing.
#
#   scripts/host/provision-hosts.sh            # check every machine, then install what is missing (asks for
#                                              # each machine's sudo password once; run it yourself: Wrysk)
#   scripts/host/provision-hosts.sh --check    # list what is missing; installs nothing, needs no password
#   scripts/host/provision-hosts.sh vesper     # only the named machines (".local" is added)
#
# Agents run --check and, if anything is missing, ask Wrysk to run the script without it.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
list="$here/lab-packages.txt"
check_only=0
hosts=()
for a in "$@"; do
  case "$a" in
    --check) check_only=1 ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    *) hosts+=("${a%.local}.local") ;;
  esac
done
[ ${#hosts[@]} -eq 0 ] && hosts=(vesper.local wardian.local eidolon.local)

mapfile -t pkgs < <(grep -vE '^\s*(#|$)' "$list" | awk '{print $1}')
status=0
for h in "${hosts[@]}"; do
  # pacman -T prints the names that are not installed; the remote login shell may be fish, so keep it one line.
  if ! missing=$(ssh -o ConnectTimeout=8 -o BatchMode=yes "$h" "pacman -T ${pkgs[*]}; true" 2>/dev/null); then
    echo "$h: unreachable, skipped"; status=1; continue
  fi
  missing=$(echo $missing)
  if [ -z "$missing" ]; then echo "$h: all present"; continue; fi
  echo "$h: missing $missing"
  if [ $check_only -eq 1 ]; then status=1; continue; fi
  echo "$h: installing (sudo asks for $h's password)"
  ssh -t "$h" "sudo pacman -S --needed --noconfirm $missing" || { echo "$h: install failed"; status=1; }
done
exit $status
