"""Compare standalone Witch workers, including the no-Python desktop entry point."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_quad_schedule import TOOL, values

DESKTOP = Path(os.environ.get('RNG_TEST_DESKTOP', TOOL / 'desktop/target/debug/rng-finder-desktop'))
RUST = [DESKTOP.resolve(), '--witch-worker']
PYTHON = [sys.executable, TOOL / 'desktop_worker.py']


class WitchTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def invoke(self, command, request):
        env = dict(os.environ)
        if command == RUST:
            env['PATH'] = str(self.root / 'missing')
        result = subprocess.run(command, input=json.dumps(request) + '\n', cwd=self.root, env=env,
                                capture_output=True, text=True, timeout=60)
        events = [json.loads(line) for line in result.stdout.splitlines()]
        self.assertTrue(events, result.stderr[:500])
        self.assertEqual(result.returncode, int(events[-1]['kind'] == 'error'), result.stderr[:500])
        return events

    def compare(self, request, artifact):
        outputs = []
        events = []
        for label, command in [('python', PYTHON), ('rust', RUST)]:
            directory = self.root / label
            stream = self.invoke(command, dict(request, output=str(directory)))
            self.assertEqual(stream[-1]['kind'], 'result', str(stream[-1])[:500])
            events.append(stream)
            outputs.append({path.name: path.read_bytes() for path in directory.iterdir()})
        self.assertEqual(*events)
        self.assertEqual(outputs[0].keys(), outputs[1].keys())
        for name, data in outputs[0].items():
            self.assertTrue(data == outputs[1][name], f'{name} bytes differ')
        dest = self.root / 'export'
        dest.mkdir()
        export = dict(action='export', source=str(directory), destination=str(dest))
        collision = dest / artifact.replace('.json', '.txt')
        collision.write_bytes(b'keep')
        self.assertEqual(self.invoke(RUST, export)[-1]['kind'], 'error')
        self.assertFalse((dest / artifact).exists())
        self.assertEqual(collision.read_bytes(), b'keep')
        collision.unlink()
        self.assertEqual(self.invoke(RUST, export)[-1]['kind'], 'exported')
        self.assertEqual((dest / artifact).read_bytes(), outputs[0][artifact])
        for path in dest.iterdir():
            path.unlink()
        (directory / artifact).write_bytes(b'changed')
        self.assertEqual(self.invoke(RUST, export)[-1]['kind'], 'error')
        self.assertFalse(list(dest.iterdir()))
        return outputs[1][artifact]

    def assert_rejected_export(self, source, destination):
        destination.mkdir(exist_ok=True)
        export = dict(action='export', source=str(source), destination=str(destination))
        event = self.invoke(RUST, export)[-1]
        self.assertEqual(event['kind'], 'error', event)
        self.assertFalse(list(destination.iterdir()))

    def test_radius(self):
        form = dict(values(), quad_center='-1,-1281', quad_seed='-9223372036854775808',
                    quad_search='Region radius', quad_radius='1', quad_high='2',
                    quad_provenance='Declared 🌲')
        self.compare(dict(action='quad_schedule', values=form), 'quad-schedule.json')

    def test_captured(self):
        order = [[x, z] for x in range(138, 153) for z in range(213, 228)][::-1]
        form = dict(values(), quad_history='Captured exact order', quad_order=json.dumps(order),
                    quad_order_provenance='Declared', quad_reset='Idealized four raw draws')
        self.compare(dict(action='quad_schedule', values=form), 'quad-schedule.json')

    def test_arithmetic(self):
        request = self.root / 'request.json'
        request.write_bytes((TOOL / 'examples/arithmetic.json').read_bytes())
        self.compare(dict(action='arithmetic', request_path=str(request)), 'arithmetic-result.json')
        request.write_text('{}')
        event, = self.invoke(RUST, dict(action='export', source=str(self.root / 'rust'),
                                        destination=str(self.root / 'export')))
        self.assertEqual(event['kind'], 'error')

    def test_search(self):
        artifact = self.compare(
            dict(action='quad_perimeter_search', request_path=str(TOOL / 'examples/example-positive-search.json')),
            'pass-result.json')
        report = json.loads(artifact)
        completed = [row for row in report['candidates'] if row['modeled_insertions'] is not None]
        self.assertTrue(completed)
        winner = max(completed, key=lambda row: row['modeled_insertions'])
        self.assertEqual(report['best']['row'], winner)
        events = report['best']['result']['events']
        self.assertIsInstance(events, list)
        self.assertTrue(events)
        digest = hashlib.sha256(json.dumps(events, sort_keys=True).encode()).hexdigest()
        self.assertEqual(winner['event_sha256'], digest)

        directory = self.root / 'rust'
        (directory / 'pass-result.json').write_bytes(artifact)
        snapshot = directory / 'pass-snapshot.json'
        record = json.loads(snapshot.read_bytes())
        del record['request_binding']
        snapshot.write_text(json.dumps(record))
        self.assert_rejected_export(directory, self.root / 'export')

    def test_scene(self):
        scene = json.loads((TOOL / 'examples/example-request.json').read_text())['scene']
        self.compare(dict(action='quad_scene', scene=scene), 'pass-result.json')

    def test_perimeter(self):
        self.compare(dict(action='quad_perimeter', request_path=str(TOOL / 'examples/example-request.json')),
                     'pass-result.json')

    def test_advanced(self):
        path = TOOL / 'examples/advanced-witch.json'
        form = json.loads((TOOL / 'examples/advanced-witch-general-positive-form.json').read_text())
        quad = self.root / 'quad-conflict'
        event = self.invoke(RUST, dict(action='quad_schedule', values=values(), output=str(quad)))[-1]
        self.assertEqual(event['kind'], 'result', event)
        quad_files = {file.name: file.read_bytes() for file in quad.iterdir()}
        for name, profile_values in [('declared', None), ('laboratory', form)]:
            with self.subTest(profile=name):
                results = []
                for label, command in [('python', PYTHON), ('rust', RUST)]:
                    directory = self.root / name / label
                    request = dict(action='advanced_witch', request_path=str(path),
                                   values=profile_values, output=str(directory))
                    events = self.invoke(command, request)
                    self.assertEqual(events[-1]['kind'], 'result', str(events[-1])[:300])
                    result = json.loads((directory / 'pass-result.json').read_text())
                    stats = result.pop('conditions')
                    self.assertEqual(stats['trajectories'], len(events) - 1)
                    self.assertGreater(stats['elapsed_seconds'], 0)
                    self.assertTrue(events[-1]['plan'] == (directory / 'pass-result.txt').read_text())
                    events[-1].pop('plan')
                    results.append((events, result))
                self.assertEqual(results[0][0], results[1][0])
                for key in results[0][1]:
                    self.assertTrue(results[0][1][key] == results[1][1][key], f'{key} differs')
                dest = self.root / name / 'export'
                dest.mkdir()
                export = dict(action='export', source=str(directory), destination=str(dest))
                event, = self.invoke(RUST, export)
                self.assertEqual(event['kind'], 'exported', event)
                pass_snapshot = directory / 'pass-snapshot.json'
                advanced_snapshot = directory / 'advanced-snapshot.json'
                original_pass = pass_snapshot.read_bytes()
                original_advanced = advanced_snapshot.read_bytes()
                record = json.loads(original_pass)
                self.assertIn('advanced_registration_sha256', record)

                with self.subTest(tamper='changed pass registration'):
                    record['advanced_registration_sha256'] = '0' * 64
                    pass_snapshot.write_text(json.dumps(record))
                    self.assert_rejected_export(directory, dest.with_name('changed-pass'))
                with self.subTest(tamper='missing advanced markers'):
                    del record['advanced_registration_sha256']
                    pass_snapshot.write_text(json.dumps(record))
                    advanced_snapshot.unlink()
                    self.assert_rejected_export(directory, dest.with_name('missing-markers'))
                pass_snapshot.write_bytes(original_pass)
                advanced_snapshot.write_bytes(original_advanced)

                with self.subTest(tamper='conflicting quad snapshot'):
                    (directory / 'quad-snapshot.json').write_bytes(quad_files['quad-snapshot.json'])
                    self.assert_rejected_export(directory, dest.with_name('conflicting-quad-snapshot'))
                with self.subTest(tamper='conflicting complete quad export'):
                    for filename, data in quad_files.items():
                        (directory / filename).write_bytes(data)
                    self.assert_rejected_export(directory, dest.with_name('conflicting-quad'))
                for filename in quad_files:
                    (directory / filename).unlink()

                with self.subTest(tamper='malformed advanced snapshot'):
                    advanced_snapshot.write_text('{}')
                    self.assert_rejected_export(directory, dest.with_name('malformed-advanced'))

    def test_invalid(self):
        for key, bad in [('quad_seed', 'NaN'), ('quad_high', '1001'), ('quad_hut1', '')]:
            request = dict(action='quad_schedule', values=dict(values(), **{key: bad}),
                           output=str(self.root / 'invalid'))
            self.assertEqual(self.invoke(PYTHON, request), self.invoke(RUST, request))


if __name__ == '__main__':
    unittest.main()
