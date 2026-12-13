import tomllib
import unittest

from mutants_gate import CONFIG, classify, scope_for


class SelectionTests(unittest.TestCase):
    def test_actions_lock_selects_no_mutants(self) -> None:
        config = tomllib.loads(CONFIG.read_text(encoding='utf-8'))
        path = '.github/workflows/actions.lock'
        kind = classify(path, 'A', config)
        self.assertEqual(kind, 'irrelevant')
        self.assertEqual(scope_for({path: kind}, config), set())
