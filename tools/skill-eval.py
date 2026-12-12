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

"""Measures a change to a design-review skill against committed cases.

    uv run tools/skill-eval.py --baseline REF --after REF [CASE ...]
    uv run tools/skill-eval.py --resume WORK
    uv run tools/skill-eval.py --clean WORK

Replays each case under the skill text at --baseline and at --after, in
isolated `claude -p` sessions, grades every run blind in a session of its
own, and prints each case's result: pass, fail or inconclusive. Every
session is billed; `agents/skill-evals.md` is the runbook, and says what a
measurement costs and where its summary goes.

Cases are `.claude/skills/<skill>/evals/cases.json`, their inputs
`.claude/skills/<skill>/evals/inputs/<case>/`, all read from the commit
`HEAD` names when the measurement starts; the script refuses to start
while any of them has uncommitted changes. --baseline, --after and that
commit are resolved to SHAs once, and written to the measurement's
`measurement.json`, so a ref that moves later changes nothing.

A measurement lives in its own directory under `~/.cache/ratect-skill-eval/`
(WORK), outside any repository. It pauses, leaving WORK to --resume, and
stops for good, as the runbook says; --resume re-runs each session with no
valid result under a fresh id, and only one runner works on WORK at a time.
Every session runs on the MODEL and EFFORT below as they were when its
measurement started, recorded in `measurement.json` (D5, G9).

Exits 0 when every case has a result, 3 when the measurement is paused for
--resume, 1 on a refusal or when it stops for good, and 2 on a usage error.

ratect#983's design record (D3-D10) is the specification: how a session
is isolated (D5), which sessions count (D6), how grading stays blind (D7)
and how a case passes (D8).
"""

import sys

# Before any other import: the PEP 723 header above is what `uv run` reads,
# and this is what a plain `python3` older than it meets instead.
if sys.version_info < (3, 11):
    sys.exit(
        "tools/skill-eval.py needs Python 3.11 or later, and this is %d.%d. "
        "Run it as `uv run tools/skill-eval.py`, which fetches one." % sys.version_info[:2]
    )

import argparse
import concurrent.futures
import datetime
import json
import math
import os
import re
import shutil
import statistics
import subprocess
import threading
import uuid
from pathlib import Path

CACHE = Path.home() / ".cache" / "ratect-skill-eval"
EVALS = ".claude/skills/{skill}/evals"
CASES_FILE = re.compile(r"\.claude/skills/([^/]+)/evals/cases\.json")
CONDITIONS = ("baseline", "after")
TOOLS = ["Glob", "Read", "Write"]
TOOL_LIST = ",".join(TOOLS)
MODEL = "claude-opus-5-5"
EFFORT = "high"
WORKERS = 3
RUNS = 5
SESSION_TIMEOUT = 45 * 60
COMPARISONS = {
    "after < baseline": lambda a, b: a < b,
    "after <= baseline": lambda a, b: a <= b,
    "after > baseline": lambda a, b: a > b,
    "after >= baseline": lambda a, b: a >= b,
}

# Only these reach a session: nothing that authenticates elsewhere
# (`GH_TOKEN`, `ANTHROPIC_API_KEY`) or configures Claude Code (`CLAUDE_CODE_*`).
ENV_ALLOWED = ("PATH", "HOME", "USER", "LANG")

UNAVAILABLE = (
    "Skills from plugins, and any other skill the skill text names but this "
    "directory doesn't hold, are unavailable in this session. Use only the "
    "files in this directory, and write your output files here.\n\n"
)

GRADING_PROMPT = """\
You are grading one run's output against fixed expectations. Read
`expectations.json` and every file under `outputs/` in this directory.
Judge each expectation from the outputs alone.

For a `check`, decide whether the outputs meet it: `"passed": true` or
`false`. For a `count`, count what it asks for in the outputs: `"value"`,
a number (0 when there is none). Give every verdict `"evidence"`: a short
quote from the outputs, or a sentence saying why, when nothing can be
quoted (an absence, or a count of 0).

Write `verdicts.json` in this directory, and nothing else:

{"verdicts": [{"id": "<expectation id>", "passed": true, "evidence": "..."},
              {"id": "<expectation id>", "value": 3, "evidence": "..."}]}

with exactly one verdict for each expectation in `expectations.json`.
"""


