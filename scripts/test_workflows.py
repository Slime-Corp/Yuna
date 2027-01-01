"""Tests of the workflows, on Python's standard library alone.

CI (.github/workflows/ci.yml) spreads the steps of scripts/check.sh and the parity script's scenarios
over several jobs: each step and each scenario is in one, and the two steps of the tests leave none
out.

The jobs that run real applications in Yuna beside CI, SlimeEngine's
(.github/workflows/slimeengine.yml) and Opium's (.github/workflows/opium.yml), each run on every push
that changes a file its test builds or reads. Each names what it leaves out (`paths-ignore`), so that
a file added to Yuna runs it until someone says it cannot matter; this test checks that nothing it
needs is left out. The test machine's (.github/workflows/desktop-tests.yml) names what it takes: it
runs none of Yuna's code.

    python3 -I -m unittest discover -s scripts -p 'test_*.py'
"""

import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKFLOWS = ROOT / ".github/workflows"

# What every job builds and reads apart from the crates: the workspace's manifests and lock, the
# shell it runs in, the toolchain, and the tests' shared helpers.
NEEDED_BY_EVERY_JOB = [
    "Cargo.toml",
    "Cargo.lock",
    "flake.nix",
    "flake.lock",
    "rust-toolchain.toml",
    "crates/yuna/tests/common/",
]

# Each job's workflow, and what it builds and reads beside those: the job itself, and the test it
# runs with its files.
JOBS = {
    "slimeengine.yml": [
        ".github/workflows/slimeengine.yml",
        "crates/yuna/tests/applications.rs",
        "crates/yuna/tests/applications/",
    ],
    "opium.yml": [
        ".github/workflows/opium.yml",
        "crates/yuna/tests/opium.rs",
    ],
}


def tracked_files():
    listed = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True)
    return [name for name in listed.stdout.decode().split("\0") if name]


def path_dependencies(crate):
    """The folders, from the repository's root, of the crates `crate` depends on by path, its
    development dependencies included, and theirs: `cargo test` builds them all."""
    found, waiting = set(), [crate]
    while waiting:
        folder = waiting.pop()
        if folder in found:
            continue
        found.add(folder)
        manifest = (ROOT / folder / "Cargo.toml").read_text(encoding="utf-8")
        for relative in re.findall(r'path\s*=\s*"([^"]+)"', manifest):
            waiting.append((ROOT / folder / relative).resolve().relative_to(ROOT).as_posix())
    return found


def needed_files(files, outside_the_crates):
    """Every tracked file a job's test builds or reads: the code of `crates/yuna` and of the
    crates it depends on by path, and the files outside them, `outside_the_crates`, listed above.
    Each crate's own tests, examples and documents are needed only for the test of `crates/yuna`
    the job runs, which its list names."""
    crates = path_dependencies("crates/yuna")
    needed = []
    for name in files:
        if any(name == entry or (entry.endswith("/") and name.startswith(entry))
               for entry in outside_the_crates):
            needed.append(name)
            continue
        for crate in crates:
            inside = name[len(crate) + 1:] if name.startswith(crate + "/") else None
            if inside is not None and (inside == "Cargo.toml" or inside.startswith("src/")):
                needed.append(name)
    return needed


def push_filter(workflow_text):
    """A job's push filter: ("paths" or "paths-ignore", its patterns)."""
    kind, patterns, inside = None, [], False
    for line in workflow_text.splitlines():
        stripped = line.strip()
        # The list may have a name, by which another event takes the same (`&paths`, then `*paths`).
        begins = re.fullmatch(r"(paths|paths-ignore):( &[a-z]+)?", stripped)
        if begins:
            kind, inside = begins.group(1), True
            continue
        if inside:
            item = re.fullmatch(r'-\s*"([^"]+)"', stripped)
            if item:
                patterns.append(item.group(1))
            elif stripped and not stripped.startswith("#"):
                inside = False
    return kind, patterns


