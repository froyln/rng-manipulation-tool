"""Compare CLI and desktop seed readers with the Python worker on synthetic saves."""
import gzip
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
from combine import write_nbt

PYTHON = [sys.executable, TOOL / 'desktop_worker.py']
DESKTOP = Path(os.environ.get('RNG_TEST_DESKTOP', TOOL / 'desktop/target/debug/rng-finder-desktop'))
RUST = [DESKTOP.resolve(), '--world-worker']
CLI = TOOL / 'target/release/rng-finder'
CAP = 4 * 1024 * 1024


class WorldTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.world = self.root / 'Test save 🌲'
        self.world.mkdir()
        self.region = self.world / 'region'
        self.region.mkdir()
        self.level = self.world / 'level.dat'
        self.data = {'DataVersion': (3, 1343), 'RandomSeed': (4, -12345), 'Time': (4, 12)}
        self.env = dict(os.environ, HOME=str(self.root), USERPROFILE=str(self.root))

    def encode(self):
        return write_nbt({'Data': (10, self.data)}, root_name='Level')

    def invoke(self, command, path=None):
        request = dict(action='world', path=str(self.world.name if path is None else path))
        result = subprocess.run(command, cwd=self.root, input=json.dumps(request) + '\n',
                                env=self.env,
                                text=True, capture_output=True, timeout=15)
        event = json.loads(result.stdout)
        self.assertEqual(result.returncode, int(event['kind'] == 'error'), result.stderr)
        return event

    def invoke_cli(self, *paths):
        return subprocess.run([CLI, '--world-seed', *paths], cwd=self.root,
                              env=dict(self.env, PATH=''), capture_output=True, timeout=15)

    def world_state(self):
        state = {}
        for path in (self.world, *self.world.rglob('*')):
            metadata = path.stat()
            contents = path.read_bytes() if path.is_file() else None
            state[path.relative_to(self.world)] = (metadata.st_mode, metadata.st_mtime_ns, contents)
        return state

    def check_good_save(self, path=None, *, seed=-12345):
        before = self.world_state()
        expected = dict(kind='world', path=str(self.world.resolve()), seed=str(seed))
        for command in (PYTHON, RUST):
            with self.subTest(command=command, path=path):
                self.assertEqual(self.invoke(command, path), expected)
                self.assertEqual(self.world_state(), before)
        with self.subTest(command=CLI, path=path):
            result = self.invoke_cli(self.world.name if path is None else path)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout, f'{seed}\n'.encode('ascii'))
            self.assertEqual(result.stderr, b'')
            self.assertEqual(self.world_state(), before)

    def check_cli_error(self, *paths):
        before = self.world_state()
        result = self.invoke_cli(*paths)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, b'')
        self.assertTrue(result.stderr.strip())
        self.assertEqual(self.world_state(), before)

    def check_error(self, message='', *, path=None):
        before = self.world_state()
        for command in (PYTHON, RUST):
            with self.subTest(command=command, path=path):
                event = self.invoke(command, path)
                self.assertEqual(event['kind'], 'error')
                self.assertIn(message, event['message'])
                self.assertIsNone(event['field'])
                self.assertIsNone(event['batch'])
                self.assertEqual(self.world_state(), before)
        with self.subTest(command=CLI, path=path):
            self.check_cli_error(self.world.name if path is None else path)

    def test_cli_usage_errors(self):
        self.level.write_bytes(self.encode())
        for paths in ((), ('',), (self.world.name, 'extra')):
            with self.subTest(paths=paths):
                self.check_cli_error(*paths)

    def test_signed_seeds_and_version_fallback(self):
        self.data['GameRules'] = (10, {'customRule': (8, 'a\0🌲')})
        self.data['Version'] = (10, {'Id': (3, 0)})
        for seed in (-(1 << 63), 0, (1 << 63) - 1):
            with self.subTest(seed=seed):
                self.data['RandomSeed'] = (4, seed)
                self.level.write_bytes(self.encode())
                self.check_good_save(seed=seed)
        del self.data['DataVersion']
        self.data['Version'] = (10, {'Id': (3, 1343)})
        self.level.write_bytes(self.encode())
        self.check_good_save(seed=seed)

    def test_paths(self):
        self.level.write_bytes(self.encode())
        self.check_good_save(self.world / 'region' / '..')
        self.check_good_save('~/' + self.world.name)
        alias = self.root / 'alias'
        try:
            alias.symlink_to(self.world, target_is_directory=True)
        except (NotImplementedError, OSError) as error:
            self.skipTest(str(error))
        self.check_good_save(alias)

    def test_save_folder_requirements(self):
        self.check_error('level.dat and region/')
        self.level.mkdir()
        self.check_error('level.dat and region/')
        self.level.rmdir()
        self.level.write_bytes(self.encode())
        self.region.rmdir()
        self.check_error('level.dat and region/')
        self.region.touch()
        self.check_error('level.dat and region/')
        self.check_error('level.dat and region/', path='missing')

    def test_level_validation(self):
        data = self.data
        cases = (
            ({}, 'missing Data compound'),
            ({'Data': (8, 'wrong type')}, 'missing Data compound'),
            ({'Data': (10, {key: data[key] for key in data if key != 'RandomSeed'})}, 'missing seed or time'),
            ({'Data': (10, {key: data[key] for key in data if key != 'Time'})}, 'missing seed or time'),
            ({'Data': (10, dict(data, DataVersion=(3, 1344), Version=(10, {'Id': (3, 1343)})))},
             'DataVersion 1343'),
            ({'Data': (10, dict(data, GameRules=(8, 'wrong type')))}, ''),
        )
        for root, message in cases:
            with self.subTest(root=root):
                self.level.write_bytes(write_nbt(root, root_name=''))
                self.check_error(message)

    def test_byte_caps_and_gzip_integrity(self):
        compressed = self.encode()
        raw = gzip.decompress(compressed)
        self.data['Padding'] = (7, b'')
        self.data['Padding'] = (7, bytes(CAP - len(gzip.decompress(self.encode()))))
        self.level.write_bytes(self.encode())
        self.check_good_save()
        cases = (
            (b'', 'level.dat is empty'),
            (bytes(CAP + 1), 'level.dat exceeds byte cap'),
            (gzip.compress(bytes(CAP + 1)), 'compressed NBT exceeds byte cap'),
            (compressed[:-1], 'compressed NBT'),
            (compressed + b'\0', 'compressed NBT'),
            (compressed + gzip.compress(b''), 'compressed NBT'),
            (compressed[:-8] + bytes(8), ''),
            (gzip.compress(raw + b'\0'), 'Trailing NBT data'),
            (gzip.compress(raw[:-1]), ''),
        )
        for index, (payload, message) in enumerate(cases):
            with self.subTest(index=index):
                self.level.write_bytes(payload)
                self.check_error(message)


if __name__ == '__main__':
    unittest.main()
