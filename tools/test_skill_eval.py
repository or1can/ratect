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

"""Tests for `skill-eval.py`.

Run as `CONTRIBUTING.md`'s "The `tools/` scripts" section says.

Transcripts here are synthetic, built from neutral values, so no real
session's transcript is published (ratect#983's D11). The whole-measurement
tests run the script against a throwaway repository with real `git`, and a
fake `claude` first on PATH: a script that writes what a run or a grading
would, and prints a stream-json transcript, so nothing is billed. The fake
reads what to do from a file beside itself, since a session's environment
is an allowlist and carries nothing the test could set.
"""

import concurrent.futures
import contextlib
import importlib.util
import io
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

TOOLS = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("skill_eval", TOOLS / "skill-eval.py")
assert spec is not None and spec.loader is not None
skill_eval = importlib.util.module_from_spec(spec)
spec.loader.exec_module(skill_eval)

VERSION = "9.9.9"
MODEL = skill_eval.MODEL


def message(**fields):
    return json.dumps(fields)


def init(**overrides):
    fields = dict(type="system", subtype="init", tools=["Read", "Write", "Glob"], mcp_servers=[],
                  apiKeySource="none", model=MODEL, claude_code_version=VERSION)
    fields.update(overrides)
    return message(**fields)


def transcript(*lines, result=None):
    result = result if result is not None else message(type="result", subtype="success", is_error=False)
    return "\n".join([init(), message(type="assistant"), *lines, result]) + "\n"


class ClassifyTest(unittest.TestCase):
    def test_a_successful_isolated_session_is_valid(self):
        verdict = skill_eval.classify(transcript())
        self.assertTrue(verdict["valid"], verdict)
        self.assertEqual((verdict["version"], verdict["model"]), (VERSION, MODEL))

    def test_a_line_that_doesnt_parse_makes_it_invalid(self):
        text = transcript().replace(message(type="assistant"), '{"type": "assistant"')
        verdict = skill_eval.classify(text)
        self.assertFalse(verdict["valid"])
        self.assertIn("doesn't parse", verdict["reason"])

    def test_a_hook_event_makes_it_invalid(self):
        verdict = skill_eval.classify(transcript(message(type="system", subtype="hook_started")))
        self.assertFalse(verdict["valid"])
        self.assertIn("hook", verdict["reason"])

    def test_any_other_tool_makes_it_invalid(self):
        text = transcript().replace(init(), init(tools=["Read", "Write", "Glob", "Bash"]))
        self.assertFalse(skill_eval.classify(text)["valid"])

    def test_an_mcp_server_makes_it_invalid(self):
        text = transcript().replace(init(), init(mcp_servers=[{"name": "x", "status": "connected"}]))
        self.assertFalse(skill_eval.classify(text)["valid"])

    def test_an_api_key_makes_it_invalid(self):
        text = transcript().replace(init(), init(apiKeySource="ANTHROPIC_API_KEY"))
        self.assertFalse(skill_eval.classify(text)["valid"])

    def test_no_init_message_makes_it_invalid(self):
        text = transcript().replace(init() + "\n", "")
        self.assertFalse(skill_eval.classify(text)["valid"])

    def test_a_result_other_than_success_makes_it_invalid(self):
        result = message(type="result", subtype="error_max_turns", is_error=True)
        verdict = skill_eval.classify(transcript(result=result))
        self.assertFalse(verdict["valid"])
        self.assertFalse(verdict["usage_limit"])

    def test_a_usage_limit_result_is_invalid_and_says_so(self):
        result = message(type="result", subtype="success", is_error=True, api_error_status=429,
                         result="You've hit your usage limit")
        verdict = skill_eval.classify(transcript(result=result))
        self.assertFalse(verdict["valid"])
        self.assertTrue(verdict["usage_limit"])

    def test_a_line_that_isnt_a_message_makes_it_invalid(self):
        verdict = skill_eval.classify(transcript("[1, 2]"))
        self.assertFalse(verdict["valid"])
        self.assertIn("isn't a message", verdict["reason"])

    def test_a_transcript_cut_short_is_invalid(self):
        text = "\n".join([init(), message(type="assistant")]) + "\n"
        self.assertFalse(skill_eval.classify(text)["valid"])

    def test_a_usage_limit_before_any_init_message_still_stops_the_pool(self):
        verdict = skill_eval.classify("", "Claude AI usage limit reached")
        self.assertFalse(verdict["valid"])
        self.assertTrue(verdict["usage_limit"])

    def test_a_429_in_a_path_is_no_usage_limit(self):
        self.assertFalse(skill_eval.usage_limited("wrote /tmp/run-429/out.md"))
        self.assertTrue(skill_eval.usage_limited("Claude AI usage limit reached"))
        self.assertTrue(skill_eval.usage_limited(
            'API Error: 429 {"type":"error","error":{"type":"rate_limit_error"}}'))


