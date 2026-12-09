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

"""Tests for `review-range.py`.

Run as `CONTRIBUTING.md`'s "The `tools/` scripts" section says.

Each test builds a throwaway repository with real `git`, puts it in the
state under test, and runs the script there as a subprocess, so what is
checked is the exit code and output a `ready` call sees. The repository's
git reads no global or system config, so the contributor's own can't change
a result.
"""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "review-range.py"

ENV = {
    # Nothing of git's own from the caller: a pre-commit hook exports
    # GIT_INDEX_FILE and the author's identity and date, and a hook or
    # `rebase -x` passes `git -c` settings on in GIT_CONFIG_PARAMETERS, any
    # of which would reach the repositories below.
    **{k: v for k, v in os.environ.items() if not k.startswith("GIT_")},
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "Test",
    "GIT_AUTHOR_EMAIL": "test@example.com",
    "GIT_COMMITTER_NAME": "Test",
    "GIT_COMMITTER_EMAIL": "test@example.com",
    # No editor may open: a rebase's todo or a commit message is never edited.
    "GIT_EDITOR": "true",
    "GIT_SEQUENCE_EDITOR": "true",
}


class Repo:
    """A repository on branch `topic`, one commit past `base` on `main`."""

    def __init__(self, path):
        self.path = path
        self.git("init", "-q", "-b", "main")
        self.write("file", "one\n")
        self.commit("base")
        self.git("tag", "base")
        self.git("switch", "-q", "-c", "topic")
        self.write("file", "one\ntwo\n")
        self.commit("topic")

    def git(self, *args, check=True, **env):
        return subprocess.run(
            ["git", *args],
            cwd=self.path,
            env={**ENV, **env},
            capture_output=True,
            text=True,
            check=check,
        ).stdout.strip()

    def write(self, name, text):
        path = self.path / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def commit(self, message):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD")

    def commit_file(self, name, text, message, branch=None):
        """Commits `text` to `name`, on `branch` if given, then returns to where it was."""
        if branch:
            back = self.git("symbolic-ref", "--short", "HEAD")
            self.git("switch", "-q", branch)
        self.write(name, text)
        sha = self.commit(message)
        if branch:
            self.git("switch", "-q", back)
        return sha

    def sha(self, rev):
        return self.git("rev-parse", "--verify", f"{rev}^{{commit}}")

    def run(self, *args, cwd=None, **env):
        return subprocess.run(
            [sys.executable, str(SCRIPT), *args],
            cwd=cwd or self.path,
            env={**ENV, **env},
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=30,
        )


class ReviewRangeTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        # The repository is one directory down, so its siblings (a patch, a
        # submodule's upstream) stay inside this test's own directory.
        root = Path(directory.name) / "repo"
        root.mkdir()
        self.repo = Repo(root)

    def assertPasses(self, result, start="base"):
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            result.stdout,
            f"{self.repo.sha(start)}..{self.repo.sha('HEAD')}\ntopic\n",
        )

    def assertBlocked(self, result, reason):
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(result.stdout, "")
        self.assertIn(reason, result.stderr)

    # What it prints

    def test_a_clean_branch_prints_its_range_as_full_shas_and_the_branch(self):
        self.assertPasses(self.repo.run("base"))

    def test_from_may_be_any_name_for_a_commit(self):
        self.repo.git("commit", "-q", "--allow-empty", "-m", "fix")
        self.assertPasses(self.repo.run("HEAD~1"), start="HEAD~1")
        self.assertPasses(self.repo.run("main"), start="main")

    def test_it_runs_from_a_subdirectory(self):
        self.repo.write("sub/file", "x\n")
        self.repo.commit("sub")
        self.assertPasses(self.repo.run("base", cwd=self.repo.path / "sub"))

    # What doesn't block

    def test_an_untracked_file_does_not_block(self):
        self.repo.write("scratch", "not part of the change\n")
        self.assertPasses(self.repo.run("base"))

    # What blocks: the worktree

    def test_an_unstaged_change_to_a_tracked_file_blocks(self):
        self.repo.write("file", "edited\n")
        self.assertBlocked(self.repo.run("base"), "differs from HEAD")

    def test_a_staged_change_blocks(self):
        self.repo.write("file", "edited\n")
        self.repo.git("add", "file")
        self.assertBlocked(self.repo.run("base"), "differs from HEAD")

    def test_a_staged_new_file_blocks(self):
        self.repo.write("new", "staged\n")
        self.repo.git("add", "new")
        self.assertBlocked(self.repo.run("base"), "differs from HEAD")

    def test_a_staged_deletion_blocks(self):
        self.repo.git("rm", "-q", "file")
        self.assertBlocked(self.repo.run("base"), "differs from HEAD")

    # What blocks: an operation in progress. Each leaves the worktree clean,
    # so only the in-progress check can be what blocks.

    def conflict(self):
        """A commit on `other`, off `base`, that conflicts with `topic`."""
        self.repo.git("switch", "-q", "-c", "other", "base")
        conflicting = self.repo.commit_file("file", "one\nthree\n", "other")
        self.repo.git("switch", "-q", "topic")
        return conflicting

    def settle_to_head(self):
        """Puts every path back as HEAD has it, leaving the operation open."""
        self.repo.git("checkout", "HEAD", "--", ".")
        self.assertEqual(self.repo.git("status", "--porcelain", "--untracked-files=no"), "")

    def test_a_rebase_in_progress_blocks(self):
        todo = self.repo.path.parent / "todo.sh"
        todo.write_text('#!/bin/sh\nprintf "break\\n" > "$1"\n')
        todo.chmod(0o755)
        self.repo.git("rebase", "-q", "-i", "base", GIT_SEQUENCE_EDITOR=str(todo))
        self.assertBlocked(self.repo.run("base"), "a rebase is in progress")

    def test_an_am_in_progress_blocks(self):
        other = self.conflict()
        patch = self.repo.git("format-patch", "-1", "--stdout", other)
        (self.repo.path.parent / "p.patch").write_text(patch + "\n")
        self.repo.git("am", "-q", str(self.repo.path.parent / "p.patch"), check=False)
        self.settle_to_head()
        self.assertBlocked(self.repo.run("base"), "a rebase or `git am` is in progress")

    def test_a_merge_in_progress_blocks(self):
        self.conflict()
        self.repo.git("merge", "-q", "other", check=False)
        self.settle_to_head()
        self.assertBlocked(self.repo.run("base"), "a merge is in progress")

    def test_a_cherry_pick_in_progress_blocks(self):
        other = self.conflict()
        self.repo.git("cherry-pick", other, check=False)
        self.settle_to_head()
        self.assertBlocked(self.repo.run("base"), "a cherry-pick or revert is in progress")

    def test_a_revert_in_progress_blocks(self):
        self.repo.commit_file("file", "one\ntwo\nfour\n", "more")
        self.repo.commit_file("file", "one\ntwo\nfive\n", "conflicts with reverting more")
        self.repo.git("revert", "--no-edit", "HEAD~1", check=False)
        self.settle_to_head()
        self.assertBlocked(self.repo.run("base"), "a cherry-pick or revert is in progress")

    def test_a_cherry_pick_of_several_commits_stays_blocked_between_them(self):
        # Committing the first pick's resolution clears CHERRY_PICK_HEAD, but
        # the sequencer still holds the rest until `--continue`.
        other = self.conflict()
        later = self.repo.commit_file("later", "x\n", "later", branch="other")
        self.repo.git("cherry-pick", other, later, check=False)
        self.settle_to_head()
        self.repo.git("commit", "-q", "--allow-empty", "-m", "first pick, resolved")
        self.assertBlocked(self.repo.run("base"), "a cherry-pick or revert is in progress")

    def test_a_bisect_in_progress_blocks(self):
        self.repo.git("bisect", "start")
        self.repo.git("bisect", "bad", "topic")
        self.assertBlocked(self.repo.run("base"), "a bisect is in progress")

    # What blocks: the range

    def test_a_detached_head_blocks(self):
        self.repo.git("switch", "-q", "--detach", "HEAD")
        self.assertBlocked(self.repo.run("base"), "HEAD is detached")

    def test_from_not_an_ancestor_of_head_blocks(self):
        other = self.conflict()
        self.assertBlocked(self.repo.run(other), "is not an ancestor of HEAD")

    def test_a_rewritten_head_blocks_the_head_an_earlier_pass_read(self):
        read = self.repo.sha("HEAD")
        self.repo.git("commit", "-q", "--amend", "-m", "topic, amended")
        self.assertBlocked(self.repo.run(read), "is not an ancestor of HEAD")

    def test_an_empty_range_blocks(self):
        self.assertBlocked(self.repo.run("HEAD"), "holds no commits")

    def test_from_naming_no_commit_blocks(self):
        self.assertBlocked(self.repo.run("no-such-ref"), "names no commit")

    def test_from_naming_a_range_rather_than_one_commit_blocks(self):
        result = self.repo.run("base..topic")
        self.assertBlocked(result, "names no commit")
        self.assertNotIn("ancestor", result.stderr)

    def test_untracked_content_in_a_submodule_does_not_block(self):
        self.add_submodule()
        (self.repo.path / "sub" / "scratch").write_text("not part of the change\n")
        self.assertPasses(self.repo.run("base"))

    def test_an_uncommitted_change_inside_a_submodule_blocks(self):
        self.add_submodule()
        (self.repo.path / "sub" / "file").write_text("edited\n")
        self.assertBlocked(self.repo.run("base"), "differs from HEAD")

    def test_a_submodule_moved_off_its_recorded_commit_blocks(self):
        self.add_submodule()
        subprocess.run(
            ["git", "commit", "-q", "--allow-empty", "-m", "moved"],
            cwd=self.repo.path / "sub", env=ENV, check=True,
        )
        self.assertBlocked(self.repo.run("base"), "differs from HEAD")

    def add_submodule(self):
        upstream = self.repo.path.parent / "upstream"
        upstream.mkdir()
        Repo(upstream)
        self.repo.git("-c", "protocol.file.allow=always", "submodule", "add", "-q", str(upstream), "sub")
        self.repo.commit("add a submodule")

    def test_every_failing_precondition_is_named(self):
        self.repo.git("switch", "-q", "--detach", "HEAD")
        self.repo.write("file", "edited\n")
        result = self.repo.run("HEAD")
        self.assertBlocked(result, "HEAD is detached")
        self.assertIn("differs from HEAD", result.stderr)
        self.assertIn("holds no commits", result.stderr)

    # When git itself can't answer

    def test_outside_a_repository_exits_2(self):
        with tempfile.TemporaryDirectory() as elsewhere:
            # So a temporary directory inside some checkout can't be read as
            # being in a repository.
            ceiling = {"GIT_CEILING_DIRECTORIES": str(Path(elsewhere).resolve().parent)}
            result = self.repo.run("base", cwd=elsewhere, **ceiling)
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(result.stdout, "")


if __name__ == "__main__":
    unittest.main()
