#!/usr/bin/env bash
# Tests board.sh with a pretend `gh`, so it never touches the real board.
set -uo pipefail
script=$(cd "$(dirname "$0")" && pwd)/board.sh

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/bin"
export PATH="$tmp/bin:$PATH" FAKE_LOG=$tmp/log

cat >"$tmp/bin/gh" <<'GH'
#!/usr/bin/env bash
# Answers only the REST calls that board.sh needs, and records the ones that write.
set -euo pipefail
refuse() { echo "pretend gh: refused: $*" >&2; exit 1; }
[ "$1" = api ] || refuse "gh $1 may use GraphQL"
shift
method=GET path='' filter=. pages=1 fields=''
while [ $# -gt 0 ]; do
  case $1 in
    -X) method=$2; shift ;;
    --jq) filter=$2; shift ;;
    -f | -F) fields="$fields $2"; shift ;;
    --input) fields=" $(jq -c .)"; shift ;;
    --paginate) pages=2 ;;
    -*) refuse "unknown option $1" ;;
    *) path=$1 ;;
  esac
  shift
done
board=users/finnmaguire1998/projectsV2/4
[ "$method" = GET ] || echo "$method $path$fields" >>"$FAKE_LOG"
case "$method $path" in
  "GET $board/fields")
    jq -r "$filter" <<<'[{"id": 1, "name": "Title"}, {"id": 7, "name": "Status", "options": [
      {"id": "aa", "name": {"raw": "Backlog"}}, {"id": "bb", "name": {"raw": "In progress"}}]}]' ;;
  "GET $board/items?per_page=100")
    # The board fills two pages, and issue 12 is on the second. It also holds
    # issues of another repository, whose numbers can be the same.
    base=https://api.github.com/repos/finnmaguire1998
    jq -r "$filter" <<<"[{\"id\": 501, \"content\": {\"number\": 1, \"repository_url\": \"$base/echea\"}}, {\"id\": 502, \"content\": null},
      {\"id\": 503, \"content\": {\"number\": 12, \"repository_url\": \"$base/other\"}},
      {\"id\": 504, \"content\": {\"number\": 34, \"repository_url\": \"$base/other\"}}]"
    [ $pages -eq 1 ] || jq -r "$filter" <<<"[{\"id\": 512, \"content\": {\"number\": 12, \"repository_url\": \"$base/echea\"}}]" ;;
  "GET repos/finnmaguire1998/echea/issues/34") jq -r "$filter" <<<'{"id": 9034, "number": 34}' ;;
  "POST $board/items") jq -r "$filter" <<<'{"id": 534}' ;;
  "PATCH $board/items/"*) jq -r "$filter" <<<'{"id": 1}' ;;
  *) refuse "$method $path" ;;
esac
GH
chmod +x "$tmp/bin/gh"

failures=0
# Checks the exit status, the whole message, and every call that changed the board.
expect() { # <description> <status> <message> <writes> <arguments for board.sh...>
  local name=$1 want="$2|$3|$4" got status
  shift 4
  : >"$FAKE_LOG"
  "$script" "$@" >"$tmp/out" 2>&1
  status=$?
  got="$status|$(cat "$tmp/out")|$(cat "$FAKE_LOG")"
  if [ "$got" = "$want" ]; then
    echo "ok: $name"
  else
    printf 'FAILED: %s\n  expected: %s\n  got: %s\n' "$name" "$want" "$got"
    failures=$((failures + 1))
  fi
}

items=users/finnmaguire1998/projectsV2/4/items
usage=$(sed -n '2,3p' "$script")
expect "moves an issue" 0 "Issue 12 is now in In progress." \
  "PATCH $items/512 {\"fields\":[{\"id\":7,\"value\":\"bb\"}]}" 12 "In progress"
expect "adds an issue that is missing, then moves it" 0 "Issue 34 is now in Backlog." \
  "POST $items type=Issue id=9034
PATCH $items/534 {\"fields\":[{\"id\":7,\"value\":\"aa\"}]}" 34 Backlog
expect "refuses a column that does not exist" 1 \
  "No column called 'Doing'. Choose from: Backlog, In progress" "" 34 Doing
expect "refuses an issue that does not exist" 1 \
  "pretend gh: refused: GET repos/finnmaguire1998/echea/issues/99" "" 99 Backlog
expect "refuses something that is not a number" 2 "$usage" "" 12x Backlog

exit $((failures > 0))
