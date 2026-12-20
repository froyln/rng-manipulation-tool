"""Compare the native and Python desktop JSONL workers against local MCP 1.12.2."""

import contextlib
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import threading
import unittest

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
from combine import read_nbt

PYTHON = [sys.executable, TOOL / 'desktop_worker.py']
# Both batch and direct comparisons can opt into the original assembler.
# Only the oracle process receives the rollback setting.
if reference := os.environ.get('RNG_TEST_REFERENCE_CLI'):
    PYTHON = [sys.executable, TOOL / 'tests/reference_assembly_worker.py',
              Path(reference).resolve(strict=True)]
RUST = ([os.environ['RNG_TEST_DESKTOP'], '--batch-worker'] if os.environ.get('RNG_TEST_DESKTOP')
        else [TOOL / 'batch/target/release/rng-batch'])
PLAN = 'rng-finder-plan.txt'
MOB = dict(seed='7480190280633614536', x='2560', z='1280', radius='0', view='10',
           mob='witch', bound='64', players_min='1', players_max='1')
FORTUNE = dict(seed='12345', x='0', z='-1280', radius='0', view='10',
               ore='diamond', level='3', target='4', advances='0')


def signal_group(process, sig):
    with contextlib.suppress(ProcessLookupError):
        os.killpg(process.pid, sig)


