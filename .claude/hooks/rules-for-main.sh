# Shared by the merge hooks. Source it; do not run it.
#
# Prints `yes` if GitHub's rules for main require the app's check, and `no` if
# they do not. Only the project owner can change those rules, so they say which
# way of merging applies ("Merging" in CLAUDE.md). Fails if GitHub does not answer.
app_required() {
  local rules
  rules=$(gh api "repos/{owner}/{repo}/rules/branches/main") || return 1
  jq -er 'if type != "array" then error("not a list of rules") else
    if any(.[] | select(.type == "required_status_checks")
      | .parameters.required_status_checks[]; .context == "App") then "yes" else "no" end end' <<<"$rules"
}
