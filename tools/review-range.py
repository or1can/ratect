#!/usr/bin/env python3
# Copyright 2026 Orican Ltd.
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     https://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.

# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///

"""Checks a commit range is ready for a review to read, and prints it.

    uv run tools/review-range.py FROM

Resolves FROM and HEAD to commit SHAs and prints two lines: the range,
`<FROM SHA>..<HEAD SHA>`, and the branch HEAD is on. Exits 1, printing
every precondition that failed and nothing on stdout, when:

- a tracked file differs from HEAD, staged or not;
- a rebase, merge, cherry-pick, revert, `git am` or bisect is in progress;
- HEAD is detached;
- FROM names no commit, or isn't an ancestor of HEAD;
- the range holds no commits.

Untracked files don't block, nor do they inside a submodule: they aren't
part of the change. Exits 2 when git can't be run or fails, outside a
repository say.

`ready` runs it before every review it starts, and once more before a call
ends; its skill's Ranges section says what a call does with the result.
ratect#929's design record
(D4) settles this: a review reads committed work, a range of commits, and
each review reads that range its own way; this script is the one tested
place that says the range is fit to read, so no precondition rests on
an instruction in the skill being followed. It builds no diff.
"""

import sys

# Before any other import: the PEP 723 header above is what `uv run` reads,
# and this is what a plain `python3` older than it meets instead.
if sys.version_info < (3, 11):
    sys.exit(
        "tools/review-range.py needs Python 3.11 or later, and this is %d.%d. "
        "Run it as `uv run tools/review-range.py`, which fetches one." % sys.version_info[:2]
    )

import argparse
import os
import re
import subprocess

# One object name, SHA-1 or SHA-256. A FROM such as `A..B` makes `rev-parse`
# print more than one line, which is no single commit.
SHA = re.compile(r"[0-9a-f]{40}|[0-9a-f]{64}")

# Each operation git can leave in progress, by the file or directory it keeps
# under the git directory while it is (`git status` reads the same ones).
IN_PROGRESS = (
    ("rebase-merge", "a rebase"),
    ("rebase-apply", "a rebase or `git am`"),
    ("MERGE_HEAD", "a merge"),
    ("CHERRY_PICK_HEAD", "a cherry-pick or revert"),
    ("REVERT_HEAD", "a cherry-pick or revert"),
    # Between the picks of a several-commit cherry-pick or revert, once one
    # pick's resolution is committed: no *_HEAD is left, only this.
    ("sequencer", "a cherry-pick or revert"),
    ("BISECT_LOG", "a bisect"),
)


def git(*args, check=True):
    return subprocess.run(["git", *args], capture_output=True, text=True, check=check)


def commit(name):
    """The SHA `name` resolves to as a commit, or None."""
    result = git("rev-parse", "--verify", "--quiet", "--end-of-options", f"{name}^{{commit}}", check=False)
    sha = result.stdout.strip()
    return sha if SHA.fullmatch(sha) else None


def check(name):
    """Every precondition the range from `name` to HEAD fails, and the range."""
    found = []
    # Fails outside a repository, which is git's to say, not a precondition.
    git("rev-parse", "--git-dir")
    head = commit("HEAD")
    branch = git("symbolic-ref", "--quiet", "--short", "HEAD", check=False).stdout.strip()
    if not branch:
        found.append("HEAD is detached: check out the branch the change is on")
    # `untracked` still reports a submodule moved off its recorded commit, or
    # with changes to its own tracked files, but not one holding only
    # untracked files, which are no more part of the change here than there.
    status = git("status", "--porcelain=v1", "--untracked-files=no", "--ignore-submodules=untracked").stdout
    if status.strip():
        found.append("a tracked file differs from HEAD, staged or not: commit or stash it\n" + status.rstrip())
    reported = set()
    for path, operation in IN_PROGRESS:
        where = git("rev-parse", "--path-format=absolute", "--git-path", path).stdout.strip()
        if os.path.exists(where) and operation not in reported:
            reported.add(operation)
            found.append(f"{operation} is in progress: finish or abort it")
    start = commit(name)
    if start is None:
        found.append(f"{name!r} names no commit")
    elif head is None:
        found.append("HEAD names no commit")
    elif git("merge-base", "--is-ancestor", start, head, check=False).returncode != 0:
        found.append(f"{name} ({start}) is not an ancestor of HEAD ({head}): the branch was rewritten or moved off it")
    elif start == head:
        found.append(f"the range {name}..HEAD holds no commits")
    return found, start, head, branch


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("start", metavar="FROM", help="Where the range starts: any name for a commit.")
    args = parser.parse_args(argv)
    try:
        found, start, head, branch = check(args.start)
    except subprocess.CalledProcessError as error:
        print(f"error: git failed: {(error.stderr or '').strip() or error}", file=sys.stderr)
        return 2
    except FileNotFoundError as error:
        print(f"error: can't run git: {error}", file=sys.stderr)
        return 2
    if found:
        for problem in found:
            print(f"blocked: {problem}", file=sys.stderr)
        return 1
    print(f"{start}..{head}")
    print(branch)
    return 0


if __name__ == "__main__":
    sys.exit(main())
