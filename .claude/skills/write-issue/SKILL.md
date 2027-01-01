---
name: write-issue
description: Use when an idea, bug, review finding or leftover should become an Echea GitHub issue, or when asked to make, file, draft or split an issue.
argument-hint: <idea or finding>
---

# Write an issue: $ARGUMENTS

A Ready issue is an approved design, and an agent may start building it straight away. So the project owner approves the text of every issue before it exists on GitHub.

"Make an issue for that" asks for a draft. It does not approve one, because the project owner has not seen the choices you made in it.

1. **Check that it is worth doing now.** Read "Priorities" in `CLAUDE.md`. If it falls under "Not now", or does not help someone make music in the app, tell the project owner and stop.
2. **Look for it first.** Search open and closed issues, and check whether the app already does it. If it already works, or an open issue already lists it, even as a small point, tell the project owner and stop. If an issue covers only something related, carry on and draft.
3. **Read the code it touches.** Ask the project owner only what the project cannot answer.
4. **Draft it** in a scratch file, with the headings that "Tickets" in `CONTRIBUTING.md` lists for a task or a bug, each written as `### Summary`. Everything in it is public, so follow "Writing" there. Someone must be able to finish it using only the issue. Check that every path and command exists, and whether other open issues or pull requests change the same files. If it needs more than one pull request, draft several issues. Check the draft with `scripts/check-text.sh ticket --title "..." < draft.md`.
5. **Show the project owner the draft, then stop.** Send:
   - what will change, in a sentence or two
   - each choice you made that they did not ask for
   - which open issues come closest, and how this differs
   - the full draft
   - one question: shall I create it?
6. **After the project owner says yes,** create it with the approved text, its labels, which "Labels" in `CONTRIBUTING.md` lists. One `size:` label is required. If anything changes after the yes, show it to them again.
7. **Record what blocks it** on GitHub, then put it on the board:
   ```bash
   # once for each blocker, if any
   id=$(gh api repos/{owner}/{repo}/issues/<blocker> --jq .id)
   gh api -X POST repos/{owner}/{repo}/issues/<n>/dependencies/blocked_by -F issue_id="$id"
   scripts/board.sh <n> Ready    # or Backlog, if anything open blocks it
   ```
   If GitHub's limit stops this, say that the issue is not on the board yet.
8. **Tell the project owner** the issue number and its column. Do not start the work unless asked.

If the project owner cannot answer now, leave the draft in the scratch file and say where it is. Do not create the issue in Backlog instead.
