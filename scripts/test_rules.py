"""Tests of scripts/rules.py, on Python's standard library alone.

    python3 -I -m unittest discover -s scripts -p 'test_*.py'
"""

import contextlib
import importlib.util
import subprocess
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("rules", Path(__file__).resolve().parent / "rules.py")
rules = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(rules)

FILES = ["crates/a/src/lib.rs", "crates/a/tests/deep/one.rs", "docs/PLAN.md"]
WORDS = {"Surface", "has_room", "lib"}


def page(rule, concerns="`crates/a`"):
    return f"# A topic\n\nConcerns: {concerns}\n\n- **A rule.** {rule}\n"


class Pages(unittest.TestCase):
    def problems(self, text):
        return rules.problems_of(text, FILES, WORDS)

    def test_a_page_true_to_the_code_passes(self):
        self.assertEqual(self.problems(page("`Surface::has_room` in `crates/a/src/lib.rs` holds it.")), [])
        self.assertEqual(self.problems(page("Held.", concerns="`crates/a`,\n`crates/*/tests/deep`")), [])

    def test_a_file_or_a_name_gone_is_refused(self):
        self.assertEqual(len(self.problems(page("`crates/b/src/lib.rs` and `MAX_GONE`."))), 2)
        self.assertEqual(len(self.problems(page("Held.", concerns="`crates/b`"))), 1)

    def test_a_file_named_alone_and_each_part_of_a_name_are_looked_up(self):
        for gone in ("gone.py", "gone.toml", "Gone::has_room"):
            self.assertIn(gone, self.problems(page(f"See `{gone}`."))[0])
        self.assertEqual(self.problems(page("See `one.rs`.")), [])

    def test_the_script_that_a_command_runs_is_looked_up(self):
        self.assertIn("scripts/gone.py", self.problems(page("Run `scripts/gone.py --write`."))[0])

    def test_plain_words_and_what_a_build_makes_are_let_through(self):
        said = "`main`, `cargo test --workspace`, `~/a/b`, `target/release/it`, `*.new.rs`."
        self.assertEqual(self.problems(page(said)), [])

    def test_only_what_is_not_built_yet_may_name_what_does_not_exist(self):
        later = page("Held.") + "\n## Not built yet\n\n- **Another.** `MAX_LATER`.\n"
        self.assertEqual(self.problems(later), [])
        self.assertIn("MAX_GONE", self.problems(later + "\n## After\n\n- **In force.** `MAX_GONE`.\n")[0])

    def test_another_form_and_a_page_too_long_are_refused(self):
        self.assertEqual(len(self.problems("Text alone.\n")), 3)
        self.assertEqual(len(self.problems(page("word " * (rules.MOST_WORDS + 1)))), 1)

    def test_the_pages_that_concern_a_file_are_found_however_it_is_written(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "docs/rules").mkdir(parents=True)
            (root / "docs/rules/a.md").write_text(page("Held."))
            (root / "docs/rules/b.md").write_text(page("Held.", concerns="`crates/b/src/lib.rs`"))
            # The folder's README says what a page is: its example is no page.
            (root / "docs/rules/README.md").write_text(page("Held."))
            self.assertEqual([one.name for one in rules.pages(root)], ["a.md", "b.md"])

            def found(written):
                return [Path(one).stem for one in rules.concerning(root, [rules.from_root(root, written)])]

            for asked, names in [
                ("crates/a/src/lib.rs", ["a"]),
                ("./crates/a/src/lib.rs", ["a"]),
                (f"{root}/crates/a/", ["a"]),
                ("crates/b/", ["b"]),
                ("crates", ["a", "b"]),
                (".", ["a", "b"]),
                ("crates/ab/src/lib.rs", []),
            ]:
                self.assertEqual(found(asked), names, asked)
            (root / "crates/a/src").mkdir(parents=True)
            (root / "crates/a/src/lib.rs").touch()
            (root / "link").symlink_to(root / "crates/a")
            with contextlib.chdir(root / "crates/a"):
                self.assertEqual(found("src/lib.rs"), ["a"])
                self.assertEqual(found("src/not/made.rs"), ["a"])
                self.assertEqual(found("crates/a/src/made.rs"), ["a"])
                self.assertEqual(found("../.."), ["a", "b"])
            with contextlib.chdir(root):
                self.assertEqual(found("link/src/lib.rs"), ["a"])
            self.assertIsNone(rules.from_root(root, "/elsewhere/lib.rs"))

    def test_a_star_in_a_page_matches_a_file_and_the_folders_above_it(self):
        for asked, met in [
            ("crates/a/tests/deep/one.rs", True),
            ("crates/a/tests", True),
            ("crates/a", True),
            ("crates/a/src/lib.rs", False),
            ("docs", False),
        ]:
            self.assertEqual(rules.meets("crates/*/tests", asked), met, asked)

    def test_files_not_added_yet_count_and_ignored_ones_do_not(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            subprocess.run(["git", "init", "-q", folder], check=True)
            (root / ".gitignore").write_text("built\n")
            (root / "built").write_text("gone_name")
            (root / "new.rs").write_text("fn new_name() {}")
            files = rules.tracked(root)
            self.assertIn("new.rs", files)
            self.assertIn("new_name", rules.words_of(root, files))
            self.assertNotIn("gone_name", rules.words_of(root, files))

    def test_outside_a_repository_what_git_says_is_told(self):
        with tempfile.TemporaryDirectory() as folder, self.assertRaisesRegex(SystemExit, "Git"):
            rules.tracked(Path(folder))


if __name__ == "__main__":
    unittest.main()
