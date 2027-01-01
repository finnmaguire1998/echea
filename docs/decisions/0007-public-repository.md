# 7. A public repository, with checks on GitHub

**Status:** accepted, January 2027

**Decision:** the code, current tickets and pull requests are public, in `finnmaguire1998/echea`. Earlier development history and tickets are kept privately. The code arrived here as a single commit. The project board stays private.

GitHub checks the text of tickets and pull requests, and runs `scripts/check.sh` on its own machines.

**Why:** anyone can read and build the app, and GitHub's standard machines cost nothing for public repositories. A public repository cannot hide some tickets and show others, so old ones could not come with the code.

**What follows:**

- Only collaborators can open pull requests, because we do not accept code from other people yet.
- AI agents act only on tickets and comments written by `finnmaguire1998`, and never run code from anyone else's fork.
- Once GitHub's rules for `main` require the `App` check, a change merges when that check and an independent review have passed. The project owner is asked only about a missing or wrong feature, a missed speed or sound limit, or a change to what protects the repository. Until then, nothing merges without the project owner's own yes, and a hook shows a permission prompt before an agent merges.
- GitHub enforces the required checks. It does not enforce the review or asking the owner, and the hooks that do work only in sessions opened in this repository.
- Workflows get only the permissions they need and no secrets, and use only actions from GitHub or the project owner, pinned to a full commit.
- The run of `scripts/check.sh` on GitHub is made required once it has passed five times.