class Refusal(Exception):
    """A reason not to start, or to stop, printed as given."""


def git(*args, cwd=None):
    result = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise Refusal(f"git {' '.join(args)}: {result.stderr.strip()}")
    return result.stdout


def resolve(ref, cwd=None):
    out = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", "--end-of-options", f"{ref}^{{commit}}"],
        cwd=cwd, capture_output=True, text=True, check=False,
    )
    sha = out.stdout.strip()
    if out.returncode != 0 or not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", sha):
        raise Refusal(f"{ref!r} names no commit")
    return sha


def show(sha, path, cwd=None):
    """`path`'s bytes at `sha`, or None where no file is there (a directory included)."""
    result = subprocess.run(["git", "cat-file", "blob", f"{sha}:{path}"], cwd=cwd, capture_output=True, check=False)
    return result.stdout if result.returncode == 0 else None


# --- Cases ------------------------------------------------------------------


def read_cases(sha, cwd=None):
    """Every case at `sha`, by id, each carrying its skill's name."""
    cases = {}
    for path in git("ls-tree", "-r", "--name-only", sha, "--", ".claude/skills", cwd=cwd).splitlines():
        match = CASES_FILE.fullmatch(path)
        if not match:
            continue
        try:
            data = json.loads(show(sha, path, cwd=cwd) or b"")
            listed = list(data["cases"])
        except (ValueError, KeyError, TypeError) as error:
            raise Refusal(f"{path} at {sha} isn't a cases file: {error}")
        for case in listed:
            try:
                check_case(case)
            except Refusal as refusal:
                raise Refusal(f"{path} at {sha}: {refusal}")
            if case["id"] in cases:
                raise Refusal(f"case id {case['id']!r} is used twice")
            cases[case["id"]] = dict(case, skill=match.group(1))
    return cases


# One path component: a name, never empty, `.` or `..`.
NAME = re.compile(r"[A-Za-z0-9._-]+")


def check_case(case):
    """Refuses a case this script can't run as D9 defines it.

    The runner's parser is what defines `cases.json` (#983's M3), so every field
    it reads is checked here, before any session is billed: a case that got
    past it could pass with no evidence, or fail only once its sessions ran.
    """
    if not isinstance(case, dict):
        raise Refusal("a case isn't an object")
    where = f"case {case.get('id')!r}"

    def need(ok, problem):
        if not ok:
            raise Refusal(f"{where}: {problem}")

    def whole(value):
        return isinstance(value, int) and not isinstance(value, bool)

    def relative(path):
        parts = path.split("/") if isinstance(path, str) else [""]
        return all(NAME.fullmatch(p) and p not in (".", "..") for p in parts)

    for key in ("id", "ticket", "prompt", "expected_output", "files", "expectations", "skill_files", "outputs"):
        need(key in case, f"has no {key!r}")
    need(isinstance(case["id"], str) and relative(case["id"]) and "/" not in case["id"],
         "an id names one directory")
    need(isinstance(case["prompt"], str) and isinstance(case["expected_output"], str),
         "prompt and expected_output are text")
    need(whole(case["ticket"]) and case["ticket"] >= 1, "a ticket is an issue number")
    runs = runs_of(case)
    need(whole(runs) and runs >= 1, "runs is a count of at least 1")
    given = case.get("pass", {})
    need(isinstance(given, dict) and set(given) <= {"after_at_least", "baseline_at_most"}
         and all(whole(v) for v in given.values())
         and 1 <= given.get("after_at_least", 1) <= runs and 0 <= given.get("baseline_at_most", 0) < runs,
         "pass takes after_at_least (1 to runs) and baseline_at_most (0 to runs - 1)")
    after_bar, baseline_bar = bars(case)
    need(baseline_bar < after_bar, "pass's baseline bar must be below its after bar, or no change shows")
    for field in ("files", "skill_files", "outputs"):
        need(isinstance(case[field], list), f"{field!r} isn't a list")
        for path in case[field]:
            need(relative(path), f"{field} entry {path!r} isn't a path inside the session directory")
    # Folded, since macOS's file system takes `Out.md` and `out.md` for one file.
    need("sources.md" not in {f.casefold() for f in case["files"]},
         "lists SOURCES.md, which is never copied into a session")
    paths = [p.casefold() for p in case["files"] + case["skill_files"] + case["outputs"]]
    for path in paths:
        parts = path.split("/")
        clash = paths.count(path) > 1 or any("/".join(parts[:n]) in paths for n in range(1, len(parts)))
        need(not clash, f"{path!r} lands on a file another of its paths names")
    need(case["outputs"], "names no output, so no run could fail")
    need(isinstance(case["expectations"], list) and all(isinstance(e, dict) for e in case["expectations"]),
         "expectations is a list of objects")
    need(case["expectations"], "has no expectation, so it would pass on nothing")
    need(case["skill_files"], "names no skill file, so both conditions would run the same sessions")
    ids = [e.get("id") for e in case["expectations"]]
    need(all(isinstance(i, str) for i in ids) and len(set(ids)) == len(ids), "every expectation needs its own id")
    for e in case["expectations"]:
        need(isinstance(e.get("text"), str), f"expectation {e['id']!r} has no text")
        if e.get("kind") == "check":
            need(e.get("role") in ("discriminating", "sanity"),
                 f"check {e['id']!r} is neither discriminating nor sanity")
        elif e.get("kind") == "count":
            need(e.get("compare") in COMPARISONS,
                 f"count {e['id']!r} compares with none of {', '.join(COMPARISONS)}")
        else:
            need(False, f"expectation {e['id']!r} is neither a check nor a count")
    need(any(e["role"] == "discriminating" if e["kind"] == "check"
             else e["compare"] in ("after < baseline", "after > baseline")
             for e in case["expectations"]),
         "has no discriminating check and no strict count, so it can't tell the conditions apart "
         "and passes a change that does nothing")


