"""Compare Rust and Python desktop exports without the game runtime (Linux)."""
import hashlib
import json
import os
from pathlib import Path
import resource
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

TOOL = Path(__file__).resolve().parents[1]
PYTHON = [sys.executable, TOOL / 'desktop_worker.py']
RUST = ([Path(os.environ['RNG_TEST_DESKTOP']).resolve(), '--export-worker']
        if 'RNG_TEST_DESKTOP' in os.environ else [TOOL / 'worker/target/debug/rng-export-worker'])
REQUEST = dict(action='export', source='source', destination='dest')
PLAN = 'rng-finder-plan.txt'
NATIVE = 'rng-combined.litematic'
LEGACY = 'rng-combined.schematic'
MISSING = dict(kind='error', field=None, batch=None,
               message='Completed candidate files are missing. Find the candidate again.')


def limit_output():
    signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
    resource.setrlimit(resource.RLIMIT_FSIZE, (512, 512))


class ExportTests(unittest.TestCase):
    def prepare(self, name=NATIVE, plan=b'Player position: -1, 2, 3\r\n'):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.source = self.root / 'source'
        self.dest = self.root / 'dest'
        self.source.mkdir()
        self.dest.mkdir()
        self.files = {name: b'\x00\xffsynthetic', PLAN: plan}
        for key, data in self.files.items():
            (self.source / key).write_bytes(data)
        self.hashes = {k: hashlib.sha256(v).hexdigest() for k, v in self.files.items()}

    def invoke(self, command, *, cancel=False, limited=False, on_start=None, **fields):
        request = dict(REQUEST, expected_sha256=self.hashes)
        request.update(fields)
        start = time.monotonic()
        with subprocess.Popen(command, cwd=self.root, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, preexec_fn=limit_output if limited else None) as child:
            try:
                child.stdin.write(json.dumps(request).encode() + b'\n')
                child.stdin.close()
                if cancel or on_start:
                    while not (self.dest / NATIVE).exists():
                        if child.poll() is not None or time.monotonic() - start > 5:
                            self.fail('Worker never started copying')
                    if on_start:
                        child.send_signal(signal.SIGSTOP)
                        os.waitpid(child.pid, os.WUNTRACED)
                        on_start()
                        child.send_signal(signal.SIGCONT)
                    if cancel:
                        child.terminate()
                # Each fixture emits one short event that fits in the pipe.
                while True:
                    pid, status, usage = os.wait4(child.pid, os.WNOHANG)
                    if pid:
                        break
                    if time.monotonic() - start > 10:
                        self.fail('Worker did not exit')
                    time.sleep(0.0005)
                child.returncode = os.waitstatus_to_exitcode(status)
                stdout = child.stdout.read()
            finally:
                if child.returncode is None:
                    child.kill()
        elapsed = (time.monotonic() - start) * 1000
        event = json.loads(stdout)
        self.assertEqual(child.returncode, int(event['kind'] == 'error'), event)
        if 'EXPORT_METRICS' in os.environ:
            print(command[0], event['kind'], round(elapsed, 2), 'ms', usage.ru_maxrss, 'KiB')
        return event

    def contents(self):
        return {p.name: p.read_bytes() for p in self.dest.iterdir()}

    def test_pairs_and_retry(self):
        for command in (PYTHON, RUST):
            for name in (NATIVE, LEGACY):
                self.prepare(name)
                expected = dict(kind='exported', paths=['dest/' + name, 'dest/' + PLAN])
                self.assertEqual(self.invoke(command), expected)
                self.assertEqual(self.contents(), self.files)
                self.assertEqual(self.invoke(command)['kind'], 'error')
                self.assertEqual(self.contents(), self.files)

    def test_collisions_and_missing(self):
        for command in (PYTHON, RUST):
            for name in (NATIVE, PLAN):
                self.prepare()
                (self.dest / name).write_bytes(b'original')
                self.assertEqual(self.invoke(command)['kind'], 'error')
                self.assertEqual(self.contents(), {name: b'original'})
                self.prepare()
                (self.source / name).unlink()
                self.assertEqual(self.invoke(command), MISSING)
                self.assertEqual(self.contents(), {})
            self.prepare()
            (self.source / LEGACY).touch()
            self.assertEqual(self.invoke(command), MISSING)
            self.assertEqual(self.contents(), {})

    def test_interrupted_pair(self):
        for command in (PYTHON, RUST):
            self.prepare(plan=b'x' * 4096)
            self.assertEqual(self.invoke(command, limited=True)['kind'], 'error')
            self.assertEqual(self.contents(), {})
            self.prepare()
            with (self.source / NATIVE).open('wb') as artifact:
                artifact.truncate(64 << 20)
            self.hashes[NATIVE] = hashlib.sha256(bytes(64 << 20)).hexdigest()
            self.assertEqual(self.invoke(command, cancel=True), dict(kind='cancelled', batch=None))
            self.assertEqual(self.contents(), {})

    def test_reprepared_candidate_exports_with_worker_hashes(self):
        sys.path.insert(0, str(TOOL))
        self.addCleanup(sys.path.pop, 0)
        import desktop_worker
        import mob_batch
        from combine import write_nbt

        self.prepare()
        values = desktop_worker.validate('Mob', dict(
            seed='123', x='0', z='0', radius='0', view='10', bound='64',
            players_min='1', players_max='1', mob='witch'))
        data = write_nbt({'Regions': (10, {})}, root_name='')
        plan = 'Player position: -1, 2, 3\nTerrain clearance required: 0 blocks…\n'
        with patch.object(mob_batch, 'prepare', return_value=(data, plan)):
            event = desktop_worker.run(dict(
                action='mob_prepare', batch='fixture', id='selected', values=values,
                fingerprint=mob_batch.fingerprint(values), output=str(self.root / 'prepared')))
        result = self.invoke(RUST, source=event['directory'], expected_sha256=event['expected_sha256'])
        self.assertEqual(result['kind'], 'exported')
        self.assertEqual(self.contents(), {NATIVE: data, PLAN: plan.encode()})

    def test_replaced_files_during_copy(self):
        def replace_output():
            (self.dest / NATIVE).unlink()
            (self.dest / NATIVE).write_bytes(b'keep')

        def replace_source():
            (self.source / PLAN).write_bytes(b'changed after export started')

        for change in (replace_output, replace_source):
            self.prepare()
            with (self.source / NATIVE).open('wb') as artifact:
                artifact.truncate(16 << 20)
            self.hashes[NATIVE] = hashlib.sha256(bytes(16 << 20)).hexdigest()
            event = self.invoke(RUST, on_start=change)
            self.assertEqual(event['kind'], 'error')
            self.assertEqual(self.contents(), {NATIVE: b'keep'} if change == replace_output else {})

    def test_native_rejections(self):
        for prefix in ('advanced', 'pass', 'quad', 'arithmetic'):
            self.prepare()
            (self.source / (prefix + '-snapshot.json')).touch()
            self.assertEqual(self.invoke(RUST)['kind'], 'error')
            self.assertEqual(self.contents(), {})
        self.prepare(plan=b'Finite populated inventory JSON:\r\n{}')
        self.assertEqual(self.invoke(RUST)['kind'], 'error')
        self.assertEqual(self.contents(), {})
        self.prepare()
        for fields in (dict(action='search'), dict(expected_sha256={}),
                       dict(expected_sha256=None), dict(fingerprint='stale')):
            self.assertEqual(self.invoke(RUST, **fields)['kind'], 'error')
            self.assertEqual(self.contents(), {})

    def test_pinned_bytes_required_by_both_export_routes(self):
        for command in (PYTHON, RUST):
            for name in (NATIVE, PLAN):
                self.prepare()
                (self.source / name).write_bytes(b'stale')
                event = self.invoke(command)
                self.assertEqual(event['kind'], 'error')
                self.assertIn('Candidate changed', event['message'])
                self.assertEqual(self.contents(), {})

    def test_native_rejects_symlink_to_pinned_bytes(self):
        self.prepare()
        target = self.root / 'copied-plan.txt'
        (self.source / PLAN).rename(target)
        (self.source / PLAN).symlink_to(target)
        self.assertEqual(self.invoke(RUST), MISSING)
        self.assertEqual(self.contents(), {})


if __name__ == '__main__':
    unittest.main()
