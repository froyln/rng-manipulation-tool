"""Export public Python pass snapshots through a synthetic registered checkout."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from test_quad_schedule import TOOL
import advanced_witch
import quad_perimeter
import quad_perimeter_search
import quad_scene


WORKER = TOOL / 'batch/target/debug/registered-pass'
DESKTOP = os.environ.get('RNG_TEST_REGISTERED_DESKTOP')
OUTPUTS = ('pass-result.json', 'pass-result.txt')
LOCAL_EVIDENCE = 'Local calculator build. No native validation for this request.'
REGISTERED_EVIDENCE = ('Validated evidence: exact accepted-Witch counts and ranking in six fixed '
                       'conditional synthetic cohort points; this request is not thereby validated.')


class RegisteredPassTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.checkout = root / 'checkout'
        self.tool = self.checkout / 'tools/rng_finder'
        self.outputs = root / 'outputs'
        self.outputs.mkdir()

        paths = {}
        files = {}
        for name in ('quad_pass', 'quad_schedule', 'advanced_pass'):
            local = Path('target/debug/examples') / name
            engine = self.tool / local
            engine.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(TOOL / local, engine)
            paths[name] = engine.relative_to(self.checkout).as_posix()
            files[paths[name]] = quad_scene.digest(engine)
        for name, local in [('research/multiple-witch/ref02-native-profile.json', 'examples/ref02-native-profile.json'),
                            ('tools/rng_finder/StrictGaussian.java', 'StrictGaussian.java')]:
            target = self.checkout / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(TOOL / local, target)
            files[name] = quad_scene.digest(target)
        # The public Python adapter looks up the same JDK profile under examples.
        alias = 'tools/rng_finder/examples/ref02-native-profile.json'
        (self.checkout / alias).parent.mkdir(exist_ok=True)
        shutil.copy2(TOOL / 'examples/ref02-native-profile.json', self.checkout / alias)
        files[alias] = quad_scene.digest(self.checkout / alias)
        self.engine = self.checkout / paths['quad_pass']
        research = self.checkout / 'research/multiple-witch'
        self.validation = research / 'perimeter-v7/validation.json'
        self.validation.parent.mkdir(parents=True, exist_ok=True)
        self.validation.write_text(json.dumps({
            'current_request_validated': False,
            'universal_score_validated': False,
            'fixed_conditional_cohort_metric_validated': True,
            'natural_geometry_independently_verified': False,
            'fixed_points': 6,
        }))
        files[self.validation.relative_to(self.checkout).as_posix()] = quad_scene.digest(self.validation)
        self.registration = research / 'perimeter-v9/registration.json'
        self.registration.parent.mkdir(parents=True)
        self.registration.write_text(json.dumps({
            'schema': 'quad-pass-registration-v1', 'engine': paths['quad_pass'],
            'reset_engine': paths['quad_schedule'], 'advanced_engine': paths['advanced_pass'],
            'files': files,
        }))
        self.pin = quad_scene.digest(self.registration)
        self.advanced_registration = research / 'advanced-witch-v7/registration.json'
        self.advanced_registration.parent.mkdir(parents=True)
        self.advanced_registration.write_text(json.dumps({
            'schema': 'advanced-witch-registration-v7', 'parent_registration_sha256': self.pin,
            'files': {paths['advanced_pass']: files[paths['advanced_pass']]},
        }))
        self.advanced_pin = quad_scene.digest(self.advanced_registration)

    def python_pass(self, mode, values=None):
        source = self.outputs / mode
        request = self.outputs / f'{mode}-request.json'
        example = 'advanced-witch.json' if mode == 'advanced' else 'example-request.json'
        if mode == 'search':
            example = 'example-positive-search.json'
        data = json.loads((TOOL / 'examples' / example).read_text())
        if mode == 'search':
            data['perimeter']['scene']['entity_policy']['strict_math'] = 'pinned_jdk8'
        if mode == 'advanced':
            # One peaceful trajectory exercises the registered native engines
            # without needing a separately pinned StrictMath runtime.
            data['search']['advance_end'] = data['search']['advance_start']
            data['global_states'] = data['global_states'][:1]
            for scene in data['scenes']:
                scene['difficulty'] = 'PEACEFUL'
        request.write_text(json.dumps(data))

        self.events = []

        def emit(kind, **fields):
            self.events.append(dict(kind=kind, **fields))

        with patch.multiple(quad_scene, REPO=self.checkout, REGISTRATION=self.registration), \
                patch.object(advanced_witch, 'REGISTRATION', self.advanced_registration):
            if mode == 'scene':
                event = quad_scene.run(data['scene'], source, emit)
            elif mode == 'search':
                with patch.object(quad_perimeter_search, 'validation_metadata',
                                  side_effect=lambda: json.loads(self.validation.read_text())):
                    event = quad_perimeter_search.run_path(request, source, emit)
                self.assertIn(LOCAL_EVIDENCE, event['plan'])
                event['plan'] = event['plan'].replace(LOCAL_EVIDENCE, REGISTERED_EVIDENCE, 1)
                plan = source / 'pass-result.txt'
                plan.write_text(event['plan'])
                snapshot = source / 'pass-snapshot.json'
                record = json.loads(snapshot.read_text())
                record['outputs'][plan.name] = quad_scene.digest(plan)
                snapshot.write_text(json.dumps(record))
            elif mode == 'perimeter':
                event = quad_perimeter.run_path(request, source, emit)
            else:
                with patch.object(advanced_witch, '__file__', str(self.tool / 'advanced_witch.py')):
                    event = advanced_witch.run_path(request, source, emit, values)
        self.assertEqual(event['kind'], 'result', event)
        self.assertEqual((source / 'pass-result.txt').read_text(), event['plan'])
        self.events.append(event)
        return source, request

    def invoke(self, source, dest, pin):
        request = dict(action='export', source=str(source), destination=str(dest))
        action = 'advanced_witch' if pin == self.advanced_pin else 'quad_perimeter'
        return self.calculate(request, pin, route=action)

    def accept(self, source, dest, pin):
        result = self.invoke(source, dest, pin)
        self.assertEqual(result.returncode, 0, result.stderr)
        event, = (json.loads(line) for line in result.stdout.splitlines())
        self.assertEqual(event['kind'], 'exported', event)
        self.assertEqual(self.contents(dest), {name: (source / name).read_bytes() for name in OUTPUTS})

    def reject(self, source, dest, pin):
        result = self.invoke(source, dest, pin)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertTrue(result.stderr.strip() or result.stdout.strip())

    @staticmethod
    def contents(directory):
        return {path.name: path.read_bytes() for path in directory.iterdir()}

    def calculate(self, message, pin, *, route=None, engine_dir=None):
        command = [WORKER, self.tool, pin]
        if DESKTOP:
            command = [Path(DESKTOP).resolve(), '--registered-witch-worker',
                       route or message['action'], self.tool, pin]
            if (route or message['action']) == 'advanced_witch':
                command.append(self.pin)
        env = {'PATH': ''}
        if engine_dir is not None:
            env['RNG_REGISTERED_ENGINE_DIR'] = str(engine_dir)
        return subprocess.run(command, input=json.dumps(message) + '\n',
                              text=True, capture_output=True, cwd=self.outputs,
                              env=env, timeout=30)

    def test_registered_calculation(self):
        for mode in ('scene', 'perimeter', 'search'):
            with self.subTest(mode=mode):
                expected, path = self.python_pass(mode)
                output = self.outputs / ('rust-' + mode)
                message = dict(action='quad_' + mode, output=str(output))
                if mode == 'scene':
                    message['scene'] = json.loads(path.read_text())['scene']
                else:
                    message['request_path'] = str(path)
                    if mode == 'search':
                        message['action'] = 'quad_perimeter_search'
                self.assertNotEqual(self.calculate(message, '0' * 64).returncode, 0)
                self.assertFalse(output.exists())
                result = self.calculate(message, self.pin)
                self.assertEqual(result.returncode, 0, result.stdout[-500:])
                self.assertEqual([json.loads(line) for line in result.stdout.splitlines()], self.events)
                self.assertEqual(self.contents(expected), self.contents(output))
                self.assertNotEqual(self.calculate(message, self.pin).returncode, 0)
                self.assertEqual(self.contents(expected), self.contents(output))
                destination = self.outputs / ('export-' + mode)
                destination.mkdir()
                self.accept(output, destination, self.pin)

    def test_search_limits_evidence_to_the_fixed_cohort(self):
        output = self.outputs / 'unverified'
        message = dict(action='quad_perimeter_search', output=str(output),
                       request_path=str(TOOL / 'examples/example-positive-search.json'))
        validation = json.loads(self.validation.read_text())
        validation['current_request_validated'] = True
        self.validation.write_text(json.dumps(validation))
        self.assertNotEqual(self.calculate(message, self.pin).returncode, 0)
        entry = json.loads(self.registration.read_text())
        entry['files'][self.validation.relative_to(self.checkout).as_posix()] = quad_scene.digest(self.validation)
        self.registration.write_text(json.dumps(entry))
        result = self.calculate(message, quad_scene.digest(self.registration))
        self.assertIn('Unexpected registered perimeter validation scope', result.stdout)
        self.assertFalse(output.exists())

    def test_registered_policy_and_output_boundaries(self):
        scene = json.loads((TOOL / 'examples/example-request.json').read_text())['scene']
        internal = self.checkout / 'forbidden'
        message = dict(action='quad_scene', scene=scene, output=str(internal))
        self.assertNotEqual(self.calculate(message, self.pin).returncode, 0)
        self.assertFalse(internal.exists())
        output = self.outputs / 'policy'
        message['output'] = str(output)
        scene['entity_policy']['strict_math'] = 'pinned_jdk8u514'
        self.assertIn('Unsupported registered StrictMath', self.calculate(message, self.pin).stdout)
        scene['entity_policy']['strict_math'] = 'pinned_jdk8'
        entry = json.loads(self.registration.read_text())
        del entry['files']['research/multiple-witch/ref02-native-profile.json']
        self.registration.write_text(json.dumps(entry))
        result = self.calculate(message, quad_scene.digest(self.registration))
        self.assertIn('Registered Gaussian inputs differ', result.stdout)
        self.assertFalse(output.exists())
        self.assertEqual(list(self.outputs.iterdir()), [])

    def test_mismatched_registered_cursor_is_never_launched(self):
        output = self.outputs / 'bad-engine'
        scene = json.loads((TOOL / 'examples/example-request.json').read_text())['scene']
        message = dict(action='quad_scene', scene=scene, output=str(output))
        self.engine.write_bytes(b'changed')
        self.assertNotEqual(self.calculate(message, self.pin).returncode, 0)
        entry = json.loads(self.registration.read_text())
        entry['files'][entry['engine']] = quad_scene.digest(self.engine)
        self.registration.write_text(json.dumps(entry))
        result = self.calculate(message, quad_scene.digest(self.registration))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('Local pass engine differs', result.stdout)
        self.assertFalse(output.exists())

    def test_external_registered_engines_require_matching_regular_executables(self):
        engine_dir = (self.outputs.parent / 'external-engines').resolve()
        engine_dir.mkdir()
        registration = json.loads(self.registration.read_bytes())
        for field in ('engine', 'reset_engine', 'advanced_engine'):
            path = registration[field]
            registered = self.checkout / path
            with registered.open('ab') as engine:
                engine.write(b'synthetic registered engine identity')
            registration['files'][path] = quad_scene.digest(registered)
            shutil.copy2(registered, engine_dir / registered.name)
        self.registration.write_text(json.dumps(registration))
        pin = quad_scene.digest(self.registration)
        expected, request = self.python_pass('search')
        output = self.outputs / 'external-search'
        message = dict(action='quad_perimeter_search', request_path=str(request), output=str(output))

        def reject(directory):
            result = self.calculate(message, pin, engine_dir=directory)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertFalse(output.exists())

        reject(None)
        reject(self.engine.parent)
        for name in ('quad_pass', 'quad_schedule'):
            with self.subTest(engine=name):
                engine = engine_dir / name
                saved = engine.with_suffix('.saved')
                engine.rename(saved)
                reject(engine_dir)
                engine.symlink_to(saved)
                reject(engine_dir)
                engine.unlink()
                shutil.copy2(saved, engine)
                with engine.open('ab') as stream:
                    stream.write(b'tampered external executable')
                reject(engine_dir)
                saved.replace(engine)
                mode = engine.stat().st_mode
                engine.chmod(0o600)
                reject(engine_dir)
                engine.chmod(mode)

        result = self.calculate(message, pin, engine_dir=engine_dir)
        self.assertEqual(result.returncode, 0, result.stdout[-500:] + result.stderr[-500:])
        self.assertEqual([json.loads(line) for line in result.stdout.splitlines()], self.events)
        self.assertEqual(self.contents(output), self.contents(expected))

    def test_scene_export_and_collision(self):
        source, _ = self.python_pass('scene')
        destination = self.outputs / 'export'
        destination.mkdir()
        existing = destination / 'pass-result.txt'
        existing.write_bytes(b'keep existing plan')
        self.reject(source, destination, self.pin)
        self.assertEqual(self.contents(destination), {existing.name: b'keep existing plan'})
        existing.unlink()
        self.accept(source, destination, self.pin)

    def test_perimeter_export_rejects_changed_request_engine_and_pin(self):
        source, request = self.python_pass('perimeter')
        destination = self.outputs / 'export'
        destination.mkdir()
        self.reject(source, destination, '0' * 64)
        self.assertEqual(self.contents(destination), {})

        original = request.read_bytes()
        request.write_bytes(original + b'\n')
        self.reject(source, destination, self.pin)
        self.assertEqual(self.contents(destination), {})
        request.write_bytes(original)
        self.accept(source, destination, self.pin)

        rejected = self.outputs / 'changed-engine'
        rejected.mkdir()
        with self.engine.open('ab') as stream:
            stream.write(b'different registered engine bytes')
        self.reject(source, rejected, self.pin)
        self.assertEqual(self.contents(rejected), {})

    def test_search_requires_bound_request_and_unambiguous_snapshot(self):
        source, _ = self.python_pass('search')
        destination = self.outputs / 'export'
        destination.mkdir()
        conflict = source / 'quad-snapshot.json'
        conflict.write_text('{}')
        self.reject(source, destination, self.pin)
        conflict.unlink()
        snapshot = source / 'pass-snapshot.json'
        original = snapshot.read_bytes()
        record = json.loads(original)
        del record['request_binding']
        snapshot.write_text(json.dumps(record))
        self.reject(source, destination, self.pin)
        self.assertEqual(self.contents(destination), {})
        snapshot.write_bytes(original)
        self.accept(source, destination, self.pin)

    def test_registered_advanced_calculation(self):
        self.compare_advanced(None)

    def test_registered_laboratory_calculation(self):
        for name in ('advanced-witch.json', 'advanced-witch-general-positive-form.json'):
            shutil.copy2(TOOL / 'examples' / name, self.tool / 'examples' / name)
        values = json.loads((self.tool / 'examples/advanced-witch-general-positive-form.json').read_text())
        self.compare_advanced(values)

    def test_staged_advanced_cursor_uses_child_and_parent_pins(self):
        engine_dir = (self.outputs.parent / 'advanced-engines').resolve()
        engine_dir.mkdir()
        parent = json.loads(self.registration.read_bytes())
        child = json.loads(self.advanced_registration.read_bytes())
        path = parent['advanced_engine']
        engine = self.checkout / path
        with engine.open('ab') as f:
            f.write(b'synthetic advanced identity')
        child['files'][path] = parent['files'][path] = quad_scene.digest(engine)
        self.registration.write_text(json.dumps(parent))
        child['parent_registration_sha256'] = self.pin = quad_scene.digest(self.registration)
        self.advanced_registration.write_text(json.dumps(child))
        self.advanced_pin = quad_scene.digest(self.advanced_registration)
        for field in ('advanced_engine', 'reset_engine'):
            shutil.copy2(self.checkout / parent[field], engine_dir)
        self.compare_advanced(None, engine_dir)

    def compare_advanced(self, values, engine_dir=None):
        expected, request = self.python_pass('advanced', values)
        output = self.outputs / 'rust-advanced'
        message = dict(action='advanced_witch', request_path=str(request), output=str(output), values=values)
        self.assertNotEqual(self.calculate(message, self.pin).returncode, 0)
        self.assertFalse(output.exists())
        result = self.calculate(message, self.advanced_pin, engine_dir=engine_dir)
        self.assertEqual(result.returncode, 0, result.stdout[-500:] + result.stderr[-500:])
        self.assertEqual(self.contents(output).keys(), self.contents(expected).keys())

        def normalized_report(report):
            for key in ('platform', 'processor', 'logical_cpus', 'elapsed_seconds',
                        'peak_rss_kib', 'python_cpu_seconds', 'rust_cpu_seconds'):
                report['conditions'].pop(key, None)
            return report

        def normalized_plan(plan):
            header, interpretation, provenance, rest = plan.split('\n', 3)
            summary, end = json.JSONDecoder().raw_decode(rest)
            return header, interpretation, provenance, normalized_report(summary), rest[end:]

        for name in ('pass-result.json', 'pass-result.txt'):
            with self.subTest(file=name):
                actual_text = (output / name).read_text()
                expected_text = (expected / name).read_text()
                if name.endswith('.json'):
                    self.assertEqual(normalized_report(json.loads(actual_text)),
                                     normalized_report(json.loads(expected_text)))
                else:
                    self.assertEqual(normalized_plan(actual_text), normalized_plan(expected_text))

        events = [json.loads(line) for line in result.stdout.splitlines()]
        self.assertEqual(events[-1]['plan'], (output / 'pass-result.txt').read_text())
        for stream in (events, self.events):
            stream[-1]['plan'] = normalized_plan(stream[-1]['plan'])
        self.assertEqual(events, self.events)

        for name in ('advanced-snapshot.json', 'pass-snapshot.json'):
            expected_snapshot = json.loads((expected / name).read_bytes())
            actual_snapshot = json.loads((output / name).read_bytes())
            if name == 'pass-snapshot.json':
                for directory, snapshot in ((output, actual_snapshot), (expected, expected_snapshot)):
                    self.assertEqual(snapshot.pop('outputs'),
                                     {file: quad_scene.digest(directory / file) for file in OUTPUTS})
            self.assertEqual(actual_snapshot, expected_snapshot)

        destination = self.outputs / 'advanced-calculation-export'
        destination.mkdir()
        self.accept(output, destination, self.advanced_pin)

    @unittest.skipUnless(DESKTOP, 'RNG_TEST_REGISTERED_DESKTOP is required')
    def test_registered_witch_preflight_keeps_action_readiness_independent(self):
        pass_actions = {'quad_scene', 'quad_perimeter', 'quad_perimeter_search'}
        actions = pass_actions | {'advanced_witch', 'arithmetic', 'quad_schedule'}
        missing = '0' * 64

        def preflight(pass_pin, ready):
            command = [Path(DESKTOP).resolve(), '--preflight-registered-witch', self.tool,
                       missing, missing, pass_pin, self.advanced_pin]
            result = subprocess.run(command, cwd=self.outputs, env={'PATH': ''}, text=True,
                                    capture_output=True, timeout=30)
            self.assertEqual(result.returncode, 1, (result.stdout, result.stderr))
            report = json.loads(result.stdout)
            strict = report.pop('strict_math')
            self.assertTrue(strict.startswith(('ready ', 'unavailable:')), strict)
            self.assertEqual(report.keys(), actions)
            for action, status in report.items():
                self.assertIsInstance(status, str)
                expected = 'ready ' if action in ready else 'unavailable:'
                self.assertTrue(status.startswith(expected), (action, status))

        preflight(self.pin, pass_actions | {'advanced_witch'})
        # A stale desktop session must fail before accepting a calculation
        # or copying results from a different parent registration.
        command = [Path(DESKTOP).resolve(), '--registered-witch-worker', 'advanced_witch',
                   self.tool, self.advanced_pin, missing]
        result = subprocess.run(command, input='{}\n', cwd=self.outputs, env={'PATH': ''},
                                text=True, capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 1)
        self.assertIn('parent differs', result.stderr)
        self.assertFalse(list(self.outputs.iterdir()))

        original = self.registration.read_bytes()
        self.registration.write_bytes(original + b'\n')
        new_pass_pin = quad_scene.digest(self.registration)
        preflight(new_pass_pin, pass_actions)

        self.registration.write_bytes(original)
        with self.engine.open('ab') as stream:
            stream.write(b'changed registered engine')
        preflight(self.pin, set())

    def test_advanced_export_requires_its_own_identity(self):
        source, _ = self.python_pass('advanced')
        destination = self.outputs / 'export'
        destination.mkdir()
        self.reject(source, destination, self.pin)
        self.assertEqual(self.contents(destination), {})
        marker = source / 'advanced-snapshot.json'
        original = marker.read_bytes()
        marker.unlink()
        self.reject(source, destination, self.advanced_pin)
        marker.write_bytes(original)
        self.accept(source, destination, self.advanced_pin)
        rejected = self.outputs / 'rejected'
        rejected.mkdir()
        with self.registration.open('ab') as parent:
            parent.write(b' ')
        self.reject(source, rejected, self.advanced_pin)
        self.assertEqual(self.contents(rejected), {})


if __name__ == '__main__':
    unittest.main()
