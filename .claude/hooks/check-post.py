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


def check(kind, body, title=None, labels=(), need_size=False):
    root = os.environ.get("CLAUDE_PROJECT_DIR") or os.path.join(os.path.dirname(__file__), "..", "..")
    command = [os.path.join(root, "scripts", "check-text.sh"), kind]
    if title is not None:
        command += ["--title", title]
    for label in labels:
        command += ["--label", label]
    if need_size:
        command.append("--need-size")
    result = subprocess.run(command, input=body.encode(), capture_output=True)
    if result.returncode != 0:
        report = (result.stdout + result.stderr).decode(errors="replace").strip()
        raise Refused(f"This was not posted, because it breaks the rules in CONTRIBUTING.md:\n{report}")


def known(value):
    """A value that the shell only works out when it runs cannot be checked."""
    if "$" in value or "`" in value:
        raise Refused(
            "This was not posted, because its text is only known when the command runs. "
            "Write the text to a file first, then give the file with --body-file or -F body=@file."
        )
    return value


def read_file(folder, path):
    if path == "-":
        raise Refused("This was not posted, because its text comes from standard input. Use a file.")
    try:
        with open(os.path.join(folder, os.path.expanduser(known(path))), encoding="utf-8") as file:
            return file.read()
    except (OSError, UnicodeError):
        raise Refused(f"This was not posted, because the file {path} could not be read.") from None


def commands(text):
    """The commands in a piece of shell text, each as a list of words."""
    # A heredoc holds text, not commands.
    text = re.sub(r"<<-?\s*(['\"]?)(\w+)\1([^\n]*)\n.*?^\t*\2$", r"\3", text, flags=re.S | re.M)
    text = text.replace("\\\n", " ")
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


def options(words, names):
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
        else:
            rest.append(word)
        index += 1
    return found, rest


def last(found, name):
    return found[name][-1] if name in found else None


def porcelain(folder, words):
    """`gh issue ...` and `gh pr ...`."""
    noun, verb, arguments = words[0], words[1], words[2:]
    if verb not in ("create", "edit", "comment", "new"):
        return
    names = {"--title": "title", "-t": "title", "--body": "body", "-b": "body",
             "--body-file": "file", "-F": "file", "--repo": "repo", "-R": "repo",
             "--label": "label", "-l": "label"}
    found, _ = options(arguments, names)
    repo = last(found, "repo")
    if repo and not repo.endswith(REPOSITORY):
        return
    body = last(found, "body")
    if body is not None:
        known(body)
    if "file" in found:
        body = read_file(folder, last(found, "file"))
    title = last(found, "title")
    if title is not None:
        known(title)
    labels = [known(name) for value in found.get("label", []) for name in value.split(",")]

    if verb == "comment":
        if body is None:
            raise Refused("This was not posted. Give the comment with --body or --body-file.")
        check("comment", body)
    elif verb in ("create", "new"):
        if title is None or body is None:
            raise Refused("This was not posted. Give both --title and --body-file, so that they can be checked.")
        check("ticket" if noun == "issue" else "pr", body, title, labels, need_size=noun == "issue")
    elif body is not None:
        check("ticket" if noun == "issue" else "pr", body, title, labels)
    elif title is not None:
        check("comment", title)