def runs_of(case):
    return case.get("runs", RUNS)


def bars(case):
    """(after at least, baseline at most): D8's 4 of 5 and 1 of 5, scaled."""
    runs = runs_of(case)
    given = case.get("pass", {})
    return (
        given.get("after_at_least", math.ceil(runs * 4 / 5)),
        given.get("baseline_at_most", math.floor(runs / 5)),
    )


def cites(text, ticket):
    return re.search(rf"(?<![\w/#])(?:(?:or1can/)?ratect)?#{ticket}\b|github\.com/or1can/ratect/issues/{ticket}\b",
                     text) is not None


def evals_dirty(cwd=None):
    out = git("status", "--porcelain", "--untracked-files=all", "--", ":(glob).claude/skills/*/evals/**", cwd=cwd)
    return out.strip()


# --- Transcripts ------------------------------------------------------------


def classify(transcript, stderr=""):
    """D6's verdict on one session's stream-json transcript.

    Returns a dict: `valid`, `reason` (why not, when invalid), `usage_limit`,
    and the `version` and `model` the session's init message reported.
    """
    found = {"valid": False, "reason": None, "usage_limit": usage_limited(stderr), "version": None, "model": None}
    messages = []
    for n, line in enumerate(transcript.splitlines(), 1):
        if not line.strip():
            continue
        try:
            messages.append(json.loads(line))
        except json.JSONDecodeError:
            found["reason"] = f"line {n} doesn't parse"
            return found
    if any(not isinstance(m, dict) for m in messages):
        found["reason"] = "a line isn't a message"
        return found
    for m in messages:
        if str(m.get("type", "")).startswith("hook_") or str(m.get("subtype", "")).startswith("hook_"):
            found["reason"] = "a hook ran"
            return found
    inits = [m for m in messages if m.get("type") == "system" and m.get("subtype") == "init"]
    if not inits:
        found["reason"] = "no init message"
        return found
    init = inits[0]
    found["version"] = init.get("claude_code_version")
    found["model"] = init.get("model")
    if sorted(init.get("tools") or []) != TOOLS:
        found["reason"] = f"tools were {sorted(init.get('tools') or [])}, not {TOOLS}"
        return found
    if init.get("mcp_servers"):
        found["reason"] = "an MCP server was configured"
        return found
    if init.get("apiKeySource") != "none":
        found["reason"] = f"apiKeySource was {init.get('apiKeySource')!r}, not 'none'"
        return found
    last = messages[-1]
    if last.get("type") != "result":
        found["reason"] = "the transcript doesn't end in a result"
        return found
    if last.get("subtype") != "success" or last.get("is_error"):
        found["reason"] = f"the result was {last.get('subtype')!r}" + (" (an error)" if last.get("is_error") else "")
        found["usage_limit"] |= (
            last.get("api_error_status") == 429
            or usage_limited(str(last.get("result", "")))
        )
        return found
    found.update(valid=True, usage_limit=False)
    return found