def case(*expectations, runs=5, **extra):
    return dict(id="c", ticket=1, skill="s", prompt="p", expected_output="e", files=[], skill_files=["s.md"],
                outputs=["out.md"], runs=runs, expectations=list(expectations), **extra)


def check(id, role="discriminating"):
    return {"id": id, "kind": "check", "role": role, "text": id}


def count(id, compare="after < baseline"):
    return {"id": id, "kind": "count", "compare": compare, "text": id}


def runs(n_met, n, id="d"):
    """`n` graded runs of which the first `n_met` meet check `id`."""
    return [{id: {"passed": i < n_met}} for i in range(n)]


class CaseResultTest(unittest.TestCase):
    def verdict(self, the_case, after, baseline):
        return skill_eval.case_result(the_case, {"after": after, "baseline": baseline})[0]

    def test_a_discriminating_check_met_by_after_and_not_baseline_passes(self):
        self.assertEqual(self.verdict(case(check("d")), runs(4, 5), runs(1, 5)), "pass")

    def test_a_discriminating_check_the_after_runs_miss_fails(self):
        self.assertEqual(self.verdict(case(check("d")), runs(3, 5), runs(0, 5)), "fail")

    def test_a_discriminating_check_the_baseline_meets_too_is_inconclusive(self):
        self.assertEqual(self.verdict(case(check("d")), runs(5, 5), runs(2, 5)), "inconclusive")

    def test_a_sanity_check_missed_once_makes_a_pass_inconclusive(self):
        the_case = case(check("d"), check("s", role="sanity"))
        after = [dict(r, s={"passed": True}) for r in runs(5, 5)]
        baseline = [dict(r, s={"passed": i != 0}) for i, r in enumerate(runs(0, 5))]
        self.assertEqual(self.verdict(the_case, after, baseline), "inconclusive")

    def test_a_case_with_no_discriminating_check_passes_on_its_counts(self):
        the_case = case(count("n"))
        after = [{"n": {"value": v}} for v in (3, 6, 6, 2, 4)]
        baseline = [{"n": {"value": v}} for v in (6, 7, 7, 5, 6)]
        self.assertEqual(self.verdict(the_case, after, baseline), "pass")

    def test_a_case_with_no_discriminating_check_that_doesnt_pass_is_inconclusive(self):
        the_case = case(count("n"))
        values = [{"n": {"value": 6}} for _ in range(5)]
        self.assertEqual(self.verdict(the_case, values, values), "inconclusive")

    def test_a_failed_run_meets_no_check(self):
        after = runs(4, 4) + [None]
        self.assertEqual(self.verdict(case(check("d")), after, runs(0, 5)), "pass")
        after = runs(3, 4) + [None]
        self.assertEqual(self.verdict(case(check("d")), after, runs(0, 5)), "fail")

    def test_a_failed_run_is_reported(self):
        _, lines = skill_eval.case_result(case(check("d")), {"after": runs(4, 4) + [None], "baseline": runs(0, 5)})
        self.assertIn("failed runs (an output missing or empty): after 1, baseline 0", lines[-1])

    def test_a_count_is_unmet_when_a_run_failed(self):
        the_case = case(count("n"))
        after = [{"n": {"value": v}} for v in (1, 2)] + [None, None, None]
        baseline = [{"n": {"value": 6}} for _ in range(5)]
        self.assertEqual(self.verdict(the_case, after, baseline), "inconclusive")

    def test_the_bars_scale_with_a_cases_run_count(self):
        self.assertEqual(skill_eval.bars(case(runs=10)), (8, 2))
        self.assertEqual(skill_eval.bars(case(runs=10, **{"pass": {"after_at_least": 9}})), (9, 2))


