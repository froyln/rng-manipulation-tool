"""Compare registered Quad schedules and exports in a synthetic checkout."""

import json
import os
from pathlib import Path
import shutil
import select
import signal
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from test_quad_schedule import TOOL, values
import quad_worker


WORKER = TOOL / 'batch/target/debug/registered-quad'
DESKTOP = os.environ.get('RNG_TEST_REGISTERED_DESKTOP')
LOCAL_ENGINE = TOOL / 'target/debug/examples/quad_schedule'
OUTPUTS = {'quad-schedule.json', 'quad-schedule.txt'}
SNAPSHOT = 'quad-snapshot.json'


class RegisteredQuadTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.checkout = root / 'checkout'
        self.tool = self.checkout / 'tools/rng_finder'
        self.outputs = root / 'outputs'
        self.outputs.mkdir()
        engine_path = Path('tools/rng_finder/target/debug/examples/quad_schedule')
        self.engine = self.checkout / engine_path
        self.engine.parent.mkdir(parents=True)
        shutil.copy2(LOCAL_ENGINE, self.engine)
        self.registration = self.checkout / 'research/multiple-witch/schedule-v5/registration.json'
        self.registration.parent.mkdir(parents=True)
        self.registration.write_text(json.dumps({
            'schema': 'quad-schedule-registration-v2',
            'engine': engine_path.as_posix(),
            'files': {engine_path.as_posix(): quad_worker.digest(self.engine)},
        }))
        self.pin = quad_worker.digest(self.registration)
        self.form = dict(values(), quad_search='Region radius', quad_center='-1,-1281',
                         quad_radius='1', quad_high='2', quad_provenance='Synthetic fixture 🌲')

    def command(self, pin=None):
        args = [self.tool, self.pin if pin is None else pin]
        if DESKTOP:
            return [Path(DESKTOP).resolve(), '--registered-witch-worker', 'quad_schedule', *args]
        return [WORKER, *args]

    def invoke(self, request, *, pin=None, cache=False):
        env = {'PATH': ''}
        if cache:
            env['RNG_REGISTERED_CALCULATOR_CACHE'] = '1'
        return subprocess.run(self.command(pin),
                              input=json.dumps(request) + '\n', text=True, capture_output=True,
                              cwd=self.outputs, env=env, timeout=30)

    def accept(self, *, cache=False, **request):
        result = self.invoke(request, cache=cache)
        self.assertEqual(result.returncode, 0, result.stderr)
        return [json.loads(line) for line in result.stdout.splitlines()]

    def reject(self, request, **options):
        result = self.invoke(request, **options)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertTrue(result.stderr.strip() or result.stdout.strip())

    @staticmethod
    def files(directory):
        return {path.name: path.read_bytes() for path in directory.iterdir()}

    def test_schedule_and_export_match_python(self):
        expected_source = self.outputs / 'python-schedule'
        expected_events = []
        with patch.multiple(quad_worker, REPO=self.checkout, REGISTRATION=self.registration):
            def emit(kind, **fields):
                expected_events.append(dict(kind=kind, **fields))

            expected_events.append(quad_worker.run(self.form, expected_source, emit))
            quad_worker.validate_snapshot(expected_source)
        actual_source = self.outputs / 'rust-schedule'
        events = self.accept(action='quad_schedule', values=self.form, output=str(actual_source))
        self.assertEqual(events, expected_events)
        expected = self.files(expected_source)
        self.assertEqual(expected.keys(), OUTPUTS | {SNAPSHOT})
        self.assertEqual(self.files(actual_source), expected)

        destination = self.outputs / 'export'
        destination.mkdir()
        event, = self.accept(action='export', source=str(actual_source), destination=str(destination))
        self.assertEqual(event['kind'], 'exported', event)
        self.assertEqual(self.files(destination), {name: expected[name] for name in OUTPUTS})

    def test_rejects_wrong_pin_and_changed_engine(self):
        source = self.outputs / 'schedule'
        request = dict(action='quad_schedule', values=self.form, output=str(source))
        self.reject(request, pin='0' * 64)
        self.assertFalse(source.exists())
        with self.engine.open('ab') as stream:
            stream.write(b'changed synthetic engine')
        self.reject(request)
        self.assertFalse(source.exists())

    def test_explicit_calculator_cache_requires_matching_regular_bytes(self):
        source = self.outputs / 'cache-schedule'
        request = dict(action='quad_schedule', values=self.form, output=str(source))
        engine_sha = quad_worker.digest(self.engine)
        cache = self.tool / 'target/quad-schedule-engines' / engine_sha / 'quad_schedule'
        cache.parent.mkdir(parents=True)
        self.reject(request, cache=True)
        self.assertFalse(source.exists())

        original = self.engine.read_bytes()
        candidate = self.outputs / 'candidate-engine'
        shutil.copy2(self.engine, candidate)
        cache.symlink_to(candidate)
        self.reject(request, cache=True)
        self.assertTrue(cache.is_symlink())
        self.assertFalse(source.exists())
        cache.unlink()
        shutil.copy2(candidate, cache)
        with cache.open('ab') as stream:
            stream.write(b'tampered cache bytes')
        self.reject(request, cache=True)
        self.assertFalse(source.exists())
        self.assertEqual(self.engine.read_bytes(), original)
        shutil.copy2(candidate, cache)

        changed = b'changed active engine'
        self.engine.write_bytes(changed)
        self.reject(request)
        self.assertFalse(source.exists())
        events = self.accept(cache=True, **request)
        self.assertEqual(events[-1]['kind'], 'result')
        self.assertEqual(self.engine.read_bytes(), changed)
        expected = self.files(source)
        self.assertEqual(expected.keys(), OUTPUTS | {SNAPSHOT})

        destination = self.outputs / 'cache-export'
        destination.mkdir()
        export = dict(action='export', source=str(source), destination=str(destination))
        self.reject(export)
        self.assertEqual(self.files(destination), {})
        event, = self.accept(cache=True, **export)
        self.assertEqual(event['kind'], 'exported')
        self.assertEqual(self.files(destination), {name: expected[name] for name in OUTPUTS})
        self.assertEqual(self.engine.read_bytes(), changed)

        self.engine.unlink()
        retry = self.outputs / 'cache-without-active'
        self.assertEqual(self.accept(cache=True, **dict(request, output=str(retry))), events)
        self.assertEqual(self.files(retry), expected)
        absent_export = self.outputs / 'cache-export-without-active'
        absent_export.mkdir()
        event, = self.accept(cache=True, action='export', source=str(retry), destination=str(absent_export))
        self.assertEqual(event['kind'], 'exported')
        self.assertEqual(self.files(absent_export), self.files(destination))
        self.assertFalse(self.engine.exists())
        self.assertEqual(cache.read_bytes(), original)

    def test_cancellation_and_retry(self):
        source = self.outputs / 'retry'
        request = dict(action='quad_schedule', values=dict(self.form, quad_radius='8', quad_high='340'),
                       output=str(source))
        for sig in (signal.SIGTERM, signal.SIGINT):
            with subprocess.Popen(self.command(), stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, text=True, cwd=self.outputs,
                                  env={'PATH': ''}) as worker:
                try:
                    worker.stdin.write(json.dumps(request) + '\n')
                    worker.stdin.flush()
                    self.assertTrue(select.select([worker.stdout], [], [], 5)[0])
                    self.assertEqual(json.loads(worker.stdout.readline())['kind'], 'progress')
                    worker.send_signal(sig)
                    remaining, _ = worker.communicate(timeout=5)
                    self.assertEqual(json.loads(remaining.splitlines()[-1])['kind'], 'cancelled')
                finally:
                    if worker.poll() is None:
                        worker.kill()
            self.assertEqual(list(self.outputs.iterdir()), [])
        self.accept(action='quad_schedule', values=self.form, output=str(source))
        self.assertTrue((source / SNAPSHOT).is_file())

    def test_export_rechecks_registration_and_conflicting_markers(self):
        source = self.outputs / 'schedule'
        destination = self.outputs / 'export'
        destination.mkdir()
        self.accept(action='quad_schedule', values=self.form, output=str(source))
        request = dict(action='export', source=str(source), destination=str(destination))
        conflict = source / 'arithmetic-snapshot.json'
        conflict.write_text('{}')
        self.reject(request)
        conflict.unlink()
        self.reject(request, pin='0' * 64)
        self.engine.write_bytes(b'changed')
        self.reject(request)
        self.assertEqual(self.files(destination), {})

    def test_rejects_tampered_schedule_and_preserves_export_collision(self):
        source = self.outputs / 'schedule'
        self.accept(action='quad_schedule', values=self.form, output=str(source))
        destination = self.outputs / 'export'
        destination.mkdir()
        request = dict(action='export', source=str(source), destination=str(destination))
        existing = destination / 'quad-schedule.txt'
        existing.write_bytes(b'existing plan')
        self.reject(request)
        self.assertEqual(self.files(destination), {existing.name: b'existing plan'})

        existing.unlink()
        (source / 'quad-schedule.txt').write_bytes(b'tampered plan')
        self.reject(request)
        self.assertEqual(self.files(destination), {})


if __name__ == '__main__':
    unittest.main()
