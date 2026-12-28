import tomllib
import unittest

from mutants_gate import CONFIG, classify, scope_for


class SelectionTests(unittest.TestCase):
    def test_build_modules_select_the_full_scope(self) -> None:
        config = tomllib.loads(CONFIG.read_text(encoding='utf-8'))
        for path in ('build/config.rs', 'build/render.rs', 'build/validate.rs'):
            with self.subTest(path=path):
                kind = classify(path, 'M', config)
                self.assertEqual(kind, 'build configuration')
                self.assertEqual(scope_for({path: kind}, config), set(config['scope']))
        for path in ('build/unknown.txt', 'builder/render.rs'):
            self.assertEqual(classify(path, 'A', config), 'unclassified')

    def test_policy_workflow_and_actions_lock_select_no_mutants(self) -> None:
        config = tomllib.loads(CONFIG.read_text(encoding='utf-8'))
        for path in ('.github/workflows/actions.lock', '.github/workflows/fleet-policy.yml'):
            with self.subTest(path=path):
                kind = classify(path, 'A', config)
                self.assertEqual(kind, 'irrelevant')
                self.assertEqual(scope_for({path: kind}, config), set())
        self.assertEqual(classify('.github/workflows/unknown.yml', 'A', config), 'unclassified')
        self.assertEqual(classify('.github/workflows/ci.yml', 'M', config), 'gate')
