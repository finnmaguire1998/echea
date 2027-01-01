# Contributing

Echea is a free, open source music studio. This page says how tickets, pull requests and commits are written, so that someone new to the project can understand and act on them.

Security faults are never written here in public. Report them as [SECURITY.md](SECURITY.md) explains.

## Writing

The same rules cover tickets, pull requests, commit messages and comments.

**Always**

- Write in plain British English, and explain audio terms the first time.
- Describe one piece of work that fits one pull request.
- Give checks that someone else can run, with exact limits where there are any.
- Record a decision as a fact with its reason, such as "Decided: pads swap places, because moving would overwrite one".
- Publish only complete tickets, not outlines or half-formed ideas.

**Never**

- Link to Claude chats, pages or sessions, or add a `Claude-Session` line to a commit.
- Refer to a private repository, its ticket numbers or its files.
- Quote people or mention private messages.
- Include file paths from anyone's computer, the names of people's own devices (a model such as "MacBook Air" is fine), email addresses or keys.
- Copy text, pictures or sounds from other products.
- Name other products. Describe the behaviour instead.
- Describe a security fault.

Anyone can see earlier versions of edited text, so get it right before you post.

## Tickets

There are two forms, a task and a bug report. The "New issue" page offers both.

| Section | What goes in it | Task | Bug |
|---|---|---|---|
| Title | What will be different, in plain words | Yes | Yes |
| Summary | Two or three sentences a newcomer can follow | Yes | Yes |
| Why it matters | What it does for someone making music | Yes | Yes |
| Current behaviour | What happens today | Yes | Yes |
| Steps to reproduce | Numbered steps, and how often it happens | No | Yes |
| Expected behaviour | What people will see and hear, including errors | Yes | Yes |
| Scope | What is included and what is left out | Yes | No |
| Where to look | Files and types in the code | Yes | If known |
| Acceptance criteria | A checklist that a reviewer can tick, with lines that start `- [ ]` | Yes | Yes |
| How to test | Commands, and anything to try by hand | Yes | Yes |
| App version, macOS version, Mac model | What you used | No | Yes |
| Decisions and dependencies | Choices made, and tickets that must come first | Optional | Optional |

Search for an existing ticket before you write one.

A ticket written without the forms, for example by a program, uses the same section names as headings, such as `### Summary`.

### Labels

Every ticket that a maintainer or their tools create has one size label: `size: S` (a small change in one place), `size: M` (a normal feature or fix) or `size: L` (touches both sound and screen; consider splitting it). Add a topic label if one fits, and `bug` for something broken.

| Label | When it applies |
|---|---|
| `needs-triage` | The ticket is new and a maintainer has not yet read it. The forms add it, and the maintainer removes it. |
| `needs-format` | The ticket does not follow this page. A check adds it, and removes it once the ticket passes. Nobody starts work on it until then. |
| `blocked` | The ticket waits on another one, which it names. |
| `duplicate` | Another ticket covers the same thing. The ticket is closed with a link to that one. |
| `won't do` | The work will not be done. The ticket is closed with the reason. |

A ticket is closed when a pull request that meets all its acceptance criteria merges, or when it is labelled `duplicate` or `won't do`.

## Pull requests and commits

1. Each pull request links its ticket, does one thing, and says what changed and how it was tested, with screenshots where something looks different.
2. Each commit has a plain title saying what changed.
3. Formatting, tests and a scan for passwords and keys pass before anything merges. Formatting and tests run once the app's code is in this repository.
4. A new outside library needs a stated reason and a licence that works with GPL-3.0.
5. Each sound and image has its source and licence recorded.
6. Security faults are reported privately, never in a public ticket.

Changes reach `main` only through a pull request, and are squashed into one commit.

## Licence and sign-off

Code is accepted under GPL-3.0-or-later. Sounds and presets are accepted under CC0, and must be your own work. Do not copy code, artwork, presets or sounds from other products.

Add a `Signed-off-by` line to every commit with `git commit -s`. This certifies the [Developer Certificate of Origin](https://developercertificate.org/).

## The checks

[`scripts/check-text.sh`](scripts/check-text.sh) holds the rules that a program can check: missing or empty sections, and text such as Claude links, computer paths, email addresses, keys and product names. It cannot find everything, such as copied text or a quotation it does not recognise, so read your text yourself as well.

It runs in three places:

| Where | What happens to text that fails |
|---|---|
| Before an AI agent posts, through the [hook](.claude/hooks/check-post.py) | It is not posted. |
| On every ticket, on GitHub | It is labelled `needs-format`, with a comment saying why. |
| On every pull request, on GitHub | The check fails. It looks at the description, each commit message and the changes (for keys). |

To try it on a draft, or to test the checks after changing them:

```bash
scripts/check-text.sh ticket --title "Your title" < draft.md
scripts/check-text.test.sh
.claude/hooks/test.sh
```
