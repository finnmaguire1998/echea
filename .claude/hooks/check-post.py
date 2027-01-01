#!/usr/bin/env python3
"""Claude hook: refuses to post a ticket, pull request or comment that breaks the
rules in CONTRIBUTING.md, before anyone can see it.

It runs scripts/check-text.sh, which holds the rules. It reads the tool call as
JSON. Exit status 2 refuses the call. It covers the usual `gh` commands and
GitHub tools, not every possible route.
"""

import json
import os
import re
import shlex
import subprocess
import sys

REPOSITORY = "finnmaguire1998/echea"
SEPARATORS = set(";&|()<>\n")


class Refused(Exception):
    pass


def check(kind, body, title=None, labels=(), need_size=False, draft=False, extra=()):
    root = os.environ.get("CLAUDE_PROJECT_DIR") or os.path.join(os.path.dirname(__file__), "..", "..")
    command = [os.path.join(root, "scripts", "check-text.sh"), kind]
    if title is not None:
        command += ["--title", title]
    for label in labels:
        command += ["--label", label]
    if need_size:
        command.append("--need-size")
    if draft:
        command.append("--draft")
    command += extra
    result = subprocess.run(command, input=unmask(body).encode(errors="replace"), capture_output=True)
    if result.returncode != 0:
        report = (result.stdout + result.stderr).decode(errors="replace").strip()
        raise Refused(f"This was not posted, because it breaks the rules in CONTRIBUTING.md:\n{report}")


# Stand-ins for `$` and a backtick inside single quotes, where the shell leaves them be.
MASKS = {"$": "\ue000", "`": "\ue001"}


def unmask(value):
    for real, mask in MASKS.items():
        value = value.replace(mask, real)
    return value


def known(value):
    """A value that the shell only works out when it runs cannot be checked."""
    if "$" in value or "`" in value:
        raise Refused(
            "This was not posted, because part of it is only known when the command runs. "
            "Write names and numbers out in full. Write the text to a file first, then give "
            "the file with --body-file or -F body=@file."
        )
    return unmask(value)


def read_file(folder, path):
    if path == "-":
        raise Refused("This was not posted, because its text comes from standard input. Use a file.")
    try:
        with open(os.path.join(folder, os.path.expanduser(known(path))), encoding="utf-8") as file:
            return file.read()
    except (OSError, UnicodeError):
        raise Refused(f"This was not posted, because the file {path} could not be read.") from None


def prepare(text):
    """Shell text without comments or heredocs, with single-quoted `$` masked."""

    # A heredoc holds text, unless it is given to a shell.
    def heredoc(match):
        before = match.string[match.string.rfind("\n", 0, match.start()) + 1 : match.start()]
        if re.search(r"\b(?:bash|sh|zsh)\b", before):
            return match.group(3) + "\n" + match.group(4)
        return match.group(3)

    text = re.sub(r"<<-?[ \t]*(['\"]?)(\w+)\1([^\n]*)\n(.*?)^\t*\2$", heredoc, text, flags=re.S | re.M)
    text = text.replace("\\\n", " ")
    text = re.sub(r"\d*>&\d", "", text)
    out, quote, index = [], "", 0
    while index < len(text):
        char = text[index]
        if quote == "'":
            quote = "" if char == "'" else quote
            out.append(MASKS.get(char, char))
        elif char == "\\" and index + 1 < len(text):
            following = text[index + 1]
            out.append(MASKS.get(following) or char + following)
            index += 1
        elif quote == '"':
            quote = "" if char == '"' else quote
            out.append(char)
        elif char == "#" and (index == 0 or text[index - 1] in " \t\n;&|("):
            while index + 1 < len(text) and text[index + 1] != "\n":
                index += 1
        else:
            quote = char if char in "'\"" else ""
            out.append(char)
        index += 1
    return "".join(out)


def commands(text):
    """The commands in prepared shell text, each as a list of words."""
    lexer = shlex.shlex(text, posix=True, punctuation_chars="".join(SEPARATORS))
    lexer.whitespace = " \t\r"
    lexer.whitespace_split = True
    lexer.commenters = ""
    words = []
    for word in lexer:
        if word and set(word) <= SEPARATORS:
            if words:
                yield words
            words = []
        else:
            words.append(word)
    if words:
        yield words