def glob_regex(pattern):
    """GitHub's filter pattern as a regular expression: `**` any characters, `*` any but `/`."""
    parts = re.split(r"(\*\*|\*|\?)", pattern)
    translated = {"**": ".*", "*": "[^/]*", "?": "[^/]"}
    return re.compile("".join(translated.get(part, re.escape(part)) for part in parts))


def runs_on(kind, patterns, name):
    matched = any(glob_regex(pattern).fullmatch(name) for pattern in patterns)
    return matched if kind == "paths" else not matched


def asked(workflow_text, command):
    """What follows `command` on each line of a workflow that runs it, in words; once for each
    machine of its job, where it names a value of the job's matrix (`${{ matrix.<key> }}`, its
    values listed on one line)."""
    found = []
    for job in re.split(r"(?m)^(?=  [a-z-]+:$)", workflow_text):
        for line in job.splitlines():
            if line.strip().startswith("#") or command not in line:
                continue
            rest = line.split(command, 1)[1]
            named = re.search(r"\$\{\{ matrix\.([a-z]+) \}\}", rest)
            if named is None:
                found.append(rest.split())
                continue
            values = re.search(rf"(?m)^        {named.group(1)}: \[(.*)\]$", job).group(1)
            for value in re.findall(r'"[^"]*"|[^\s,"]+', values):
                found.append(rest.replace(named.group(0), value.strip('"')).split())
    return found


def check_steps():
    """The steps of scripts/check.sh, those its whole run takes."""
    text = (ROOT / "scripts/check.sh").read_text(encoding="utf-8")
    lists = dict(re.findall(r"(?m)^([A-Z_]+_STEPS)=\((.*)\)$", text))
    return lists["DOCUMENT_STEPS"].split() + lists["CODE_STEPS"].split()


def parity_parts():
    """What the parity script's CI tier measures: its scenarios, and the counted programs."""
    parts = []
    for file, table in [("scenario.rs", "SCENARIOS: [Scenario"), ("build.rs", "EXAMPLES: [Example")]:
        text = (ROOT / "crates/yuna-bench/src/parity" / file).read_text(encoding="utf-8")
        count, body = re.search(rf"(?s)const {re.escape(table)}; (\d+)\] = \[\n(.*?)\n\];", text).groups()
        names = re.findall(r'(?m)^        name: "([a-z_-]+)",$', body)
        assert len(names) == int(count), f"this test does not read {table} any more"
        parts += names
    return parts


class CiJobs(unittest.TestCase):
    def setUp(self):
        self.ci = (WORKFLOWS / "ci.yml").read_text(encoding="utf-8")

    def test_every_step_of_the_check_is_in_one_job(self):
        steps, run = check_steps(), []
        for how, *named in asked(self.ci, "scripts/check.sh"):
            self.assertTrue(named and set(named) <= set(steps), f"no such steps: {named}")
            if how == "except":
                run += [step for step in steps if step not in named]
            else:
                self.assertEqual((how, len(named)), ("only", 1), named)
                run += named
        self.assertEqual(sorted(run), sorted(steps), "each step runs in one job of CI, once")

    def test_every_scenario_of_the_parity_script_is_in_one_job(self):
        run = [part for words in asked(self.ci, "--scenario") for part in words[0].split(",")]
        self.assertEqual(sorted(run), sorted(parity_parts()),
                         "each scenario runs in one job of CI, once")

    def test_no_job_is_skipped_nor_passes_whatever_it_finds(self):
        self.assertNotIn("continue-on-error", self.ci)
        self.assertNotRegex(self.ci, r"(?m)^    if:")

    def test_the_two_steps_of_the_tests_leave_none_out(self):
        """The first runs the tests that hold one of its words, the other all but those: read from
        what each asks of cargo, given in its place a program that writes its arguments."""
        given = {}
        with tempfile.TemporaryDirectory() as folder:
            cargo = Path(folder) / "cargo"
            cargo.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n', encoding="utf-8")
            cargo.chmod(0o755)
            environment = {"PATH": f"{folder}:{os.environ['PATH']}", "YUNA_DEV_SHELL": "1"}
            for step in ["first-tests", "other-tests"]:
                ran = subprocess.run(["bash", ROOT / "scripts/check.sh", "only", step],
                                     env=environment, capture_output=True, text=True, check=True)
                given[step] = ran.stdout.split("\ntest\n", 1)[1].split("\n--\n")
        for step, parts in given.items():
            self.assertEqual(parts[0].split("\n"), ["--workspace", "--locked"], step)
        words = given["first-tests"][1].split()
        self.assertTrue(words)
        self.assertFalse([word for word in words if word.startswith("-")])
        self.assertEqual(given["other-tests"][1].split(),
                         [part for word in words for part in ("--skip", word)])


    def test_the_played_step_asks_for_the_played_screens(self):
        """By the variable that Yuna reads: under another name, it would run on the virtual ones."""
        code = (ROOT / "crates/yuna-core/src/compositor.rs").read_text(encoding="utf-8")
        name = re.search(r'PLAYED_SCREENS: &str = "([A-Z_]+)";', code).group(1)
        script = (ROOT / "scripts/check.sh").read_text(encoding="utf-8")
        self.assertRegex(script, rf"(?m)^    {name}=1 cargo test -p yuna ")


