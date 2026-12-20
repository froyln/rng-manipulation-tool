"""Replay the public v1 Witch event baseline with both worker implementations."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

TOOL = Path(__file__).resolve().parents[1]
FIXTURE = TOOL / 'tests/fixtures/witch_v1/cases.json'
DESKTOP = Path(os.environ.get('RNG_TEST_DESKTOP', TOOL / 'desktop/target/debug/rng-finder-desktop'))
# Only the validated, checkout-specific arithmetic fingerprint is substituted.
BUILD_PLACEHOLDER = '<local-pass-registration-sha256>'


def invoke(command, case, directory, *, rust=False):
    directory.mkdir()
    output = directory / 'output'
    request = dict(case['request'], output=str(output))
    if 'arithmetic_request' in case:
        source = directory / 'request.json'
        source.write_text(json.dumps(case['arithmetic_request']), encoding='utf-8')
        request['request_path'] = str(source)

    env = dict(os.environ)
    if rust:
        env['PATH'] = str(directory / 'empty-path')
    result = subprocess.run(command, input=json.dumps(request) + '\n',
                            cwd=directory, env=env, capture_output=True,
                            encoding='utf-8', timeout=60)
    events = [json.loads(line) for line in result.stdout.splitlines()]
    if (events and events[-1]['kind'] == 'result' and request['action'] == 'arithmetic'):
        path = TOOL / 'target/pass.json'
        fingerprint = hashlib.sha256(path.read_bytes()).hexdigest()
        expected = f'  "local_build": "{fingerprint}",'
        if events[-1]['plan'].count(expected) != 1:
            raise AssertionError('Arithmetic event does not identify the current registration')
        events[-1]['plan'] = events[-1]['plan'].replace(
            expected, f'  "local_build": "{BUILD_PLACEHOLDER}",',
        )
    return result, events, output


class WitchBaselineTests(unittest.TestCase):
    def test_replay_versioned_event_streams(self):
        baseline = json.loads(FIXTURE.read_text(encoding='utf-8'))
        self.assertEqual(baseline['schema'], 'witch-worker-events-v1')
        cases = baseline['cases']
        self.assertEqual(len(cases), 4)
        self.assertEqual({(case['request']['action'], case['exit']) for case in cases},
                         {('arithmetic', 0), ('arithmetic', 1), ('quad_schedule', 0), ('quad_schedule', 1)})
        workers = (
            ('python', [sys.executable, TOOL / 'desktop_worker.py']),
            ('rust', [DESKTOP.resolve(), '--witch-worker']),
        )
        for case in cases:
            with tempfile.TemporaryDirectory() as temp:
                for name, command in workers:
                    with self.subTest(case=case['name'], worker=name):
                        result, events, output = invoke(command, case, Path(temp) / name, rust=name == 'rust')
                        self.assertEqual(result.returncode, case['exit'], result.stderr or events)
                        self.assertEqual(events, case['events'])
                        if result.returncode:
                            self.assertFalse(output.exists())


if __name__ == '__main__':
    unittest.main()
