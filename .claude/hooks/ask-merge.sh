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
      --method) method=${2:-}; shift ;;
      --method=*) method=${1#*=} ;;
      --field | --raw-field) sends=1; [[ ${2:-} == *=@* ]] && file=1; shift ;;
      --field=* | --raw-field=*) sends=1; [[ $1 == *=*=@* ]] && file=1 ;;
      --input) sends=1; file=1; shift ;;
      --input=*) sends=1; file=1 ;;
      --header | --jq | --template | --hostname | --cache | --preview) shift ;;
      --*) ;;
      # Short options may be written together, with a value joined on, as in `-iXPUT`.
      -f | -F) sends=1; [[ ${2:-} == *=@* ]] && file=1; shift ;;
      -[fF]?*) sends=1; [[ $1 == *=@* ]] && file=1 ;;
      -H | -q | -t | -p) shift ;;
      -[Hqtp]?*) ;;
      -*X*) method=${1#*X}; method=${method#=}; if [ -z "$method" ]; then method=${2:-}; shift; fi ;;
      -*) ;;
      *) if [ -z "$endpoint" ]; then endpoint=$1; fi ;;
    esac
    [ $# -eq 0 ] || shift
  done
  [ -n "$method" ] || method=${sends:+POST}
  method=$(tr '[:lower:]' '[:upper:]' <<<"${method:-GET}")
  if [ "$method" = GET ]; then return 1; fi
  endpoint=${endpoint%%\?*}
  endpoint=${endpoint%/}
  case $endpoint in
    *graphql*)
      # A query kept in a file can't be read here.
      [ -n "$file" ] && return 0
      for word in "${all[@]}"; do
        [[ $word =~ $mutations ]] && return 0
      done
      return 1 ;;
    */pulls/*/merge | */merges | */auto_merge | */git/refs/heads/main) return 0 ;;
    # An address that is only known when the command runs.
    $'\x01'*) return 0 ;;
    *) return 1 ;;
  esac
}
mutations='mergePullRequest|enablePullRequestAutoMerge|enqueuePullRequest|mergeBranch|updateRef'
merging="/pulls/[^/]*/merge|/merges($|\\?)|auto_merge|$mutations"

# Succeeds for arguments of `curl` that may merge something.
curl_merges() {
  local word writes='' unknown=''
  for word in "$@"; do
    [[ $word =~ /pulls/[^/]*/merge|/merges($|\?)|auto_merge|$mutations ]] && return 0
    [[ $word =~ ^(-[a-zA-Z]*X|--request=)?(PUT|PATCH|POST)$ ]] && writes=1
    [[ $word == *$'\x01'* ]] && unknown=1
  done
  [ -n "$writes" ] && [ -n "$unknown" ]
}

command=$(jq -r '.tool_input.command // empty' <<<"$input")
# commands.pl leaves out heredocs, which hold commands when a shell reads them.
if grep -Eq '(^|[;&|({[:space:]/])(ba|z|da)?sh([[:space:]]+-[A-Za-z]+)*[[:space:]]*<<' <<<"$command" \
  && grep -Eq "pr[[:space:]]+merge|/merge|$mutations" <<<"$command"; then
  ask
fi

commands=$(perl "$hooks/commands.pl" "$(jq -r '.cwd' <<<"$input")" <<<"$command")
while IFS=$'\t' read -r -a words; do
  if [ ${#words[@]} -lt 2 ]; then continue; fi
  all=("${words[@]:1}")
  case ${all[0]} in
    gh) if gh_merges "${all[@]:1}"; then ask; fi ;;
    # These run a command given among their arguments.
    xargs | find | parallel)
      for i in "${!all[@]}"; do
        if [ "${all[$i]##*/}" = gh ] && gh_merges "${all[@]:$((i + 1))}"; then ask; fi
      done ;;
    curl) if curl_merges "${all[@]:1}"; then ask; fi ;;
    # A command named only when it runs, such as `$(which gh)`.
    *$'\x01'*) if gh_merges "${all[@]:1}"; then ask; fi ;;
  esac
done <<<"$commands"
