#!/usr/bin/env bash
# Claude hook: refuses to merge a pull request unless scripts/check.sh and an
# independent review have passed on its latest commit, on top of the latest main.
# A run of the checks on GitHub does not count here yet.
# It sees only shell commands, not merges made through other tools.
# Reads the tool call as JSON.
set -euo pipefail
hooks=$(cd "$(dirname "$0")" && pwd)

input=$(cat)
if ! grep -q 'gh' <<<"$input" || ! grep -q 'merge' <<<"$input"; then exit 0; fi

# From here on, any unexpected failure must refuse the command. Claude Code
# ignores every exit status except 2.
trap 'status=$?; if [ $status -ne 0 ]; then [ $status -eq 2 ] || echo "The merge check itself failed, so this was refused." >&2; exit 2; fi' EXIT

audio='^crates/fq-(engine|platform|dsp|devices)/'
reasons=()
merges=0
refuse() { reasons+=("$1"); }

# The latest verdict of one kind on a commit: true, false, or null for none.
# Only comments by people who can write to the repository count. The verdict must
# start a line and name the commit on that line, because a comment may mention others.
verdict() { # <comments> <commit> <passing text> <failing text>
  jq -s --arg sha "$2" --arg yes "$3" --arg no "$4" '
    def says($text): test("(^|\n)[*#` ]*" + $text + "[^\n]*" + $sha; "i");
    [ add[]
      | select(.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))
      | .body | if says($no) then false elif says($yes) then true else empty end
    ] | last' <<<"$1"
}

check() { # <pull request number> <commit named in the command> <how to name it>
  local n=$1 pull sha base tree behind files names comments
  # REST only: sessions often use up GitHub's separate GraphQL allowance.
  if ! { pull=$(gh api "repos/{owner}/{repo}/pulls/$n") \
    && sha=$(jq -er '.head.sha' <<<"$pull") && base=$(jq -er '.base.ref' <<<"$pull") \
    && tree=$(gh api "repos/{owner}/{repo}/commits/$sha" | jq -er '.commit.tree.sha') \
    && behind=$(gh api "repos/{owner}/{repo}/compare/$base...$sha" | jq -er '.behind_by') \
    && files=$(gh api --paginate "repos/{owner}/{repo}/pulls/$n/files?per_page=100") \
    && names=$(jq -r '.[] | .filename, (.previous_filename // empty)' <<<"$files") \
    && comments=$(gh api --paginate "repos/{owner}/{repo}/issues/$n/comments?per_page=100"); }; then
    refuse "#$n: GitHub did not answer, so nothing could be checked."
    return
  fi

  # GitHub then refuses the merge if anything is pushed after this check.
  if [ "$2" != "$sha" ]; then
    refuse "#$n: name the commit being merged, by adding $3$sha."
  fi
  # scripts/check.sh lists the files it passed on here, for every worktree to read.
  if ! grep -qxF -- "$tree" "$(git rev-parse --git-common-dir)/fq-checked-trees" 2>/dev/null; then
    refuse "#$n: scripts/check.sh has not passed on this Mac for the latest commit, $sha. Run it in a worktree that has that commit checked out."
  fi
  if [ "$behind" != 0 ]; then
    refuse "#$n: the branch does not contain the latest $base. Merge it in, then run the checks and review again."
  fi
  if [ "$(verdict "$comments" "$sha" 'independent review: fit to merge' 'independent review: not yet')" != true ]; then
    refuse "#$n: the latest review comment must say 'Independent review: fit to merge' for $sha. The pr-reviewer agent does this review."
  fi
  if grep -Eq "$audio" <<<"$names" \
    && [ "$(verdict "$comments" "$sha" 'real-time review: no problems found' 'real-time review: problems found')" != true ]; then
    refuse "#$n: audio crates changed, so the latest real-time review comment must say 'Real-time review: no problems found' for $sha. The realtime-audio-reviewer agent does this review."
  fi
}

check_number() { # <text that should be a number> <commit> <how to name it>
  case $1 in
    '' | *[!0-9]*) refuse "Write out the pull request's number, so that its checks and review can be looked up." ;;
    *) check "$@" ;;
  esac
}

# Looks for a merge in one command that starts with `gh`.
look_at() { # <arguments of gh...>
  local number='' commit='' put=''
  if [ "${1:-} ${2:-}" = "pr merge" ]; then
    shift 2
    while [ $# -gt 0 ]; do
      case $1 in
        --match-head-commit) commit=${2:-}; shift ;;
        --match-head-commit=*) commit=${1#*=} ;;
        -b | --body | -F | --body-file | -t | --subject | -A | --author-email) shift ;;
        -h | --help | --disable-auto) return ;;
        -*) ;;
        *) if [ -z "$number" ]; then number=$1; fi ;;
      esac
      [ $# -eq 0 ] || shift
    done
    number=$(sed -E 's@^(#|https://github\.com/[^/]+/[^/]+/pull/)@@' <<<"$number")
    merges=$((merges + 1))
    check_number "$number" "$commit" '--match-head-commit '
  elif [ "${1:-}" = api ]; then
    while [ $# -gt 0 ]; do
      case $1 in
        -X | --method) put=${2:-} ;;
        -X* | --method=*) put=${1#-X}; put=${put#--method=} ;;
        */pulls/*/merge) number=${1%/merge}; number=${number##*/} ;;
        sha=*) commit=${1#sha=} ;;
      esac
      shift
    done
    if [ "$(tr '[:lower:]' '[:upper:]' <<<"$put")" != PUT ] || [ -z "$number" ]; then return; fi
    merges=$((merges + 1))
    check_number "$number" "$commit" '-f sha='
  fi
}

commands=$(jq -r '.tool_input.command // empty' <<<"$input" \
  | perl "$hooks/commands.pl" "$(jq -r '.cwd' <<<"$input")")
cd "$hooks"
while IFS=$'\t' read -r -a words; do
  if [ "${words[1]:-}" = gh ]; then look_at "${words[@]:2}"; fi
done <<<"$commands"

# After the first merge, the second branch would be behind main.
if [ $merges -gt 1 ]; then refuse "Merge one at a time, because each merge changes main for the next."; fi
if [ ${#reasons[@]} -gt 0 ]; then
  echo "Merge refused:" >&2
  printf -- '- %s\n' "${reasons[@]}" >&2
  exit 2
fi