def options(words, names, flags=()):
    """The values of the options in `names`, which maps each spelling to one name."""
    found, rest = {}, []
    index = 0
    while index < len(words):
        word = words[index]
        name, equals, value = word.partition("=")
        if name not in names and len(word) > 2 and word[:2] in names and not word.startswith("--"):
            name, equals, value = word[:2], "=", word[2:]
        if name in names:
            if not equals:
                index += 1
                value = words[index] if index < len(words) else ""
            found.setdefault(names[name], []).append(value)
        elif word in flags:
            found[flags[word]] = [True]
        else:
            rest.append(word)
        index += 1
    return found, rest


def last(found, name):
    return found[name][-1] if name in found else None


def elsewhere(repo):
    """Whether a repository named in a command is surely not this one."""
    if repo is None or "$" in repo or "`" in repo:
        return False
    repo = re.sub(r"^(?:https?://|ssh://)?(?:git@)?(?:github\.com[/:])?", "", repo.lower())
    repo = re.sub(r"(?:\.git)?/*$", "", repo)
    return repo not in (REPOSITORY, "{owner}/{repo}", ":owner/:repo")


# The options that carry text, for each `gh` command that posts some.
TEXT = {"--title": "title", "-t": "title", "--body": "body", "-b": "body",
        "--body-file": "file", "-F": "file"}
LABEL = {"--label": "label", "-l": "label"}
CLOSING = {"--comment": "body", "-c": "body"}
POSTING = {
    ("issue", "create"): {**TEXT, **LABEL},
    ("issue", "new"): {**TEXT, **LABEL},
    ("issue", "edit"): TEXT,
    ("issue", "comment"): TEXT,
    ("issue", "close"): CLOSING,
    ("issue", "reopen"): CLOSING,
    ("pr", "create"): {**TEXT, **LABEL},
    ("pr", "new"): {**TEXT, **LABEL},
    ("pr", "edit"): TEXT,
    ("pr", "comment"): TEXT,
    ("pr", "close"): CLOSING,
    ("pr", "reopen"): CLOSING,
    ("pr", "review"): TEXT,
    ("pr", "merge"): {**TEXT, "--subject": "title"},
    ("release", "create"): {**TEXT, "--notes": "body", "-n": "body", "--notes-file": "file"},
    ("release", "edit"): {**TEXT, "--notes": "body", "-n": "body", "--notes-file": "file"},
}


def split_joined(arguments, names):
    """`-sb` is `-s` and `-b`. Text may follow the letter of an option that takes it."""
    words = []
    for word in arguments:
        if re.match(r"^-[A-Za-z]{2}", word):
            for index, letter in enumerate(word[1:], start=1):
                if f"-{letter}" in names:
                    words += [f"-{letter}"] + ([word[index + 1 :]] if word[index + 1 :] else [])
                    break
                if not letter.isalpha():
                    break
        else:
            words.append(word)
    return words


def porcelain(folder, noun, verb, arguments):
    """`gh issue ...`, `gh pr ...` and `gh release ...`."""
    flags = {"--draft": "draft"}
    if noun == "pr" and verb in ("create", "new"):
        flags["-d"] = "draft"
    names = POSTING[noun, verb]
    found, _ = options(split_joined(arguments, names), names, flags)
    body = last(found, "body")
    if body is not None:
        body = known(body)
    if "file" in found:
        body = read_file(folder, last(found, "file"))
    title = last(found, "title")
    if title is not None:
        title = known(title)
    labels = [known(name) for value in found.get("label", []) for name in value.split(",")]

    kind = "ticket" if noun == "issue" else "pr"
    if noun != "release" and verb in ("create", "new"):
        if title is None or body is None:
            raise Refused("This was not posted. Give both --title and --body-file, so that they can be checked.")
        check(kind, body, title, labels, need_size=kind == "ticket", draft="draft" in found)
    elif noun != "release" and verb == "edit":
        if body is not None:
            # An edit may not give the title, which decides whether a ticket is needed.
            check(kind, body, title, labels, draft=True, extra=["--no-link"] if kind == "pr" and title is None else [])
        elif title is not None:
            check("pr-title" if kind == "pr" else "comment", "" if kind == "pr" else title,
                  title if kind == "pr" else None)
    elif verb == "merge":
        # The squash message keeps the contributors' sign-off lines.
        if title or body:
            check("commit", f"{title or 'Merge the pull request'}\n\n{body or ''}", extra=["--merge"])
    else:
        if verb == "comment" and body is None:
            raise Refused("This was not posted. Give the comment with --body or --body-file.")
        for value in (title, body):
            if value:
                check("comment", value)