class RustBatchTests(unittest.TestCase):
    maxDiff = 8000

    def setUp(self):
        directory = tempfile.TemporaryDirectory(prefix='rng-batch-parity-')
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.env = dict(os.environ)
        for key in ('RNG_TERRAIN_WORKER', 'RNG_LITEMATIC_WORKER', 'RNG_PYTHON_ASSEMBLY',
                    'THREADSTONE_GENERATED_PROFILE', 'THREADSTONE_GENERATED_BINDING'):
            self.env.pop(key, None)

    def invoke(self, command, request, *, select=None, cancel=False):
        events = []
        with tempfile.TemporaryFile(mode='w+', encoding='utf-8') as errors, subprocess.Popen(
            command, cwd=self.root, env=self.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=errors, encoding='utf-8', start_new_session=True,
        ) as process:
            timeout = threading.Timer(300, signal_group, args=(process, signal.SIGKILL))
            timeout.start()
            try:
                process.stdin.write(json.dumps(request) + '\n')
                process.stdin.flush()
                if select is None:
                    process.stdin.close()
                for line in process.stdout:
                    event = json.loads(line)
                    events.append(event)
                    if event['kind'] == 'mobcandidate' and event['candidate']['status'] == 'checking':
                        if cancel:
                            signal_group(process, signal.SIGTERM)
                            cancel = False
                        if select is not None:
                            valid = dict(batch=request['batch'], fingerprint=event['fingerprint'], id=select)
                            other = event['candidate']['id']
                            controls = [valid, dict(valid, batch='old-batch', id=other),
                                        dict(valid, fingerprint='old-fingerprint', id=other)]
                            process.stdin.write(''.join(json.dumps(control) + '\n' for control in controls))
                            process.stdin.close()
                            select = None
                process.wait()
            finally:
                timeout.cancel()
                if process.poll() is None:
                    signal_group(process, signal.SIGKILL)
            errors.seek(0)
            diagnostic = errors.read()
        self.assertTrue(events, diagnostic)
        self.assertEqual(process.returncode, int(events[-1]['kind'] == 'error'),
                         (command, events[-1], diagnostic))
        return events

    def compare_artifacts(self, expected, actual):
        roots = []
        normalized = []
        for event in (expected, actual):
            directory = Path(event['directory'])
            files = {file.name: file.read_bytes() for file in directory.iterdir()}
            self.assertEqual(len(files), 2)
            self.assertEqual(files[PLAN], event['plan'].encode('utf-8'))
            self.assertEqual(event['expected_sha256'],
                             {name: hashlib.sha256(data).hexdigest() for name, data in files.items()})
            name, = files.keys() - {PLAN}
            expected_root_name = '' if name == 'rng-combined.litematic' else 'Schematic'
            self.assertIn(name, ('rng-combined.litematic', 'rng-combined.schematic'))
            roots.append(read_nbt(files[name], root_name=expected_root_name))
            normalized.append(dict(event, directory=directory.name, expected_sha256=sorted(files)))
        self.assertEqual(normalized[0], normalized[1])
        self.assertEqual(roots[0].keys(), roots[1].keys())
        for tag, value in roots[0].items():
            self.assertTrue(value == roots[1][tag], f'NBT tag {tag!r} differs')

    def check_batch(self, mode, values, selected, found, schematic_name):
        batches = []
        artifacts = []
        exacts = []
        for route, command in [('python', PYTHON), ('rust', RUST)]:
            output = self.root / route / 'batch'
            request = dict(action='mob_batch', mode=mode, values=values, batch=mode, output=str(output))
            events = self.invoke(command, request, select=selected)
            self.assertEqual(events[0]['kind'], 'batchstarted')
            token = events[0]['fingerprint']
            for event in events:
                self.assertEqual((event['batch'], event['fingerprint']), (mode, token))
            done = events[-1]
            self.assertEqual(done['kind'], 'batchdone')
            self.assertEqual((done['visited'], done['total'], done['found'], done['pending'], done['errors']),
                             (1, 1, found, 0, 0))
            self.assertEqual(done['accepted'] + done['rejected'], found)
            self.assertGreater(done['accepted'], 0)
            self.assertGreater(done['rejected'], 0)
            artifact, = [event for event in events if event['kind'] == 'mobartifact']
            self.assertEqual(artifact['id'], selected)
            self.assertEqual(set(artifact['expected_sha256']), {PLAN, schematic_name})
            self.assertEqual(list(output.iterdir()), [Path(artifact['directory'])])
            batches.append([event for event in events if event['kind'] != 'mobartifact'])
            artifacts.append(artifact)

            request = dict(request, action='mob_prepare', fingerprint=token, id=selected,
                           output=str(output.parent / 'reprepared' / 'exact'))
            exact, = self.invoke(command, request)
            self.assertEqual(exact['kind'], 'mobartifact', exact)
            self.assertEqual(exact['id'], selected)
            self.assertEqual((exact['batch'], exact['fingerprint']), (mode, token))
            self.assertEqual(exact['directory'], request['output'])
            self.assertEqual(set(exact['expected_sha256']), {PLAN, schematic_name})
            self.assertEqual(exact['plan'], artifact['plan'])
            exacts.append(exact)

            changed = dict(request, values=dict(values, max_clearance='999'),
                           output=str(output.parent / 'stale'))
            self.assertEqual(self.invoke(command, changed), [dict(
                kind='error', field=None, batch=mode, message='Search settings no longer match this batch.')])
            self.assertFalse(Path(changed['output']).exists())

        self.assertEqual(*batches)
        self.compare_artifacts(*artifacts)
        self.compare_artifacts(*exacts)

    def test_mob_batch_and_exact_preparation(self):
        self.check_batch('Mob', MOB, '2:1:144', 12, 'rng-combined.litematic')

    def test_fortune_batch_and_exact_preparation(self):
        self.check_batch('Fortune', FORTUNE, '0:-1:64', 6, 'rng-combined.schematic')

    def test_gold_batch_and_exact_preparation(self):
        values = dict(seed='553', x='2560', z='2560', radius='0', view='10', world='',
                      difficulty='3', successes='1/3', advances='29', exact=True, max_clearance='0')
        self.check_batch('Gold', values, '2:2:96', 5, 'rng-combined.schematic')

    def test_scheduled_gold_batch_and_exact_preparation(self):
        values = dict(seed='12345', x='7680', z='8960', radius='0', view='10', world='',
                      difficulty='3', successes='1/3', advances='0', exact=False, max_clearance='0')
        self.check_batch('Gold', values, '6:7:96', 5, 'rng-combined.schematic')

    def test_iron_batch_and_exact_preparation(self):
        values = dict(seed='12345', x='-23040', z='51200', radius='0', view='10',
                      world='', max_clearance='0')
        self.check_batch('Iron', values, '-18:40:96', 6, 'rng-combined.schematic')

    def test_validation_errors_match(self):
        output = self.root / 'invalid'
        for mode, values, field, invalid in [
            ('Mob', MOB, 'seed', '123\n456'),
            ('Mob', MOB, 'bound', '65'),
            ('Mob', MOB, 'players_min', '2'),
            ('Mob', MOB, 'max_clearance', '1000001'),
            ('Fortune', FORTUNE, 'ore', 'gold'),
            ('Fortune', FORTUNE, 'advances', '1.5'),
        ]:
            with self.subTest(mode=mode, field=field):
                request = dict(action='mob_batch', mode=mode, batch='invalid', output=str(output),
                               values=dict(values, **{field: invalid}))
                expected, = self.invoke(PYTHON, request)
                self.assertEqual((expected['kind'], expected['field']), ('error', field))
                self.assertEqual(self.invoke(RUST, request), [expected])
                self.assertFalse(output.exists())

    def test_sigterm_after_checking_starts(self):
        output = self.root / 'cancelled'
        request = dict(action='mob_batch', mode='Fortune', values=FORTUNE, batch='cancel', output=str(output))
        runs = []
        for command in (PYTHON, RUST):
            with self.subTest(command=command):
                events = self.invoke(command, request, cancel=True)
                self.assertEqual(events[-2]['candidate']['status'], 'checking')
                self.assertEqual(events[-1], dict(kind='cancelled', batch='cancel'))
                self.assertFalse(output.exists())
                runs.append(events)
        self.assertEqual(*runs)


if __name__ == '__main__':
    unittest.main()
