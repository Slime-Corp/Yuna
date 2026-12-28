"""Tests of scripts/rules.py, on Python's standard library alone.

    python3 -I -m unittest discover -s scripts -p 'test_*.py'
"""

import contextlib
import importlib.util
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("rules", Path(__file__).resolve().parent / "rules.py")
rules = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(rules)

FILES = ["crates/a/src/lib.rs", "docs/PLAN.md"]
WORDS = {"has_room", "lib"}


def page(rule, concerns="`crates/a`"):
    return f"# A topic\n\nConcerns: {concerns}\n\n- **A rule.** {rule}\n"


class Pages(unittest.TestCase):
    def problems(self, text):
        return rules.problems_of(text, FILES, WORDS)

    def test_a_page_true_to_the_code_passes(self):
        self.assertEqual(self.problems(page("`Surface::has_room` in `crates/a/src/lib.rs` holds it.")), [])

    def test_a_file_or_a_name_gone_is_refused(self):
        self.assertEqual(len(self.problems(page("`crates/b/src/lib.rs` and `MAX_GONE`."))), 2)
        self.assertEqual(len(self.problems(page("Held.", concerns="`crates/b`"))), 1)

    def test_what_is_not_built_yet_may_name_what_does_not_exist(self):
        later = page("Held.") + "\n## Not built yet\n\n- **Another.** `MAX_LATER`.\n"
        self.assertEqual(self.problems(later), [])

    def test_another_form_and_a_page_too_long_are_refused(self):
        self.assertEqual(len(self.problems("Text alone.\n")), 3)
        self.assertEqual(len(self.problems(page("word " * (rules.MOST_WORDS + 1)))), 1)

    def test_the_pages_that_concern_a_file_are_found_however_it_is_written(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "docs/rules").mkdir(parents=True)
            (root / "docs/rules/a.md").write_text(page("Held."))
            (root / "docs/rules/b.md").write_text(page("Held.", concerns="`crates/b/src/lib.rs`"))
            for asked, found in [
                ("crates/a/src/lib.rs", ["a"]),
                ("./crates/a/src/lib.rs", ["a"]),
                (f"{root}/crates/a/", ["a"]),
                ("crates/b/", ["b"]),
                ("crates", ["a", "b"]),
                ("crates/ab/src/lib.rs", []),
            ]:
                pages = [f"docs/rules/{name}.md" for name in found]
                self.assertEqual(rules.concerning(root, [asked]), pages, asked)
            (root / "crates/a/src").mkdir(parents=True)
            (root / "crates/a/src/lib.rs").touch()
            (root / "link").symlink_to(root / "crates/a")
            with contextlib.chdir(root / "crates/a"):
                self.assertEqual(rules.concerning(root, ["src/lib.rs"]), ["docs/rules/a.md"])
                self.assertEqual(rules.concerning(root, ["src/not/made.rs"]), ["docs/rules/a.md"])
                self.assertEqual(rules.concerning(root, ["crates/a/src/made.rs"]), ["docs/rules/a.md"])
                self.assertEqual(len(rules.concerning(root, ["../.."])), 2)
            with contextlib.chdir(root):
                self.assertEqual(rules.concerning(root, ["link/src/lib.rs"]), ["docs/rules/a.md"])


if __name__ == "__main__":
    unittest.main()
