"""Exercise the headless standalone checks with a JDK and no Python on worker PATH."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

TOOL = Path(__file__).resolve().parents[1]
APP = TOOL / 'desktop/target/release/rng-finder-desktop'


class PreflightTests(unittest.TestCase):
    def run_checks(self, *, java=True, overrides=None):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            if java:
                for name in ('java', 'javac'):
                    (root / name).symlink_to(shutil.which(name))
            env = {key: value for key, value in os.environ.items()
                   if not key.startswith(('RNG_PYTHON_', 'THREADSTONE_GENERATED_', 'RNG_EXPORT_WORKER'))}
            env.update(PATH=str(root), **(overrides or {}))
            result = subprocess.run([APP, '--preflight'], env=env, cwd=root, timeout=180,
                                    text=True, capture_output=True)
            self.assertIn(result.returncode, [0, 1], result.stderr)
            report = json.loads(result.stdout)
            self.assertTrue({'Conventional', 'Quad schedules', 'Quad perimeter', 'Explicit arithmetic',
                             'Advanced Witch', 'Generated cleanup', 'Native palette',
                             'Embedded workers'} <= report.keys())
            self.assertEqual(result.returncode, int(any(not s.startswith('ready ') for s in report.values())))
            return report

    def test_local_engines_and_java(self):
        report = self.run_checks()
        for mode in ('Conventional', 'Generated cleanup', 'Native palette', 'Embedded workers',
                     'Quad schedules', 'Quad perimeter', 'Explicit arithmetic'):
            self.assertTrue(report[mode].startswith('ready '), report)

    def test_missing_java_and_rollback_override(self):
        report = self.run_checks(java=False, overrides={'RNG_PYTHON_BATCH': '1'})
        for key in ('Generated cleanup', 'Native palette', 'Embedded workers'):
            self.assertTrue(report[key].startswith('unavailable:'), report)
        self.assertIn('RNG_PYTHON_BATCH', report['Embedded workers'])
        self.assertTrue(report['Conventional'].startswith('ready '))


if __name__ == '__main__':
    unittest.main()
