#!/usr/bin/env bash
# Claude hook: shows a permission prompt before any merge, because only the
# project owner's own yes allows one. It covers `gh pr merge`, `gh api`, `curl`
# and GitHub tools that merge. It catches mistakes, not a determined agent, and
# GitHub does not enforce it. Reads the tool call as JSON.
set -euo pipefail
hooks=$(cd "$(dirname "$0")" && pwd)

# Any unexpected failure must refuse the call. Claude Code ignores every exit
# status except 2.
trap 'status=$?; if [ $status -ne 0 ]; then echo "The hook that asks before a merge failed, so this was refused." >&2; exit 2; fi' EXIT

ask() {
  printf '%s\n' '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"ask","permissionDecisionReason":"This merges into the project. Allow it only if the project owner has said yes to merging this pull request."}}'
  exit 0
}

input=$(cat)
name=$(jq -r '.tool_name // "Bash"' <<<"$input")
if [ "$name" != Bash ]; then
  # Such as merge_pull_request or EnablePullRequestAutoMerge.
  action=$(tr '[:upper:]' '[:lower:]' <<<"${name##*__}")
  if [[ $action == *merge* && $action =~ pull|(^|_)pr(_|$) ]]; then ask; fi
  exit 0
fi

# Succeeds for arguments of `gh` that merge something.
gh_merges() {
  if [ "${1:-} ${2:-}" = "pr merge" ]; then
    case " $* " in *" --help "* | *" -h "* | *" --disable-auto "*) return 1 ;; esac
    return 0
  fi
  if [ "${1:-}" != api ]; then return 1; fi
  shift
  local method='' sends='' endpoint='' file='' word
  while [ $# -gt 0 ]; do
    case $1 in
      -X | --method) method=${2:-}; shift ;;
      -X* | --method=*) method=${1#-X}; method=${method#--method=} ;;
      -f | -F | --field | --raw-field) sends=1; [[ ${2:-} == *=@* ]] && file=1 ;;
      --input) sends=1; file=1; shift ;;
      -H | --header | -q | --jq | -t | --template) shift ;;
      -*) ;;
      *=*) ;;
      *) if [ -z "$endpoint" ]; then endpoint=$1; fi ;;
    esac
    [ $# -eq 0 ] || shift
  done
  [ -n "$method" ] || method=${sends:+POST}
  method=$(tr '[:lower:]' '[:upper:]' <<<"${method:-GET}")
  if [ "$method" = GET ]; then return 1; fi
  case $endpoint in
    *graphql*)
      # A query kept in a file can't be read here.
      [ -n "$file" ] && return 0
      for word in "${all[@]}"; do
        [[ $word =~ (mergePullRequest|enablePullRequestAutoMerge|enqueuePullRequest|mergeBranch|updateRef) ]] && return 0
      done
      return 1 ;;
    */pulls/*/merge | */merges | */auto_merge | */git/refs/heads/main) return 0 ;;
    # An address that is only known when the command runs.
    $'\x01'*) return 0 ;;
    *) return 1 ;;
  esac
}

commands=$(jq -r '.tool_input.command // empty' <<<"$input" \
  | perl "$hooks/commands.pl" "$(jq -r '.cwd' <<<"$input")")
while IFS=$'\t' read -r -a words; do
  if [ ${#words[@]} -lt 2 ]; then continue; fi
  all=("${words[@]:1}")
  case ${all[0]} in
    gh) if gh_merges "${all[@]:1}"; then ask; fi ;;
    xargs)
      for i in "${!all[@]}"; do
        if [ "${all[$i]##*/}" = gh ] && gh_merges "${all[@]:$((i + 1))}"; then ask; fi
      done ;;
    curl)
      for word in "${all[@]}"; do
        case $word in *api.github.com*/pulls/*/merge | *api.github.com*/merges | *api.github.com*/auto_merge) ask ;; esac
      done ;;
  esac
done <<<"$commands"
