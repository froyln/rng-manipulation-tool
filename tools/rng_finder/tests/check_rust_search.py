"""Compare direct desktop search events and decoded exports with the Python worker."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest

from check_rust_batch import FORTUNE, MOB, PLAN, PYTHON, TOOL
from combine import read_nbt

RUST = ([Path(os.environ['RNG_TEST_DESKTOP']).resolve(), '--batch-worker'] if os.environ.get('RNG_TEST_DESKTOP')
        else [Path(os.environ.get('RNG_TEST_SEARCH_WORKER', TOOL / 'batch/target/release/rng-batch')).resolve()])
IRON = dict(seed='12345', x='-23040', z='51200', view='10', radius='0', world='', max_clearance='0')
GOLD = dict(seed='12345', x='7680', z='8960', view='10', radius='0', world='', max_clearance='0',
            difficulty='3', successes='1/3', advances='0', exact=False)
EXACT_GOLD = dict(GOLD, seed='553', x='2560', z='2560', advances='29', exact=True)


class RustSearchTests(unittest.TestCase):
    maxDiff = 8000

    def setUp(self):
        directory = tempfile.TemporaryDirectory(prefix='rng-search-parity-')
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.env = dict(os.environ)
        # Exercise the default workers even if the shell selects an optional bridge.
        for key in ('RNG_TERRAIN_WORKER', 'RNG_LITEMATIC_WORKER', 'RNG_PYTHON_ASSEMBLY'):
            self.env.pop(key, None)

    def invoke(self, route, mode, values):
        root = Path(tempfile.mkdtemp(prefix=f'{route}-', dir=self.root))
        command = PYTHON if route == 'python' else RUST
        request = dict(action='search', mode=mode, values=values, output='result')
        if self.env.get('RNG_SEARCH_METRICS'):
            from measure_workers import measure_isolated
            worker, elapsed, rss = measure_isolated(command, request, root, env=self.env)
        else:
            start = time.monotonic()
            worker = subprocess.run(command, cwd=root, env=self.env, input=json.dumps(request) + '\n',
                                    capture_output=True, text=True, timeout=240, check=False)
            elapsed, rss = time.monotonic() - start, None
        events = [json.loads(line) for line in worker.stdout.splitlines()]
        self.assertTrue(events, worker.stderr[-4000:])
        self.assertEqual(worker.returncode, int(events[-1]['kind'] == 'error'), worker.stderr[-4000:])
        return events, root / request['output'], (elapsed, rss)

    def artifact(self, event, output):
        self.assertEqual(event['kind'], 'result', event)
        files = {file.name: file.read_bytes() for file in output.iterdir()}
        self.assertEqual(len(files), 2, files.keys())
        self.assertIn(PLAN, files)
        self.assertEqual(files[PLAN], event['plan'].encode('utf-8'))
        self.assertEqual(event['expected_sha256'],
                         {name: hashlib.sha256(data).hexdigest() for name, data in files.items()})
        name, = files.keys() - {PLAN}
        self.assertIn(name, ('rng-combined.schematic', 'rng-combined.litematic'))
        root_name = '' if name.endswith('.litematic') else 'Schematic'
        return name, read_nbt(files[name], root_name=root_name)

    def compare_search(self, mode, values, *, region, index=0):
        for trial in (('first', 'repeat') if self.env.get('RNG_SEARCH_METRICS') else ('first',)):
            self.compare_trial(mode, values, region, index, trial)

    def compare_trial(self, mode, values, region, index, trial):
        if shutil.which('java', path=self.env.get('PATH')) is None:
            self.skipTest('Search requires the Java runtime')
        python, python_output, python_time = self.invoke('python', mode, values)
        error = python[-1].get('message', '') if python[-1]['kind'] == 'error' else ''
        if error.startswith('Terrain scan needs the local MCP 1.12.2 source workspace;'):
            self.skipTest(error)
        if shutil.which('javac', path=self.env.get('PATH')) is None and "'javac'" in error:
            self.skipTest('Search requires javac to build the terrain helper')
        python_name, python_nbt = self.artifact(python[-1], python_output)
        self.assertEqual((python[-1]['region'], python[-1]['index']), (region, index))
        rust, rust_output, rust_time = self.invoke('rust', mode, values)
        rust_name, rust_nbt = self.artifact(rust[-1], rust_output)
        self.assertEqual(python_name, rust_name)
        for events in (python, rust):
            del events[-1]['expected_sha256']
        self.assertEqual(python, rust)
        self.assertEqual(python_nbt.keys(), rust_nbt.keys())
        for key in python_nbt:
            self.assertTrue(python_nbt[key] == rust_nbt[key], f'NBT tag {key!r} differs')
        if os.environ.get('RNG_SEARCH_METRICS'):
            print(json.dumps(dict(mode=mode, values=values, trial=trial,
                                  python_seconds=python_time[0], python_peak_kib=python_time[1],
                                  rust_seconds=rust_time[0], rust_peak_kib=rust_time[1])), flush=True)

    def test_mob(self):
        self.compare_search('Mob', MOB, region=['2', '1'])

    def test_fortune(self):
        self.compare_search('Fortune', FORTUNE, region=['0', '-1'])

    def test_fortune_with_initial_candidate_skipped(self):
        self.compare_search('Fortune', dict(FORTUNE, radius='1', skip='1'),
                            region=['-1', '-1'], index=1)

    def test_iron(self):
        self.compare_search('Iron', IRON, region=['-18', '40'])

    def test_scheduled_gold(self):
        self.compare_search('Gold', GOLD, region=['6', '7'])

    def test_exact_gold(self):
        self.compare_search('Gold', EXACT_GOLD, region=['2', '2'])

    def test_validation_errors(self):
        for mode, values, field in (
            ('Mob', dict(MOB, seed='123\n456'), 'seed'),
            ('Mob', dict(MOB, bound='65'), 'bound'),
            ('Fortune', dict(FORTUNE, ore='gold'), 'ore'),
            ('Iron', dict(IRON, view='2'), 'view'),
            ('Gold', dict(GOLD, successes='4/3'), 'successes'),
            ('Gold', dict(GOLD, exact='false'), None),
            ('Witch', GOLD, None),
        ):
            with self.subTest(mode=mode, field=field):
                python, python_output, _ = self.invoke('python', mode, values)
                rust, rust_output, _ = self.invoke('rust', mode, values)
                error, = python
                self.assertEqual((error['kind'], error['field']), ('error', field))
                self.assertEqual(python, rust)
                self.assertFalse(python_output.exists())
                self.assertFalse(rust_output.exists())


if __name__ == '__main__':
    unittest.main()