def api(folder, arguments):
    """`gh api ...`."""
    names = {"-f": "raw", "--raw-field": "raw", "-F": "field", "--field": "field",
             "-X": "method", "--method": "method", "--input": "input",
             "--jq": "other", "-q": "other", "-H": "other", "--header": "other",
             "-t": "other", "--template": "other", "--hostname": "other", "--cache": "other"}
    found, rest = options(arguments, names)
    endpoint = next((word for word in rest if not word.startswith("-")), "").strip("/")
    fields = "raw" in found or "field" in found or "input" in found
    method = (last(found, "method") or ("POST" if fields else "GET")).upper()
    if method not in ("POST", "PATCH", "PUT"):
        return
    if endpoint == "graphql":
        text = " ".join(found.get("raw", []) + found.get("field", []))
        if "input" in found or re.search(r"(create|update)(Issue|PullRequest)|addComment", text):
            raise Refused("This was not posted. Use the REST API, whose text can be checked.")
        return
    match = re.fullmatch(
        r"repos/([^/]+/[^/]+)/(issues|pulls)(/\d+)?(/comments(?:/\d+)?(?:/replies)?|/reviews)?", endpoint
    ) or re.fullmatch(r"repos/([^/]+/[^/]+)/(issues|pulls)/comments(/\d+)()", endpoint)
    if not match:
        return
    repo, noun, number, sub = match.groups()
    if repo not in (REPOSITORY, "{owner}/{repo}"):
        return
    is_comment = bool(sub) or "/comments/" in endpoint

    values = {}
    if "input" in found:
        try:
            values = json.loads(read_file(folder, last(found, "input")))
            assert isinstance(values, dict)
        except (ValueError, AssertionError):
            raise Refused("This was not posted, because the --input file is not readable JSON.") from None
    labels = list(values.get("labels", []))
    for kind in ("raw", "field"):
        for pair in found.get(kind, []):
            key, _, value = pair.partition("=")
            if kind == "field" and value.startswith("@"):
                value = read_file(folder, value[1:])
            else:
                known(value)
            if key == "labels[]":
                labels.append(value)
            else:
                values[key] = value
    title, body = values.get("title"), values.get("body")

    if is_comment:
        if body:
            check("comment", body)
        return
    kind = "ticket" if noun == "issues" else "pr"
    creating = number is None and method == "POST"
    if creating:
        check(kind, body or "", title or "", labels, need_size=kind == "ticket")
    elif body is not None:
        check(kind, body, title, labels)
    elif title is not None:
        check("comment", title)


def shell(folder, text, depth=0):
    if not re.search(r"\bgh\b", text):
        return
    try:
        found = list(commands(text))
    except ValueError:
        raise Refused("This was refused, because the command could not be read. Make it simpler.") from None
    earlier = False  # whether another command runs first, and could change a file
    for words in found:
        while words and re.match(r"^[A-Za-z_]\w*=|^(then|do|else|env|command|exec|time)$", words[0]):
            words = words[1:]
        if not words:
            continue
        name = os.path.basename(words[0])
        if name == "cd" and len(words) > 1:
            folder = os.path.join(folder, os.path.expanduser(words[1]))
            continue
        if name in ("bash", "sh", "zsh") and depth < 3:
            for index, word in enumerate(words[1:-1], start=1):
                if re.match(r"^-\w*c$", word):
                    shell(folder, words[index + 1], depth + 1)
        if name == "gh" and len(words) > 1:
            posts = (len(words) > 2 and words[1] in ("issue", "pr") and words[2] in ("create", "new", "edit", "comment")) or (
                words[1] == "api" and any(re.match(r"^(-[fF]|--field|--raw-field|--input)", word) for word in words)
            )
            uses_file = any(re.search(r"(^--body-file|^-F$|=@|^--input)", word) for word in words)
            if posts and uses_file and earlier:
                raise Refused(
                    "This was not posted. Another command runs first and could change the file. "
                    "Write the file in one step, then post it in a command of its own."
                )
            if words[1] == "api":
                api(folder, words[2:])
            elif words[1] in ("issue", "pr") and len(words) > 2:
                porcelain(folder, words[1:])
        earlier = True


def main():
    call = json.load(sys.stdin)
    name, given = call.get("tool_name", ""), call.get("tool_input", {})
    if name == "Bash":
        shell(call.get("cwd") or os.getcwd(), given.get("command", ""))
        return
    # Tools of a GitHub server, such as `create_issue` or `update_pull_request`.
    if f"{given.get('owner')}/{given.get('repo')}" != REPOSITORY:
        return
    action = name.rsplit("__", 1)[-1]
    title, body = given.get("title"), given.get("body")
    if "comment" in action or "review" in action:
        if body:
            check("comment", body)
    elif "issue" in action or "pull_request" in action:
        kind = "pr" if "pull_request" in action else "ticket"
        creating = "create" in action or given.get("method") == "create"
        if creating:
            check(kind, body or "", title or "", given.get("labels") or [], need_size=kind == "ticket")
        elif body is not None:
            check(kind, body, title, given.get("labels") or [])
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