class CheckCaseTest(unittest.TestCase):
    def test_sources_md_is_never_an_input(self):
        with self.assertRaisesRegex(skill_eval.Refusal, "SOURCES.md"):
            skill_eval.check_case(dict(case(check("d")), files=["SOURCES.md"]))

    def test_a_check_needs_a_role_and_a_count_a_comparison(self):
        with self.assertRaises(skill_eval.Refusal):
            skill_eval.check_case(case({"id": "d", "kind": "check", "text": "d"}))
        with self.assertRaises(skill_eval.Refusal):
            skill_eval.check_case(case(count("n", compare="fewer")))

    def test_expectation_ids_are_unique(self):
        with self.assertRaises(skill_eval.Refusal):
            skill_eval.check_case(case(check("d"), check("d")))

    def test_a_path_stays_inside_the_session_directory(self):
        for field in ("files", "skill_files", "outputs"):
            for path in ("/etc/hosts", "../out.md", "a/../../b.md"):
                with self.assertRaisesRegex(skill_eval.Refusal, "inside"):
                    skill_eval.check_case(dict(case(check("d")), **{field: [path]}))

    def test_a_case_id_and_every_path_name_something(self):
        for bad in ({"id": "../x"}, {"id": ""}, {"id": "/"}, {"files": [""]}, {"outputs": ["."]},
                    {"files": ["a//b.md"]}):
            with self.assertRaises(skill_eval.Refusal):
                skill_eval.check_case(dict(case(check("d")), **bad))

    def test_a_path_list_is_a_list(self):
        with self.assertRaisesRegex(skill_eval.Refusal, "list"):
            skill_eval.check_case(dict(case(check("d")), files="input.md"))

    def test_an_output_is_no_input(self):
        with self.assertRaisesRegex(skill_eval.Refusal, "out.md"):
            skill_eval.check_case(dict(case(check("d")), files=["out.md"]))
        with self.assertRaises(skill_eval.Refusal):
            skill_eval.check_case(dict(case(check("d")), files=["out.md"], outputs=["./out.md"]))
        with self.assertRaises(skill_eval.Refusal):
            skill_eval.check_case(dict(case(check("d")), files=["./SOURCES.md"]))
        with self.assertRaises(skill_eval.Refusal):
            skill_eval.check_case(dict(case(check("d")), files=["out.md"], outputs=["Out.md"]))
        with self.assertRaises(skill_eval.Refusal):
            skill_eval.check_case(dict(case(check("d")), files=["sources.md"]))

    def test_no_two_paths_land_on_one_file(self):
        for paths in ({"files": ["AGENTS.md"], "skill_files": ["agents.md"]},
                      {"files": ["a.md", "A.md"]},
                      {"files": ["notes"], "outputs": ["notes/out.md"]},
                      {"skill_files": ["agents/x.md"], "files": ["Agents"]},
                      {"files": ["notes", "notes.md"], "outputs": ["notes/out.md"]}):
            with self.assertRaises(skill_eval.Refusal, msg=paths):
                skill_eval.check_case(dict(case(check("d")), **paths))
        skill_eval.check_case(dict(case(check("d")), files=["notes.md"], outputs=["notes/out.md"]))

    def test_every_field_has_its_shape(self):
        for bad in ({"runs": "5"}, {"runs": 0}, {"pass": {"after_at_least": 0}},
                    {"pass": {"baseline_at_most": 6}}, {"pass": {"after": 4}}, {"prompt": 1},
                    {"ticket": "929"}, {"ticket": 0}, {"ticket": -929}, {"expectations": [{"id": "d", "kind": "check", "role": "sanity"}]},
                    {"expectations": ["d"]}, {"expectations": []}, {"outputs": []},
                    {"pass": {"after_at_least": 1, "baseline_at_most": 4}}, {"pass": {"after_at_least": 1}}):
            with self.assertRaises(skill_eval.Refusal, msg=bad):
                skill_eval.check_case(dict(case(check("d")), **bad))

    def test_a_case_that_cant_tell_the_conditions_apart_is_refused(self):
        for expectations in ([check("s", "sanity")], [count("n", "after <= baseline")],
                             [check("s", "sanity"), count("n", "after >= baseline")],
                             [dict(count("n", "after <= baseline"), role="discriminating")],
                             [dict(check("s", "sanity"), compare="after < baseline")]):
            with self.assertRaisesRegex(skill_eval.Refusal, "tell", msg=expectations):
                skill_eval.check_case(case(*expectations))
        skill_eval.check_case(case(count("n"), check("s", "sanity")))
        with self.assertRaisesRegex(skill_eval.Refusal, "skill"):
            skill_eval.check_case(dict(case(check("d")), skill_files=[]))

    def test_a_case_names_its_ticket(self):
        the_case = case(check("d"))
        del the_case["ticket"]
        with self.assertRaisesRegex(skill_eval.Refusal, "ticket"):
            skill_eval.check_case(the_case)

    def test_a_case_is_an_object(self):
        with self.assertRaises(skill_eval.Refusal):
            skill_eval.check_case([["id", "c"]])