def usage_limited(text):
    return re.search(r"usage limit|rate[ _]limit|limit reached|API Error: 429\b", text, re.IGNORECASE) is not None


# --- A measurement on disk --------------------------------------------------


class Work:
    """WORK: `measurement.json`, `state.json`, and the sessions' directories."""

    def __init__(self, path):
        self.path = Path(path)
        self.lock_file = None
        self.state_lock = threading.RLock()

    @property
    def sessions(self):
        return self.path / "sessions"

    @property
    def transcripts(self):
        return self.path / "transcripts"

    @property
    def results(self):
        return self.path / "results"

    def lock(self):
        """Holds WORK for this runner alone, until the process exits."""
        import fcntl

        self.lock_file = open(self.path / "lock", "w")
        try:
            fcntl.flock(self.lock_file, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Refusal(f"another runner is working on {self.path}")

    def load(self):
        self.measurement = json.loads((self.path / "measurement.json").read_text())
        self.state = json.loads((self.path / "state.json").read_text())

    def update(self, item, **fields):
        """Changes one run's or grading's entry and saves, so no save reads it half-changed."""
        with self.state_lock:
            item.update(fields)
            self.save()

    def save(self):
        with self.state_lock:
            tmp = self.path / "state.json.tmp"
            tmp.write_text(json.dumps(self.state, indent=2))
            tmp.replace(self.path / "state.json")


def fresh_id():
    return uuid.uuid4().hex[:12]


def plan(cases):
    """Every run of every case, conditions interleaved run by run."""
    runs = []
    for index in range(max(runs_of(c) for c in cases.values())):
        for case in cases.values():
            if index < runs_of(case):
                for condition in CONDITIONS:
                    runs.append({"key": f"{case['id']}/{condition}/{index + 1}", "case": case["id"],
                                 "condition": condition, "session": fresh_id(), "status": "planned",
                                 "reason": None})
    return runs


def start(args, cwd=None):
    """A new measurement's WORK, with its refs resolved and its plan written."""
    dirty = evals_dirty(cwd)
    if dirty:
        raise Refusal("commit the changes under .claude/skills/*/evals/ first:\n" + dirty)
    evals_sha = resolve("HEAD", cwd)
    shas = {"baseline": resolve(args.baseline, cwd), "after": resolve(args.after, cwd)}
    cases = read_cases(evals_sha, cwd)
    if not cases:
        raise Refusal(f"no cases at {evals_sha}")
    if args.cases:
        unknown = [c for c in args.cases if c not in cases]
        if unknown:
            raise Refusal(f"no case {', '.join(map(repr, unknown))}; there are {', '.join(cases)}")
        cases = {c: cases[c] for c in args.cases}
    missing = {}
    for case in cases.values():
        for name in case["files"]:
            if show(evals_sha, f"{EVALS.format(skill=case['skill'])}/inputs/{case['id']}/{name}", cwd) is None:
                raise Refusal(f"case {case['id']!r}: input {name!r} isn't at {evals_sha}")
        for condition, sha in shas.items():
            gone = [p for p in case["skill_files"] if show(sha, p, cwd) is None]
            if gone:
                missing[f"{case['id']}/{condition}"] = gone
        nowhere = set(missing.get(f"{case['id']}/baseline", [])) & set(missing.get(f"{case['id']}/after", []))
        if nowhere:
            raise Refusal(f"case {case['id']!r}: skill file {', '.join(sorted(nowhere))} is at neither SHA")
    version = claude_version()
    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    work = Work(CACHE / f"{stamp}-{shas['baseline'][:8]}-{shas['after'][:8]}")
    try:
        work.path.mkdir(parents=True)
    except FileExistsError:
        raise Refusal(f"{work.path} already exists: a measurement of the same commits started this second")
    work.lock()
    measurement = {
        "baseline": {"ref": args.baseline, "sha": shas["baseline"]},
        "after": {"ref": args.after, "sha": shas["after"]},
        "evals": evals_sha,
        "claude_code_version": version,
        "model": MODEL,
        "effort": EFFORT,
        "cases": cases,
        "missing_skill_files": missing,
        "repo": str(Path(cwd or ".").resolve()),
    }
    (work.path / "measurement.json").write_text(json.dumps(measurement, indent=2))
    work.state = {"runs": plan(cases), "gradings": {}}
    work.measurement = measurement
    work.save()
    return work


def claude_version():
    try:
        out = subprocess.run(["claude", "--version"], capture_output=True, text=True, check=False)
    except OSError:
        raise Refusal("`claude --version` failed: is Claude Code on PATH?")
    match = re.match(r"\s*(\S+)", out.stdout)
    if out.returncode != 0 or not match:
        raise Refusal("`claude --version` failed")
    return match.group(1)


# --- Sessions ---------------------------------------------------------------


def materialise_run(work, run):
    """The run's directory: its case's files, and the skill files at its SHA."""
    m = work.measurement
    case = m["cases"][run["case"]]
    root = work.sessions / run["session"]
    root.mkdir(parents=True)
    inputs = f"{EVALS.format(skill=case['skill'])}/inputs/{case['id']}"
    left_out = m["missing_skill_files"].get(f"{case['id']}/{run['condition']}", [])
    sha = m[run["condition"]]["sha"]
    wanted = [(m["evals"], f"{inputs}/{name}", name) for name in case["files"]]
    wanted += [(sha, path, path) for path in case["skill_files"] if path not in left_out]
    for at, path, name in wanted:
        content = show(at, path, m["repo"])
        if content is None:
            raise Refusal(f"{path} can't be read at {at} any more: start a new measurement")
        write(root / name, content)
    return root, UNAVAILABLE + case["prompt"]


def materialise_grading(work, run, grading_id):
    """A grading's directory: the run's outputs, and its case's expectations."""
    case = work.measurement["cases"][run["case"]]
    source = work.sessions / run["session"]
    root = work.sessions / grading_id
    for name in case["outputs"]:
        write(root / "outputs" / name, (source / name).read_bytes())
    expectations = [{k: e[k] for k in ("id", "kind", "text") if k in e} for e in case["expectations"]]
    (root / "expectations.json").write_text(json.dumps({"expectations": expectations}, indent=2))
    return root, GRADING_PROMPT


def write(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(content)


def session(work, session_id, cwd, prompt):
    """Runs one `claude -p`, classifies its transcript, and deletes it."""
    m = work.measurement
    work.transcripts.mkdir(exist_ok=True)
    out_path = work.transcripts / f"{session_id}.jsonl"
    err_path = work.transcripts / f"{session_id}.err"
    env = {k: v for k, v in os.environ.items() if k in ENV_ALLOWED or k.startswith("LC_")}
    command = [
        "claude", "-p", prompt,
        "--safe-mode", "--restricted",
        "--tools", TOOL_LIST,
        "--allowedTools", TOOL_LIST,
        "--no-session-persistence",
        "--model", m["model"], "--effort", m["effort"],
        "--output-format", "stream-json", "--verbose",
    ]
    with open(out_path, "wb") as out, open(err_path, "wb") as err:
        try:
            subprocess.run(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=err,
                           timeout=SESSION_TIMEOUT, check=False)
            timed_out = False
        except subprocess.TimeoutExpired:
            timed_out = True
    verdict = classify(out_path.read_text(errors="replace"), err_path.read_text(errors="replace"))
    out_path.unlink()
    err_path.unlink()
    if timed_out:
        verdict.update(valid=False, reason="timed out")
    if verdict["valid"] and (verdict["version"], verdict["model"]) != (m["claude_code_version"], m["model"]):
        verdict.update(valid=False, version_changed=True,
                       reason=f"Claude Code {verdict['version']} with {verdict['model']}, not "
                              f"{m['claude_code_version']} with {m['model']}")
    return verdict


def outputs_present(work, run):
    case = work.measurement["cases"][run["case"]]
    root = work.sessions / run["session"]
    return all((root / n).is_file() and (root / n).stat().st_size > 0 for n in case["outputs"])


def counted(value):
    """Whether a grader's count is a number, not negative, and finite as a float."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return False
    try:
        return math.isfinite(float(value)) and value >= 0
    except OverflowError:
        return False


def read_verdicts(work, run, grading_id):
    """The grading's verdicts by expectation id, or None if they're malformed."""
    case = work.measurement["cases"][run["case"]]
    try:
        data = json.loads((work.sessions / grading_id / "verdicts.json").read_text())
        given = {v["id"]: v for v in data["verdicts"]}
    except (OSError, ValueError, KeyError, TypeError):
        return None
    if len(given) != len(data["verdicts"]) or set(given) != {e["id"] for e in case["expectations"]}:
        return None
    for e in case["expectations"]:
        v = given[e["id"]]
        if not isinstance(v.get("evidence"), str):
            return None
        if e["kind"] == "check" and not isinstance(v.get("passed"), bool):
            return None
        if e["kind"] == "count" and not counted(v.get("value")):
            return None
    return given


class Pool:
    """Runs sessions three at a time, and starts no more once one stops it."""

    def __init__(self, work):
        self.work = work
        self.stop = threading.Event()
        self.stop_reason = None

    def run(self, jobs):
        pool = concurrent.futures.ThreadPoolExecutor(WORKERS)
        try:
            for future in [pool.submit(self._guarded, job) for job in jobs]:
                future.result()
        except BaseException:
            # Ctrl-C, or a refusal in a job: start no queued session, and let
            # the running ones end before WORK's lock is let go.
            self.halt("interrupted")
            while True:
                try:
                    pool.shutdown(cancel_futures=True)
                    break
                except KeyboardInterrupt:
                    # WORK's lock is let go only once no session is running.
                    continue
            raise
        pool.shutdown()

    def _guarded(self, job):
        if self.stop.is_set():
            return
        try:
            verdict = job()
        except BaseException:
            self.halt("interrupted")
            raise
        if verdict and verdict.get("usage_limit"):
            self.halt("a session reported the usage limit")
        if verdict and verdict.get("version_changed"):
            # Final: a session under another version or model can't count,
            # so `--resume` refuses rather than re-running into it (D6).
            with self.work.state_lock:
                self.work.state["changed"] = verdict["reason"]
                self.work.save()
            self.halt(verdict["reason"])

    def halt(self, reason):
        self.stop_reason = self.stop_reason or reason
        self.stop.set()


def run_job(work, run):
    def job():
        root, prompt = materialise_run(work, run)
        verdict = session(work, run["session"], root, prompt)
        if not verdict["valid"]:
            work.update(run, status="invalid", reason=verdict["reason"])
        elif outputs_present(work, run):
            work.update(run, status="valid", reason=None)
        else:
            work.update(run, status="failed", reason="an output is missing or empty")
        return verdict
    return job


def grading_job(work, run):
    def job():
        grading = work.state["gradings"][run["key"]]
        root, prompt = materialise_grading(work, run, grading["session"])
        verdict = session(work, grading["session"], root, prompt)
        verdicts = read_verdicts(work, run, grading["session"]) if verdict["valid"] else None
        if verdicts is None:
            work.update(grading, status="invalid", reason=verdict["reason"] or "verdicts.json is missing or malformed")
        else:
            # Kept in state.json, which only the runner reads, until
            # `results` writes every condition's grading.json at once (D7).
            work.update(grading, status="valid", reason=None, verdicts=verdicts)
        return verdict
    return job


def write_grading(work, run, verdicts):
    """`grading.json` in skill-creator's `expectations` schema, outside every session."""
    case = work.measurement["cases"][run["case"]]
    rows = []
    for e in case["expectations"]:
        v = verdicts[e["id"]]
        row = {"id": e["id"], "text": e["text"], "evidence": v["evidence"]}
        row["passed"] = v["passed"] if e["kind"] == "check" else None
        if e["kind"] == "count":
            row["value"] = v["value"]
        rows.append(row)
    path = work.results / run["key"] / "grading.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"expectations": rows}, indent=2))


def resume(work):
    """Puts each session with no valid result back to planned, under a fresh id."""
    for run in work.state["runs"]:
        if run["status"] not in ("valid", "failed"):
            clear(work, run["session"])
            work.update(run, session=fresh_id(), status="planned", reason=None)
    for grading in work.state["gradings"].values():
        if grading["status"] != "valid":
            clear(work, grading["session"])
            work.update(grading, session=fresh_id(), status="planned", reason=None)
    for leftover in work.transcripts.glob("*") if work.transcripts.exists() else ():
        leftover.unlink()
    work.save()


def clear(work, session_id):
    shutil.rmtree(work.sessions / session_id, ignore_errors=True)


def measure(work):
    """Runs what's planned; returns None when paused, else each case's result."""
    pool = Pool(work)
    pending = [r for r in work.state["runs"] if r["status"] == "planned"]
    pool.run([run_job(work, r) for r in pending])
    if pool.stop.is_set() or any(r["status"] not in ("valid", "failed") for r in work.state["runs"]):
        return paused(work, pool.stop_reason)
    for run in work.state["runs"]:
        if run["status"] == "valid" and run["key"] not in work.state["gradings"]:
            work.state["gradings"][run["key"]] = {"session": fresh_id(), "status": "planned", "reason": None}
    work.save()
    by_key = {r["key"]: r for r in work.state["runs"]}
    pending = [by_key[k] for k, g in work.state["gradings"].items() if g["status"] == "planned"]
    pool.run([grading_job(work, r) for r in pending])
    if pool.stop.is_set() or any(g["status"] != "valid" for g in work.state["gradings"].values()):
        return paused(work, pool.stop_reason)
    return results(work)


def paused(work, reason):
    if work.state.get("changed"):
        print(f"Stopped: {work.state['changed']}.", file=sys.stderr)
    else:
        print(f"Paused: {reason}." if reason else "Paused.", file=sys.stderr)
    for item in work.state["runs"] + list(work.state["gradings"].values()):
        if item["status"] == "invalid":
            print(f"  {item.get('key', 'grading')}: invalid, {item['reason']}", file=sys.stderr)
    if work.state.get("changed"):
        print("It can't be resumed: start a new measurement.", file=sys.stderr)
    else:
        print(f"Resume with: uv run tools/skill-eval.py --resume {work.path}", file=sys.stderr)
    return None


# --- Results ----------------------------------------------------------------


def case_result(case, graded):
    """D8's verdict on one case.

    `graded` maps each condition to a list, one entry per run: the run's
    verdicts by expectation id, or None for a failed run (an output missing
    or empty), which meets no check and gives no count.
    """
    after_bar, baseline_bar = bars(case)
    lines, passes, after_met_any = [], True, False
    discriminating = [e for e in case["expectations"] if e["kind"] == "check" and e["role"] == "discriminating"]
    for e in case["expectations"]:
        if e["kind"] == "check":
            met = {c: sum(1 for v in graded[c] if v and v[e["id"]]["passed"]) for c in CONDITIONS}
            total = {c: len(graded[c]) for c in CONDITIONS}
            if e["role"] == "discriminating":
                ok = met["after"] >= after_bar and met["baseline"] <= baseline_bar
                after_met_any |= met["after"] >= after_bar
                bar = f"after ≥ {after_bar}, baseline ≤ {baseline_bar}"
            else:
                ok = met["after"] == total["after"] and met["baseline"] == total["baseline"]
                bar = "every run"
            lines.append(f"- {e['id']} ({e['role']}): after {met['after']}/{total['after']}, "
                         f"baseline {met['baseline']}/{total['baseline']} [{bar}] {'met' if ok else 'not met'}")
        else:
            values = {c: [v[e["id"]]["value"] for v in graded[c] if v] for c in CONDITIONS}
            medians = {c: statistics.median(values[c]) if values[c] else None for c in CONDITIONS}
            # A failed run gives no value, and a median of the rest would
            # hide it, so a count with one is unmet (#983's G4).
            complete = all(None not in graded[c] for c in CONDITIONS)
            ok = complete and None not in medians.values() and COMPARISONS[e["compare"]](
                medians["after"], medians["baseline"])
            lines.append(f"- {e['id']} (count): after {values['after']} median {medians['after']}, "
                         f"baseline {values['baseline']} median {medians['baseline']} "
                         f"[{e['compare']}] {'met' if ok else 'not met'}")
        passes &= ok
    if passes:
        verdict = "pass"
    elif discriminating and not after_met_any:
        verdict = "fail"
    else:
        verdict = "inconclusive"
    failed = {c: sum(1 for v in graded[c] if v is None) for c in CONDITIONS}
    if any(failed.values()):
        lines.append(f"- failed runs (an output missing or empty): after {failed['after']}, "
                     f"baseline {failed['baseline']}")
    return verdict, lines


def results(work):
    """Un-blinds the gradings, and returns the printed summary."""
    m = work.measurement
    out = [
        "## Skill eval",
        "",
        f"- Baseline: `{m['baseline']['ref']}` = {m['baseline']['sha']}",
        f"- After: `{m['after']['ref']}` = {m['after']['sha']}",
        f"- Cases read at {m['evals']}",
        f"- Claude Code {m['claude_code_version']}, {m['model']}, effort {m['effort']}",
    ]
    for key, paths in m["missing_skill_files"].items():
        out.append(f"- {key}: left out, not at that SHA: {', '.join(paths)}")
    for case in m["cases"].values():
        graded = {c: [] for c in CONDITIONS}
        for run in work.state["runs"]:
            if run["case"] != case["id"]:
                continue
            if run["status"] == "failed":
                graded[run["condition"]].append(None)
            else:
                verdicts = work.state["gradings"][run["key"]]["verdicts"]
                write_grading(work, run, verdicts)
                graded[run["condition"]].append(verdicts)
        verdict, lines = case_result(case, graded)
        out += ["", f"### {case['id']} ({case['skill']}): {verdict}", ""] + lines
        citing = [c for c in CONDITIONS if any(
            cites((show(m[c]["sha"], p, m["repo"]) or b"").decode(errors="replace"), case["ticket"])
            for p in case["skill_files"])]
        if citing:
            out.append(f"- Flag: the skill text under {' and '.join(citing)} cites #{case['ticket']}, "
                       "this case's own ticket, so an example there may carry the answer.")
    return "\n".join(out) + "\n"


# --- Entry point ------------------------------------------------------------


def main(argv=None):
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0])
    parser.add_argument("cases", nargs="*", help="case ids to run (default: every case)")
    parser.add_argument("--baseline", help="ref for the skill text before the change")
    parser.add_argument("--after", help="ref for the skill text after the change")
    parser.add_argument("--resume", metavar="WORK", help="continue a paused measurement")
    parser.add_argument("--clean", metavar="WORK", help="delete a measurement's directory")
    args = parser.parse_args(argv)
    modes = [bool(args.baseline or args.after), bool(args.resume), bool(args.clean)]
    if sum(modes) != 1 or (modes[0] and not (args.baseline and args.after)):
        parser.error("give --baseline and --after together, or --resume, or --clean")
    if args.cases and not modes[0]:
        parser.error("case ids go with --baseline and --after only")
    work = None
    try:
        if args.clean:
            path = Path(args.clean).expanduser().resolve()
            if path.parent != CACHE.resolve() or not path.is_dir():
                raise Refusal(f"{path} is no measurement under {CACHE}")
            work = Work(path)
            work.lock()
            shutil.rmtree(path)
            return 0
        if args.resume:
            work = Work(Path(args.resume).expanduser())
            if not (work.path / "measurement.json").exists():
                raise Refusal(f"{work.path} holds no measurement")
            work.lock()
            if not (work.path / "state.json").exists():
                raise Refusal(f"{work.path} has no state.json to resume from")
            work.load()
            if work.state.get("changed"):
                raise Refusal(f"this measurement stopped on {work.state['changed']}: start a new one")
            installed = claude_version()
            if installed != work.measurement["claude_code_version"]:
                raise Refusal(f"Claude Code is now {installed}, and this measurement started with "
                              f"{work.measurement['claude_code_version']}: start a new one")
            resume(work)
        else:
            work = start(args, git("rev-parse", "--show-toplevel").strip())
        print(f"Measurement: {work.path}", file=sys.stderr)
        for key, paths in work.measurement["missing_skill_files"].items():
            print(f"  {key}: left out, not at that SHA: {', '.join(paths)}", file=sys.stderr)
        summary = measure(work)
    except Refusal as refusal:
        print(f"skill-eval: {refusal}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        if work is None or not hasattr(work, "state"):
            raise
        paused(work, "interrupted")
        return 1 if work.state.get("changed") else 3
    finally:
        if work is not None and work.lock_file is not None:
            work.lock_file.close()
    if summary is None:
        assert work is not None
        return 1 if work.state.get("changed") else 3
    assert work is not None
    (work.path / "summary.md").write_text(summary)
    print(summary, end="")
    return 0


if __name__ == "__main__":
    sys.exit(main())
