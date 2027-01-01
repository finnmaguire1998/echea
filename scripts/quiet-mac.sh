#!/usr/bin/env bash
# Reserves the Mac for measurements, so that Claude sessions in other worktrees do not build.
# Usage: scripts/quiet-mac.sh start <minutes> <reason> | stop | status
# It ends by itself after the minutes given, at most 60. Start again to extend it.
# .claude/hooks/quiet-mac.sh enforces it.
set -euo pipefail

usage() { sed -n '2,4p' "$0" | sed 's/^# //' >&2; exit 2; }

# Every worktree shares this folder.
file=$(git rev-parse --path-format=absolute --git-common-dir)/fq-quiet-mac
here=$(git rev-parse --show-toplevel)

# Reads the reservation, and succeeds only if there is one that has not expired.
reserved() {
  { read -r until && read -r owner && read -r reason; } 2>/dev/null <"$file" || return 1
  case $until in '' | *[!0-9]*) return 1 ;; esac
  left=$(((until - $(date +%s) + 59) / 60))
  [ "$left" -gt 0 ]
}
describe() { echo "The Mac is reserved by $owner for '$reason', for up to $left more min."; }

case ${1:-} in
  start)
    minutes=${2:-}
    new_reason=${*:3}
    case $minutes in '' | *[!0-9]*) usage ;; esac
    [ -n "$new_reason" ] || usage
    minutes=$((10#$minutes)) # so that 010 means ten
    if [ "$minutes" -lt 1 ] || [ "$minutes" -gt 60 ]; then usage; fi
    # Only one session at a time can hold this lock, so two cannot both reserve.
    # The system releases it when this script ends, even if it is killed, so the
    # file itself stays. It is not called `.lock`, because older copies of this
    # script refuse to start while a file of that name exists.
    exec 9>>"$file.flock"
    if ! perl -MFcntl=:flock -e 'open(my $f, ">&=", 9) or die "$!\n"; exit(flock($f, LOCK_EX | LOCK_NB) ? 0 : 1)'; then
      echo "Another session is reserving the Mac. Try again in a moment." >&2
      exit 1
    fi
    extending=false
    finished=false
    # If this is interrupted, no reservation is left behind.
    trap '$finished || $extending || rm -f "$file"' EXIT
    if reserved; then
      extending=true
      if [ "$owner" != "$here" ]; then describe >&2; exit 1; fi
    fi
    printf '%s\n%s\n%s\n' "$(($(date +%s) + minutes * 60))" "$here" "${new_reason//$'\n'/ }" >"$file.new"
    mv -f "$file.new" "$file"
    # Look for builds only after reserving, so that none can start in between.
    # When extending, they are the measurement itself.
    # The search gives up its copy of the lock, so that it cannot outlive this script.
    if ! $extending; then
      busy=$(exec 9>&-; pgrep -lf '(^|/)(cargo|rustc|clippy-driver)( |$)|bash ([^ ]*/)?scripts/check\.sh' || true)
      if [ -n "$busy" ]; then
        echo "Not reserved, because these are still running:" >&2
        cut -c1-150 <<<"$busy" >&2
        exit 1
      fi
    fi
    reserved
    finished=true
    describe
    ;;
  stop)
    if reserved && [ "$owner" != "$here" ]; then describe >&2; exit 1; fi
    rm -f "$file"
    echo "The Mac is free."
    ;;
  status)
    if reserved; then describe; else echo "The Mac is not reserved."; fi
    ;;
  *) usage ;;
esac