class PoolTest(unittest.TestCase):
    def test_an_interrupt_starts_no_queued_session(self):
        started = []

        def interrupted():
            raise KeyboardInterrupt

        jobs = [interrupted] + [lambda: started.append(1) for _ in range(3)]
        with mock.patch.object(skill_eval, "WORKERS", 1), self.assertRaises(KeyboardInterrupt):
            skill_eval.Pool(None).run(jobs)
        self.assertEqual(started, [])

    def test_a_second_interrupt_still_waits_for_the_running_session(self):
        finished = []

        def slow():
            time.sleep(0.5)
            finished.append(1)

        def interrupted():
            time.sleep(0.1)
            raise KeyboardInterrupt

        real = concurrent.futures.ThreadPoolExecutor.shutdown
        calls = []

        def shutdown(executor, *args, **kwargs):
            calls.append(1)
            if len(calls) == 1:
                raise KeyboardInterrupt
            return real(executor, *args, **kwargs)

        with mock.patch.object(skill_eval, "WORKERS", 2), \
                mock.patch.object(concurrent.futures.ThreadPoolExecutor, "shutdown", shutdown), \
                self.assertRaises(KeyboardInterrupt):
            skill_eval.Pool(None).run([interrupted, slow])
        self.assertEqual(finished, [1])

    def test_a_refusing_job_starts_no_queued_session_while_another_runs(self):
        started = []

        def slow():
            time.sleep(0.5)

        def refuses():
            raise skill_eval.Refusal("gone")

        jobs = [slow, refuses] + [lambda: started.append(1) for _ in range(5)]
        with mock.patch.object(skill_eval, "WORKERS", 2), self.assertRaises(skill_eval.Refusal):
            skill_eval.Pool(None).run(jobs)
        self.assertEqual(started, [])


class CitesTest(unittest.TestCase):
    def test_a_ticket_reference_is_found_only_as_itself(self):
        self.assertTrue(skill_eval.cites("as #929's G15 replaced G14", 929))
        self.assertTrue(skill_eval.cites("(ratect#929)", 929))
        self.assertFalse(skill_eval.cites("#9290", 929))
        self.assertFalse(skill_eval.cites("or1can/claims#929", 929))
        self.assertTrue(skill_eval.cites("or1can/ratect#929", 929))
        self.assertTrue(skill_eval.cites("https://github.com/or1can/ratect/issues/929", 929))
        self.assertFalse(skill_eval.cites("https://github.com/or1can/claims/issues/929", 929))
        self.assertFalse(skill_eval.cites("https://github.com/xor1can/ratect/issues/929", 929))


FAKE_CLAUDE = r'''#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
behaviour = json.loads((Path(__file__).parent / "behaviour.json").read_text())
if sys.argv[1:] == ["--version"]:
    print(behaviour["version"] + " (Claude Code)")
    sys.exit(0)
cwd = Path.cwd()
log = Path(__file__).parent / "calls.jsonl"
with open(log, "a") as f:
    f.write(json.dumps({"argv": sys.argv[1:], "env": sorted(os.environ), "cwd": str(cwd),
                        "files": sorted(str(p.relative_to(cwd)) for p in cwd.rglob("*") if p.is_file())}) + "\n")
calls = sum(1 for _ in open(log))
if calls in behaviour.get("sleep_on", []):
    import time
    time.sleep(5)
result = {"type": "result", "subtype": "success", "is_error": False}
if calls in behaviour.get("usage_limit_on", []):
    result = {"type": "result", "subtype": "success", "is_error": True, "api_error_status": 429}
elif (cwd / "expectations.json").exists():
    text = (cwd / "outputs" / "out.md").read_text()
    verdicts = [{"id": "d", "passed": "met" in text, "evidence": text.strip()},
                {"id": "n", "value": text.count("gap"), "evidence": text.strip()}]
    if calls in behaviour.get("bad_verdicts_on", []):
        verdicts = verdicts[:1]
    if str(calls) in behaviour.get("count_on", {}):
        verdicts[1]["value"] = behaviour["count_on"][str(calls)]
    (cwd / "verdicts.json").write_text(json.dumps({"verdicts": verdicts}))
else:
    path = cwd / ".claude/skills/s/SKILL.md"
    skill = path.read_text() if path.exists() else ""
    if "after" in skill:
        (cwd / "out.md").write_text("met gap\n")
    elif "silent" not in skill:
        (cwd / "out.md").write_text("gap gap gap\n")
init = {"type": "system", "subtype": "init", "tools": ["Glob", "Read", "Write"], "mcp_servers": [],
        "apiKeySource": "none",
        "model": behaviour.get("models", {}).get(str(calls), behaviour["model"]),
        "claude_code_version": behaviour.get("session_version", behaviour["version"])}
lines = [init]
if calls in behaviour.get("hook_on", []):
    lines.append({"type": "system", "subtype": "hook_started"})
lines.append(result)
print("\n".join(json.dumps(m) for m in lines))
'''