# Fields of the REST API that hold text people will read.
FIELDS = ("title", "body", "commit_title", "commit_message", "description", "message")


def api(folder, arguments):
    """`gh api ...`."""
    names = {"-f": "raw", "--raw-field": "raw", "-F": "field", "--field": "field",
             "-X": "method", "--method": "method", "--input": "input",
             "--jq": "other", "-q": "other", "-H": "other", "--header": "other",
             "-t": "other", "--template": "other", "--hostname": "other", "--cache": "other",
             "-p": "other", "--preview": "other"}
    found, rest = options(arguments, names)
    endpoint = next((word for word in rest if not word.startswith("-")), "")
    endpoint = re.sub(r"^https://api\.github\.com", "", endpoint, flags=re.I)
    endpoint = endpoint.split("?")[0].strip("/")
    sends = "raw" in found or "field" in found or "input" in found
    method = (last(found, "method") or ("POST" if sends else "GET")).upper()
    if method not in ("POST", "PATCH", "PUT"):
        return
    if endpoint.lower() == "graphql":
        pairs = found.get("raw", []) + found.get("field", [])
        text = " ".join(pairs)
        for pair in found.get("field", []):
            value = pair.partition("=")[2]
            if value.startswith("@"):
                text += " " + read_file(folder, value[1:])
        writes = r"(?:create|update|add|submit|close|reopen|merge|enable|dismiss)\w*(?:Issue|PullRequest|Comment|Review|Discussion)"
        if "input" in found or ("mutation" in text and re.search(writes, text)):
            raise Refused("This was not posted. Use the REST API, whose text can be checked.")
        return

    parts = endpoint.split("/")
    if len(parts) < 3 or parts[0].lower() != "repos":
        if "$" in endpoint or "`" in endpoint:
            known(endpoint)
        return
    # `repos/$REPO/issues` has the owner and the name in one word.
    if "$" in parts[1]:
        known(endpoint)
    if elsewhere(f"{parts[1]}/{parts[2]}"):
        return
    rest_of_path = "/".join(parts[3:])
    known(rest_of_path)
    rest_of_path = rest_of_path.lower()
    if re.search(r"(^|/)labels(/|$)", rest_of_path):
        return

    values = {}
    if "input" in found:
        try:
            values = json.loads(read_file(folder, last(found, "input")))
            assert isinstance(values, dict)
        except (ValueError, AssertionError):
            raise Refused("This was not posted, because the --input file is not readable JSON.") from None
    labels = list(values.get("labels", []))
    for source in ("raw", "field"):
        for pair in found.get(source, []):
            key, _, value = pair.partition("=")
            if source == "field" and value.startswith("@"):
                value = read_file(folder, value[1:])
            elif key in FIELDS or key in ("labels[]", "draft") or key.startswith("comments"):
                value = known(value)
            if key == "labels[]":
                labels.append(value)
            else:
                values[key] = value
    title, body = values.get("title"), values.get("body")
    draft = str(values.get("draft", "")).lower() == "true"

    if re.fullmatch(r"pulls/\d+/merge", rest_of_path):
        title, body = values.get("commit_title"), values.get("commit_message")
        if title or body:
            check("commit", f"{title or 'Merge the pull request'}\n\n{body or ''}", extra=["--merge"])
        return

    match = re.fullmatch(r"(issues|pulls)(/\d+)?", rest_of_path)
    if match:
        kind = "ticket" if match[1] == "issues" else "pr"
        if match[2] is None and method == "POST":
            check(kind, body or "", title or "", labels, need_size=kind == "ticket", draft=draft)
        elif body is not None:
            check(kind, body, title, labels, draft=True, extra=["--no-link"] if kind == "pr" and title is None else [])
        elif title is not None:
            check("pr-title" if kind == "pr" else "comment", "" if kind == "pr" else title,
                  title if kind == "pr" else None)
        return
    for key, value in values.items():
        if (key in FIELDS or key.startswith("comments")) and value:
            check("comment", value if isinstance(value, str) else json.dumps(value))


# Commands that may run before a file is posted, because they change no file.
HARMLESS = re.compile(r"^(?:git (?:push|fetch|status|log|add|commit)\b|ls\b|true\b|pwd\b|(?:tail|head)(?: -n)?(?: -?\d+)?$)")


