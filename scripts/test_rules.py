"""Tests of scripts/rules.py, on Python's standard library alone.

    python3 -I -m unittest discover -s scripts -p 'test_*.py'
"""

import importlib.util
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


if __name__ == "__main__":
    unittest.main()