# What macOS adds to the environment of any process it starts, which the
# fake sees and the runner never passed.
FAKE_PROCESS_ENV = ("__CF_USER_TEXT_ENCODING",)

CASES = {
    "cases": [{
        "id": "c1", "ticket": 101, "prompt": "Do the thing.", "expected_output": "out.md",
        "files": ["input.md"], "skill_files": [".claude/skills/s/SKILL.md"], "outputs": ["out.md"],
        "runs": 2,
        "expectations": [
            {"id": "d", "kind": "check", "role": "discriminating", "text": "says met"},
            {"id": "n", "kind": "count", "compare": "after < baseline", "text": "gaps"},
        ],
    }]
}


class MeasurementTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.repo = self.tmp / "repo"
        self.repo.mkdir()
        env = {"GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull, "HOME": str(self.tmp)}
        self.git_env = dict(os.environ, **env)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "t@example.com")
        self.git("config", "user.name", "T")
        self.commit_skill("baseline text")
        self.baseline = self.head()
        self.commit_skill("after text, citing #101")
        self.after = self.head()
        evals = self.repo / ".claude/skills/s/evals"
        (evals / "inputs/c1").mkdir(parents=True)
        (evals / "inputs/c1/input.md").write_text("input\n")
        (evals / "inputs/c1/SOURCES.md").write_text("where input.md came from\n")
        (evals / "cases.json").write_text(json.dumps(CASES))
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "cases")
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        fake = self.bin / "claude"
        fake.write_text(FAKE_CLAUDE.replace("#!/usr/bin/env python3", f"#!{sys.executable}"))
        fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
        self.behave()
        self.cache = self.tmp / "cache"
        patches = [
            mock.patch.object(skill_eval, "CACHE", self.cache),
            mock.patch.dict(os.environ, {"PATH": f"{self.bin}{os.pathsep}{os.environ['PATH']}",
                                         "GH_TOKEN": "secret", "CLAUDE_CODE_X": "1",
                                         "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull}),
        ]
        for p in patches:
            p.start()
            self.addCleanup(p.stop)

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.repo, env=self.git_env, check=True,
                              capture_output=True, text=True).stdout

    def head(self):
        return self.git("rev-parse", "HEAD").strip()

    def commit_skill(self, text):
        path = self.repo / ".claude/skills/s/SKILL.md"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text + "\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", text)

    def behave(self, **behaviour):
        behaviour.setdefault("version", VERSION)
        behaviour.setdefault("model", MODEL)
        (self.bin / "behaviour.json").write_text(json.dumps(behaviour))

    def calls(self):
        path = self.bin / "calls.jsonl"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def main(self, *argv):
        out, err = io.StringIO(), io.StringIO()
        cwd = os.getcwd()
        os.chdir(self.repo)
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = skill_eval.main(list(argv))
        finally:
            os.chdir(cwd)
        return code, out.getvalue(), err.getvalue()

    def work(self):
        (path,) = self.cache.iterdir()
        return path

    def test_a_measurement_runs_grades_and_passes(self):
        code, out, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 0, err)
        self.assertIn("### c1 (s): pass", out)
        self.assertIn("cites #101", out)
        self.assertIn("under after", out)
        self.assertEqual(len(self.calls()), 8)
        grading = json.loads((self.work() / "results/c1/after/1/grading.json").read_text())
        self.assertEqual(grading["expectations"][0]["text"], "says met")
        self.assertTrue(grading["expectations"][0]["passed"])
        self.assertEqual(list((self.work() / "transcripts").iterdir()), [])

    def test_a_session_gets_the_flags_and_only_the_allowed_environment(self):
        self.main("--baseline", self.baseline, "--after", self.after)
        for call in self.calls():
            self.assertEqual(call["argv"][0], "-p")
            self.assertEqual(call["argv"][2:], [
                "--safe-mode", "--restricted", "--tools", "Glob,Read,Write",
                "--allowedTools", "Glob,Read,Write", "--no-session-persistence",
                "--model", MODEL, "--effort", "high", "--output-format", "stream-json", "--verbose",
            ])
            extra = [k for k in call["env"] if k not in ("PATH", "HOME", "USER", "LANG")
                     and not k.startswith("LC_") and k not in FAKE_PROCESS_ENV]
            self.assertEqual(extra, [])
            self.assertFalse(Path(call["cwd"]).is_relative_to(self.repo))

    def test_a_run_sees_its_inputs_and_skill_files_and_a_grading_only_outputs(self):
        self.main("--baseline", self.baseline, "--after", self.after)
        runs = [c for c in self.calls() if "expectations.json" not in c["files"]]
        gradings = [c for c in self.calls() if "expectations.json" in c["files"]]
        for call in runs:
            self.assertEqual(call["files"], [".claude/skills/s/SKILL.md", "input.md"])
        for call in gradings:
            self.assertEqual(call["files"], ["expectations.json", "outputs/out.md"])

    def test_it_refuses_uncommitted_eval_files(self):
        (self.repo / ".claude/skills/s/evals/inputs/c1/input.md").write_text("changed\n")
        code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 1)
        self.assertIn("commit the changes", err)
        self.assertEqual(self.calls(), [])

    def test_cases_are_read_from_the_commit_not_the_working_tree(self):
        self.git("update-index", "--assume-unchanged", ".claude/skills/s/evals/inputs/c1/input.md")
        (self.repo / ".claude/skills/s/evals/inputs/c1/input.md").write_text("changed\n")
        self.main("--baseline", self.baseline, "--after", self.after)
        next(c for c in self.calls() if "input.md" in c["files"])
        sessions = self.work() / "sessions"
        contents = {p.read_text() for p in sessions.rglob("input.md")}
        self.assertEqual(contents, {"input\n"})

    def test_a_skill_file_missing_at_one_sha_is_left_out_and_reported(self):
        self.git("rm", "-q", ".claude/skills/s/SKILL.md")
        self.git("commit", "-q", "-m", "gone")
        gone = self.head()
        code, out, err = self.main("--baseline", gone, "--after", self.after)
        self.assertEqual(code, 0, err)
        note = "c1/baseline: left out, not at that SHA: .claude/skills/s/SKILL.md"
        self.assertIn(note, err)
        self.assertIn(note, out)

    def test_an_invalid_session_pauses_and_resume_reruns_it_under_a_fresh_id(self):
        self.behave(hook_on=[2])
        # One at a time, so the fake's second call is one run's alone.
        with mock.patch.object(skill_eval, "WORKERS", 1):
            code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 3)
        self.assertIn("a hook ran", err)
        state = json.loads((self.work() / "state.json").read_text())
        (bad,) = [r for r in state["runs"] if r["status"] == "invalid"]
        self.behave()
        code, out, err = self.main("--resume", str(self.work()))
        self.assertEqual(code, 0, err)
        state = json.loads((self.work() / "state.json").read_text())
        rerun = next(r for r in state["runs"] if r["key"] == bad["key"])
        self.assertEqual(rerun["status"], "valid")
        self.assertNotEqual(rerun["session"], bad["session"])
        self.assertFalse((self.work() / "sessions" / bad["session"]).exists())

    def test_a_usage_limit_starts_no_more_sessions(self):
        self.behave(usage_limit_on=[2])
        with mock.patch.object(skill_eval, "WORKERS", 1):
            code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 3)
        self.assertIn("usage limit", err)
        self.assertEqual(len(self.calls()), 2)

    def test_a_changed_version_stops_the_measurement(self):
        self.behave(session_version="9.9.10")
        code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 1)
        self.assertIn("9.9.10", err)
        self.behave()
        code, _, err = self.main("--resume", str(self.work()))
        self.assertEqual(code, 1)
        self.assertIn("stopped on", err)

    def test_resume_refuses_once_claude_code_has_updated(self):
        self.behave(hook_on=[2])
        with mock.patch.object(skill_eval, "WORKERS", 1):
            code, _, _ = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 3)
        calls = len(self.calls())
        self.behave(version="9.9.10")
        code, _, err = self.main("--resume", str(self.work()))
        self.assertEqual(code, 1)
        self.assertIn("Claude Code is now 9.9.10", err)
        self.assertEqual(len(self.calls()), calls)
        self.behave()
        code, _, err = self.main("--resume", str(self.work()))
        self.assertEqual(code, 0, err)

    def test_a_missing_output_is_a_failed_run_not_an_invalid_one(self):
        self.commit_skill("silent baseline")
        silent = self.head()
        code, out, err = self.main("--baseline", silent, "--after", self.after)
        self.assertEqual(code, 0, err)
        self.assertIn("failed runs (an output missing or empty): after 0, baseline 2", out)

    def test_only_one_runner_works_on_a_measurement(self):
        self.behave(hook_on=[2])
        self.main("--baseline", self.baseline, "--after", self.after)
        holder = skill_eval.Work(self.work())
        holder.lock()
        self.addCleanup(holder.lock_file.close)
        code, _, err = self.main("--resume", str(self.work()))
        self.assertEqual(code, 1)
        self.assertIn("another runner", err)

    def test_a_directory_is_no_file(self):
        self.assertIsNone(skill_eval.show(self.head(), ".claude/skills/s", self.repo))
        self.assertIsNotNone(skill_eval.show(self.head(), ".claude/skills/s/SKILL.md", self.repo))

    def test_a_skill_file_missing_at_both_shas_is_refused(self):
        cases = json.loads((self.repo / ".claude/skills/s/evals/cases.json").read_text())
        cases["cases"][0]["skill_files"].append(".claude/skills/s/SKIL.md")
        (self.repo / ".claude/skills/s/evals/cases.json").write_text(json.dumps(cases))
        self.git("commit", "-qam", "typo")
        code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 1)
        self.assertIn("SKIL.md", err)
        self.assertEqual(self.calls(), [])

    def test_case_ids_go_only_with_a_new_measurement(self):
        for mode in ("--resume", "--clean"):
            err = io.StringIO()
            with contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as stopped:
                skill_eval.main([mode, str(self.cache / "x"), "c1"])
            self.assertEqual(stopped.exception.code, 2)

    def test_clean_removes_a_start_cut_short(self):
        cut = self.cache / "20260101-000000-aaaaaaaa-bbbbbbbb"
        cut.mkdir(parents=True)
        (cut / "lock").touch()
        self.assertEqual(self.main("--clean", str(cut))[0], 0)
        self.assertFalse(cut.exists())

    def test_a_negative_non_finite_or_oversized_count_is_malformed(self):
        for value in (float("nan"), float("inf"), -1, 10 ** 400):
            shutil.rmtree(self.cache, ignore_errors=True)
            (self.bin / "calls.jsonl").unlink(missing_ok=True)
            self.behave(count_on={"6": value})
            with mock.patch.object(skill_eval, "WORKERS", 1):
                code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
            self.assertEqual(code, 3, (value, err))
            self.assertIn("verdicts.json", err)

    def test_clean_removes_only_a_measurement(self):
        self.main("--baseline", self.baseline, "--after", self.after)
        code, _, err = self.main("--clean", str(self.tmp))
        self.assertEqual(code, 1)
        self.assertEqual(self.main("--clean", str(self.work()))[0], 0)
        self.assertEqual(list(self.cache.iterdir()), [])

    def test_clean_refuses_a_measurement_a_runner_holds(self):
        self.main("--baseline", self.baseline, "--after", self.after)
        holder = skill_eval.Work(self.work())
        holder.lock()
        self.addCleanup(holder.lock_file.close)
        code, _, err = self.main("--clean", str(self.work()))
        self.assertEqual(code, 1)
        self.assertIn("another runner", err)
        self.assertTrue(self.work().exists())

    def test_the_model_and_effort_are_pinned_not_chosen(self):
        for flag, value in (("--model", "opus"), ("--effort", "low")):
            err = io.StringIO()
            with contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as stopped:
                skill_eval.main(["--baseline", self.baseline, "--after", self.after, flag, value])
            self.assertEqual(stopped.exception.code, 2)
            self.assertIn(f"unrecognized arguments: {flag}", err.getvalue())
        self.assertEqual(self.calls(), [])
        code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 0, err)
        measurement = json.loads((self.work() / "measurement.json").read_text())
        self.assertEqual((measurement["model"], measurement["effort"]), (MODEL, skill_eval.EFFORT))

    def test_resuming_a_start_cut_short_refuses(self):
        code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 0, err)
        (self.work() / "state.json").unlink()
        code, _, err = self.main("--resume", str(self.work()))
        self.assertEqual(code, 1)
        self.assertIn("no state.json", err)

    def test_resume_refuses_a_directory_with_no_measurement(self):
        empty = self.cache / "20260101-000000-aaaaaaaa-bbbbbbbb"
        empty.mkdir(parents=True)
        for path in (empty, self.tmp / "typo"):
            code, _, err = self.main("--resume", str(path))
            self.assertEqual(code, 1)
            self.assertIn("holds no measurement", err)
        self.assertEqual(list(empty.iterdir()), [])

    def test_a_session_still_running_at_the_timeout_is_invalid(self):
        self.behave(sleep_on=[1])
        with mock.patch.object(skill_eval, "WORKERS", 1), mock.patch.object(skill_eval, "SESSION_TIMEOUT", 1):
            code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 3)
        self.assertIn("timed out", err)

    def test_an_interrupt_before_the_state_is_read_is_no_pause(self):
        self.behave(hook_on=[2])
        self.main("--baseline", self.baseline, "--after", self.after)
        with mock.patch.object(skill_eval.Work, "lock", side_effect=KeyboardInterrupt), \
                self.assertRaises(KeyboardInterrupt):
            self.main("--resume", str(self.work()))

    def test_an_interrupt_after_a_stop_for_good_is_still_a_stop(self):
        self.behave(models={"1": "claude-other-1"})

        real = skill_eval.measure

        def measure_then_interrupt(work):
            real(work)
            raise KeyboardInterrupt

        with mock.patch.object(skill_eval, "WORKERS", 1), \
                mock.patch.object(skill_eval, "measure", measure_then_interrupt):
            code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 1)
        self.assertIn("Stopped: Claude Code", err)

    def test_an_interrupt_pauses_it(self):
        with mock.patch.object(skill_eval, "measure", side_effect=KeyboardInterrupt):
            code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 3)
        self.assertIn("Paused: interrupted", err)
        self.assertIn("--resume", err)

    def test_a_changed_model_stops_the_measurement(self):
        self.behave(models={"3": "claude-other-1"})
        with mock.patch.object(skill_eval, "WORKERS", 1):
            code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 1)
        self.assertIn("claude-other-1", err)
        self.assertEqual(len(self.calls()), 3)

    def test_a_skill_file_gone_since_the_start_refuses_on_resume(self):
        self.behave(hook_on=[2])
        with mock.patch.object(skill_eval, "WORKERS", 1):
            self.main("--baseline", self.baseline, "--after", self.after)
        path = self.work() / "measurement.json"
        m = json.loads(path.read_text())
        m["after"]["sha"] = "0" * 40
        path.write_text(json.dumps(m))
        self.behave()
        code, _, err = self.main("--resume", str(self.work()))
        self.assertEqual(code, 1)
        self.assertIn("SKILL.md", err)

    def test_no_result_names_a_condition_until_every_grading_is_valid(self):
        self.behave(bad_verdicts_on=[6])
        with mock.patch.object(skill_eval, "WORKERS", 1):
            code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 3)
        self.assertIn("verdicts.json", err)
        self.assertFalse((self.work() / "results").exists())
        self.behave()
        code, out, err = self.main("--resume", str(self.work()))
        self.assertEqual(code, 0, err)
        self.assertTrue((self.work() / "results/c1/after/1/grading.json").exists())

    def test_a_malformed_case_is_refused_by_name(self):
        (self.repo / ".claude/skills/s/evals/cases.json").write_text('{"cases": [{"prompt": "p"}]}')
        self.git("commit", "-q", "-am", "no id")
        code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 1)
        self.assertIn(".claude/skills/s/evals/cases.json", err)

    def test_a_malformed_cases_file_is_refused_by_name(self):
        (self.repo / ".claude/skills/s/evals/cases.json").write_text("{")
        self.git("commit", "-q", "-am", "broken")
        code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 1)
        self.assertIn(".claude/skills/s/evals/cases.json", err)

    def test_no_claude_on_path_is_refused(self):
        (self.bin / "claude").unlink()
        only_git = self.tmp / "only-git"
        only_git.mkdir()
        (only_git / "git").symlink_to(shutil.which("git") or "/usr/bin/git")
        with mock.patch.dict(os.environ, {"PATH": str(only_git)}):
            code, _, err = self.main("--baseline", self.baseline, "--after", self.after)
        self.assertEqual(code, 1)
        self.assertIn("claude --version", err)


if __name__ == "__main__":
    unittest.main()
