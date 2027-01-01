#!/usr/bin/env bash
# Claude hook: refuses builds while another worktree has reserved the Mac for
# measurements with scripts/quiet-mac.sh. Reads the tool call as JSON.
set -euo pipefail
hooks=$(cd "$(dirname "$0")" && pwd)

input=$(cat)
file=$(git -C "$hooks" rev-parse --path-format=absolute --git-common-dir)/fq-quiet-mac
if [ ! -e "$file" ]; then exit 0; fi
{ read -r until && read -r owner && read -r reason; } <"$file" || exit 0
case $until in '' | *[!0-9]*) exit 0 ;; esac
left=$(((until - $(date +%s) + 59) / 60))
if [ "$left" -le 0 ]; then exit 0; fi

# Succeeds for commands that keep the processor busy.
is_heavy() { # <name> <arguments...>
  case $1 in
    check.sh) return 0 ;;
    cargo) shift ;;
    *) return 1 ;;
  esac
  while [ $# -gt 0 ]; do
    case $1 in
      --config | --color | -Z | -C) shift ;;
      -* | +*) ;;
      build | b | test | t | run | r | check | c | clippy | bench | doc | d | rustc | miri | install | fix | llvm-cov | nextest) return 0 ;;
      *) return 1 ;;
    esac
    [ $# -eq 0 ] || shift
  done
  return 1
}

commands=$(jq -r '.tool_input.command // empty' <<<"$input" \
  | perl "$hooks/commands.pl" "$(jq -r '.cwd' <<<"$input")")
while IFS=$'\t' read -r -a words; do
  if [ ${#words[@]} -lt 2 ] || ! is_heavy "${words[@]:1}"; then continue; fi
  folder=${words[0]}
  if [ "$(git -C "$folder" rev-parse --show-toplevel 2>/dev/null)" = "$owner" ]; then continue; fi
  echo "Build refused: $owner has reserved the Mac for '$reason', for up to $left more min. Building elsewhere would spoil its measurements." >&2
  if [ "$folder" = '?' ]; then
    echo "The hook can't tell which folder this would run in. If you are the one measuring, go to your worktree first." >&2
  else
    echo "Do other work until then, or wait. 'scripts/quiet-mac.sh status' shows whether it has finished." >&2
  fi
  exit 2
done <<<"$commands"
