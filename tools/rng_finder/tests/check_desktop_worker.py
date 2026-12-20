"""Headless protocol, parity and data-loss checks; no display or terrain required."""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import backend
from combine import write_nbt
import desktop_worker as worker


class DesktopWorkerTests(unittest.TestCase):
    def test_removed_nether_actions_are_rejected(self):
        for task in ('forecast', 'restore', 'run'):
            with self.subTest(task=task), self.assertRaisesRegex(ValueError, 'Unknown desktop action'):
                worker.run(dict(action='nether', task=task, values={}))

    def test_pinned_export_rejects_stale_files_and_missing_population_marker(self):
        import mob_batch
        with tempfile.TemporaryDirectory() as temp:
            source, dest = Path(temp) / 'src', Path(temp) / 'dst'
            source.mkdir()
            dest.mkdir()
            (source / backend.COMBINED_NAME).write_bytes(b'build')
            (source / backend.PLAN_NAME).write_text('plan')
            request = dict(action='export', source=source, destination=dest,
                           expected_sha256=mob_batch.artifact_hashes(backend.COMBINED_NAME, b'build', 'plan'))
            with self.assertRaisesRegex(ValueError, 'marker missing'):
                worker.run(dict(request, require_populated=True))
            (source / backend.PLAN_NAME).write_text('changed')
            with self.assertRaisesRegex(ValueError, 'Candidate changed'):
                worker.run(request)
            self.assertEqual(list(dest.iterdir()), [])
            (source / backend.PLAN_NAME).write_text('plan')
            self.assertEqual(worker.run(request)['kind'], 'exported')

    def test_validation(self):
        values = dict(seed='hello', x='0', z='0', radius='25', view='10', difficulty='3',
                      successes='3/3', advances='999', exact=False, exclude_region=['-1', '2'])
        checked = worker.validate('Gold', values)
        self.assertEqual(checked['advances'], '0')
        self.assertEqual(checked['exclude_region'], ('-1', '2'))
        self.assertEqual(values['advances'], '999')
        for key, value in [('view','2'), ('seed','a\nb'), ('successes','4/3'), ('exact','false')]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                worker.validate('Gold', dict(values, **{key:value}))

    def test_all_modes_reuse_exact_bytes(self):
        common=dict(seed='12345',x='0',z='0',radius='25',view='10',mob='witch',bound='64',
                    players_min='1',players_max='1',ore='diamond',level='3',target='4',
                    difficulty='3',advances='0',successes='1/3')
        plan='Combined schematic minimum corner: -10, 20, 30\nPlayer position: -1.5, 70, 2.5\nMansion region: -1, 2\nTerrain candidate index: 7\n'
        for mode, name in [('Mob','calculate'),('Fortune','calculate_fortune'),('Iron','calculate_golem'),('Gold','calculate_portal')]:
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as temp:
                data=write_nbt({'Regions':(10,{})},root_name='')
                source=Path(temp)/'source';destination=Path(temp)/'dest';destination.mkdir()
                with patch.object(backend,name,return_value=(data,plan)) as calculate, patch.object(worker,'emit'):
                    result=worker.run(dict(action='search',mode=mode,values=common,output=str(source)))
                self.assertTrue(calculate.called)
                self.assertEqual(result['index'],7)
                self.assertEqual(result['coordinates'][1]['xyz'],['-1.5','70','2.5'])
                self.assertEqual(result['region'],['-1','2'])
                worker.export_files(source,destination)
                self.assertEqual({p.name for p in destination.iterdir()}, {'rng-combined.litematic', backend.PLAN_NAME})
                self.assertEqual((destination/'rng-combined.litematic').read_bytes(),data)
                self.assertEqual((destination/backend.PLAN_NAME).read_text(),plan)
                (source/'rng-combined.litematic').write_bytes(b'changed')
                with self.assertRaises(FileExistsError):worker.export_files(source,destination)
                self.assertEqual((destination/backend.PLAN_NAME).read_text(),plan)
                self.assertEqual((destination/'rng-combined.litematic').read_bytes(),data)

    def test_mob_clearance_limit_and_export_requirement(self):
        values=dict(seed='12345',x='0',z='0',radius='0',view='10',mob='witch',bound='64',players_min='1',players_max='1')
        self.assertEqual(worker.validate('Mob',values)['max_clearance'],'1000')
        for limit in ('0','1000','1000000'):
            self.assertEqual(worker.validate('Mob',dict(values,max_clearance=limit))['max_clearance'],limit)
        for limit in ('-1','1000001','1.5',''):
            with self.assertRaises(worker.InputError):worker.validate('Mob',dict(values,max_clearance=limit))
        warning='Terrain clearance required: remove or drain 1000 generated terrain blocks before building.'
        self.assertIn(warning,worker.summary(warning)['requirements'])
        overlay='Terrain removal overlay: 1000 exact red-concrete markers in separate Terrain_Clearance subregions.'
        instruction='Terrain_Clearance subregions are PREVIEW ONLY. Disable them before placing the farm.'
        summary=worker.summary('Litematic placement origin: -32, 64, -16 (unchanged farm anchor)\n'+overlay+'\n'+instruction)
        self.assertEqual(summary['coordinates'][0]['xyz'],['-32','64','-16'])
        self.assertEqual(summary['requirements'],[overlay,instruction])

    def test_anchored_start_coordinates_and_portal_requirement(self):
        portal = 'Original grid portal strip: X=3324, Y=175, Z=1478..1480.'
        plan = ('Grid type: bullet hopper anchored\n'
                'Player position: 2616.5, 175, 1032.5\n'
                'First use the separate original grid control platform at 3321.5, 175, 1479.5.\n'
                + portal + '\n')
        result = worker.summary(plan)
        self.assertEqual(result['coordinates'], [
            dict(label='Player / AFK', xyz=['2616.5', '175', '1032.5']),
            dict(label='Start platform', xyz=['3321.5', '175', '1479.5'])])
        self.assertIn(portal, result['requirements'])
        self.assertEqual(len(worker.summary(plan.replace(' anchored', ''))['coordinates']), 1)

    def test_partial_export_rolls_back_only_new_files(self):
        with tempfile.TemporaryDirectory() as temp:
            source=Path(temp)/'source';source.mkdir();destination=Path(temp)/'dest';destination.mkdir()
            (source/'rng-combined.schematic').write_bytes(b'candidate')
            (source/backend.PLAN_NAME).write_text('plan')
            (destination/backend.PLAN_NAME).write_text('existing user plan')
            with self.assertRaises(FileExistsError):worker.export_files(source,destination)
            self.assertFalse((destination/'rng-combined.schematic').exists())
            self.assertEqual((destination/backend.PLAN_NAME).read_text(),'existing user plan')

    def test_saved_world_selection_reads_seed_without_changes(self):
        with tempfile.TemporaryDirectory() as temp:
            world=Path(temp); (world/'region').mkdir()
            raw=write_nbt({'Data':(10,{'DataVersion':(3,1343),'RandomSeed':(4,12345),'Time':(4,0)})},root_name='')
            (world/'level.dat').write_bytes(raw)
            result=worker.run(dict(action='world',path=temp))
            self.assertEqual(result['seed'],'12345')
            self.assertEqual((world/'level.dat').read_bytes(),raw)
            self.assertEqual(list((world/'region').iterdir()),[])

    def test_protocol_errors_are_structured(self):
        process=subprocess.run([sys.executable,str(Path(worker.__file__))],input=json.dumps({'action':'invalid'}),text=True,capture_output=True)
        self.assertEqual(process.returncode,1)
        self.assertEqual(json.loads(process.stdout)['kind'],'error')

    def test_headless_import(self):
        subprocess.run([sys.executable,'-c',"import desktop_worker,sys; assert 'tkinter' not in sys.modules"],cwd=Path(worker.__file__).parent,check=True)


if __name__=='__main__':unittest.main()