def shell(folder, text, depth=0):
    if not re.search(r"\bgh\b", text) or depth > 4:
        return
    try:
        found = list(commands(prepare(text)))
    except ValueError:
        raise Refused("This was refused, because the command could not be read. Make it simpler.") from None
    changed = False  # whether an earlier command could have changed a file
    for words in found:
        while words and re.match(r"^[A-Za-z_]\w*=", words[0]) and "$(" not in words[0]:
            words = words[1:]
        if not words:
            continue
        name = os.path.basename(words[0])
        if name == "cd" and len(words) > 1:
            folder = os.path.join(folder, os.path.expanduser(words[1]))
            continue
        # Commands held inside a word: "$(...)", backticks, `eval` and `bash -c`.
        for word in words:
            inner = re.search(r"\$\((.*)\)|`(.*)`", word, flags=re.S)
            if inner:
                shell(folder, unmask(inner[1] or inner[2] or ""), depth + 1)
        if name == "eval":
            shell(folder, unmask(" ".join(words[1:])), depth + 1)
        if name in ("bash", "sh", "zsh"):
            for index, word in enumerate(words[1:-1], start=1):
                if re.match(r"^-\w*c$", word):
                    shell(folder, unmask(words[index + 1]), depth + 1)
        # `gh` may follow another command, such as `timeout 60` or `xargs`.
        start = next((i for i, word in enumerate(words) if os.path.basename(word) == "gh"), None)
        if start is not None:
            run_gh(folder, words[start + 1 :], changed)
        if not HARMLESS.match(" ".join(words)):
            changed = True


def run_gh(folder, arguments, changed):
    if "--help" in arguments or "-h" in arguments[:3]:
        return
    if arguments[:1] == ["api"]:
        group, rest, repo = "api", arguments[1:], None
    else:
        # `-R` may come before or after the command's name.
        found, rest = options(arguments, {"--repo": "repo", "-R": "repo"})
        repo = last(found, "repo")
        group = tuple(rest[:2])
        if group not in POSTING:
            if any(re.search(r"[$`]", word) for word in rest[:2]) and re.search("body|title", " ".join(rest)):
                raise Refused("This was refused. Write the command out in full.")
            return
        rest = rest[2:]
        if elsewhere(repo):
            return
    uses_file = any(re.search(r"^(?:--body-file|--notes-file|--input|-F)|=@", word) for word in rest)
    if uses_file and changed:
        raise Refused(
            "This was not posted. Another command runs first and could change the file. "
            "Write the file in one step, then post it in a command of its own."
        )
    if group == "api":
        api(folder, rest)
    else:
        porcelain(folder, *group, rest)


def main():
    call = json.load(sys.stdin)
    name, given = call.get("tool_name", ""), call.get("tool_input", {})
    if name == "Bash":
        shell(call.get("cwd") or os.getcwd(), given.get("command", ""))
        return
    # Tools of a GitHub server, such as `create_issue` or `update_pull_request`.
    if f"{given.get('owner')}/{given.get('repo')}".lower() != REPOSITORY:
        return
    action = name.rsplit("__", 1)[-1]
    title, body = given.get("title"), given.get("body")
    if "merge" in action:
        title, body = given.get("commit_title"), given.get("commit_message")
        if title or body:
            check("commit", f"{title or 'Merge the pull request'}\n\n{body or ''}", extra=["--merge"])
    elif "comment" in action or "review" in action:
        if body:
            check("comment", body)
    elif "issue" in action or "pull_request" in action:
        kind = "pr" if "pull_request" in action else "ticket"
        creating = "create" in action or given.get("method") == "create"
        if creating:
            check(kind, body or "", title or "", given.get("labels") or [],
                  need_size=kind == "ticket", draft=bool(given.get("draft")))
        elif body is not None:
            check(kind, body, title, given.get("labels") or [], draft=True,
                  extra=["--no-link"] if kind == "pr" and title is None else [])
        elif title is not None:
            check("comment", title)


if __name__ == "__main__":
    try:
        main()
    except Refused as refusal:
        print(refusal, file=sys.stderr)
        sys.exit(2)
    except Exception as error:  # Claude Code ignores every exit status except 2.
        print(f"The check itself failed, so this was refused: {type(error).__name__}", file=sys.stderr)
        sys.exit(2)
