"""Compare standalone generated inventory, full plans and artifacts through both workers."""
import gzip
import hashlib
import json
import os
import struct
import zlib
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
import candidate_batch
import backend
import fresh_cleanup
from combine import read_nbt, write_nbt


def snapshot(world):
    return {p: hashlib.sha256(p.read_bytes()).digest() for p in world.rglob('*') if p.is_file()}


def make_save(root, mode, values, shift):
    """Generate only the requested tick footprint. No real save is accessed."""
    output = root / 'template'
    subprocess.run(candidate_batch.command(mode, values, output), env=backend.assembly_env(),
                   capture_output=True, check=True, timeout=120)
    _, plan = backend.prepared_files(output, shift)
    world = root / 'save'
    (world / 'region').mkdir(parents=True)
    level = dict(RandomSeed=(4, int(values['seed'])), Time=(4, 123), DataVersion=(3, 1343))
    (world / 'level.dat').write_bytes(write_nbt({'Data': (10, level)}))
    regions = {}
    for index, (x, _, z) in enumerate(fresh_cleanup.footprint(mode, plan)):
        region = regions.setdefault((x // 32, z // 32), bytearray(8192))
        sections = []
        if index == 0:
            blocks = bytearray(4096)
            blocks[300:304] = bytes([2, 18, 11, 10])
            sections.append(dict(Y=(1, 0), Blocks=(7, blocks), Data=(7, bytes(2048))))
        chunk = dict(xPos=(3, x), zPos=(3, z), Sections=(9, (10, sections)))
        payload = zlib.compress(gzip.decompress(write_nbt({'Level': (10, chunk)})))
        entry = struct.pack('>IB', len(payload) + 1, 2) + payload
        assert len(entry) <= 4096
        struct.pack_into('>I', region, (x % 32 + z % 32 * 32) * 4, len(region) // 4096 * 256 + 1)
        region.extend(entry.ljust(4096, bytes(1)))
    for (x, z), raw in regions.items():
        (world / 'region' / f'r.{x}.{z}.mca').write_bytes(raw)
    return world


class InventoryTests(unittest.TestCase):
    def compare(self, mode, rx, rz, shift, saved=False, **options):
        values = dict(seed='12345', x=str(rx * 1280), z=str(rz * 1280), view='10',
                      radius='0', world='', max_clearance='0')
        values.update(options)
        results = []
        with tempfile.TemporaryDirectory() as tmp:
            if saved:
                world = make_save(Path(tmp), mode, values, shift)
                before = snapshot(world)
                values['world'] = str(world)
            request = dict(action='mob_prepare', batch='inventory', mode=mode, values=values,
                           fingerprint=candidate_batch.fingerprint(mode, values),
                           id=f'{rx}:{rz}:{shift}')
            rust = ([os.environ['RNG_TEST_DESKTOP'], '--batch-worker'] if os.environ.get('RNG_TEST_DESKTOP')
                    else [TOOL / 'batch/target/release/rng-batch'])
            for name, cmd in [('python', [sys.executable, TOOL / 'desktop_worker.py']), ('rust', rust)]:
                directory = Path(tmp) / name
                result = subprocess.run(cmd, input=json.dumps(dict(request,output=str(directory)))+'\n',
                    text=True, capture_output=True, timeout=300, cwd=tmp)
                self.assertEqual(result.returncode, 0, result.stdout[:800]+result.stderr[-800:])
                event = json.loads(result.stdout)
                self.assertEqual(event['kind'], 'mobartifact')
                self.assertEqual(event.pop('directory'), str(directory))
                self.assertEqual(event['plan'], (directory / 'rng-finder-plan.txt').read_text())
                self.assertEqual('Populated reference UNAVAILABLE:' in event['plan'], not saved and not values.get('exact'))
                if not values.get('exact'):
                    self.assertIn('Generated cleanup: INCOMPLETE', event['plan'])
                event.pop('expected_sha256')
                if saved:
                    self.assertTrue('Saved census JSON:' in event['plan'])
                    self.assertEqual(snapshot(world), before)
                native = saved and mode == 'Gold'
                filename = 'rng-combined.litematic' if native else 'rng-combined.schematic'
                data = read_nbt((directory / filename).read_bytes(), root_name=None if native else 'Schematic')
                results.append((event,data))
            a,b=results
            first,second = a[0].pop('plan'),b[0].pop('plan')
            if first != second:
                i=next((i for i,(x,y) in enumerate(zip(first,second)) if x!=y),min(len(first),len(second)))
                self.fail(f'Plan offset {i}: {first[max(0,i-60):i+120]!r} vs {second[max(0,i-60):i+120]!r}')
            self.assertEqual(a[0],b[0])
            self.assertTrue(a[1]==b[1], 'Decoded schematic differs')

    def test_iron(self):
        self.compare('Iron', -18, 40, 96)

    def test_scheduled(self):
        self.compare('Gold', 6, 7, 96, difficulty='3', successes='1/3', advances='0', exact=False)

    def test_saved_gold(self):
        self.compare('Gold', 6, 7, 96, saved=True, difficulty='3', successes='1/3', advances='0', exact=False)

    def test_saved_iron(self):
        self.compare('Iron', -18, 40, 96, saved=True)

    def test_exact(self):
        self.compare('Gold', 2, 2, 96, difficulty='3', successes='1/3', advances='29', exact=True, seed='553')

if __name__ == '__main__':
    unittest.main()