class ApplicationJobs(unittest.TestCase):
    def test_every_file_a_job_needs_runs_it(self):
        files = tracked_files()
        for workflow, outside_the_crates in JOBS.items():
            with self.subTest(workflow=workflow):
                kind, patterns = push_filter((WORKFLOWS / workflow).read_text(encoding="utf-8"))
                self.assertEqual(kind, "paths-ignore",
                                 "the job names what it leaves out, not what it takes")
                self.assertTrue(patterns, "the job's push filter is empty")
                needed = needed_files(files, NEEDED_BY_EVERY_JOB + outside_the_crates)
                missed = [name for name in needed if not runs_on(kind, patterns, name)]
                self.assertEqual(missed, [], "files the job needs that do not run it")

    def test_a_new_file_runs_each_job(self):
        for workflow in JOBS:
            kind, patterns = push_filter((WORKFLOWS / workflow).read_text(encoding="utf-8"))
            for name in ["crates/yuna-core/src/new_module.rs", "crates/new-crate/src/lib.rs", "build.rs"]:
                with self.subTest(workflow=workflow, name=name):
                    self.assertTrue(runs_on(kind, patterns, name))

    def test_every_file_of_the_test_machine_runs_its_job(self):
        workflow = ".github/workflows/desktop-tests.yml"
        kind, patterns = push_filter((ROOT / workflow).read_text(encoding="utf-8"))
        self.assertEqual(kind, "paths")
        # Its own files, and the crates that it builds of Yuna (flake.nix, `describe`).
        of_the_machine = ("desktop-tests/", "crates/yuna-kms/", "crates/yuna-output/", "crates/yuna-types/")
        needed = [name for name in tracked_files() if name.startswith(of_the_machine)]
        self.assertTrue(needed)
        for name in needed + ["Cargo.toml", "Cargo.lock", "scripts/desktop-tests.sh", "flake.nix", "flake.lock", workflow]:
            with self.subTest(name=name):
                self.assertTrue(runs_on(kind, patterns, name))

    def test_the_patterns_follow_githubs_rules(self):
        self.assertTrue(glob_regex("**.md").fullmatch("docs/adr/0001-what-yuna-is.md"))
        self.assertTrue(glob_regex("docs/**").fullmatch("docs/adr/README.md"))
        self.assertFalse(glob_regex("scripts/*.py").fullmatch("scripts/a/b.py"))
        self.assertFalse(glob_regex("docs/**").fullmatch("crates/yuna-core/src/docs.rs"))


if __name__ == "__main__":
    unittest.main()
