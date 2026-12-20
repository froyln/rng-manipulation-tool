"""Batch identity, complete enumeration, selection, and retained-artifact checks."""
import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import backend
import desktop_worker
import mob_batch
from combine import write_nbt

VALUES = dict(seed='7480190280633614536',mob='witch',x='0',z='0',radius='3',bound='64',view='10',players_min='1',players_max='1')


def scan(values):
    result=subprocess.run([str(backend.BINARY),'--mob-scan']+[values[k] for k in ('seed','mob','x','z','radius','bound','view')],text=True,capture_output=True,check=True)
    return [json.loads(line) for line in result.stdout.splitlines()]


class MobBatchTests(unittest.TestCase):
    def test_complete_scan_same_region_variants_and_exact_distance(self):
        events=scan(VALUES)
        candidates=[e for e in events if e['kind']=='candidate']
        self.assertEqual(events[-1],dict(kind='enumerated',visited=25,total=25,found=len(candidates)))
        self.assertEqual(len(candidates),len({c['id'] for c in candidates}))
        self.assertEqual(candidates[0]['id'],'2:1:224')
        self.assertEqual(candidates[0]['player'],[2616.5,175,1032.5])
        self.assertEqual(candidates[0]['target'],[2582,174,1100])
        self.assertGreater(sum(c['region']==[2,1] for c in candidates),1)
        for c in candidates:
            self.assertEqual(c['distance_squared_quarters'],int(4*(c['player'][0]**2+c['player'][2]**2)))
        self.assertGreater(scan(dict(VALUES,radius='25'))[-1]['found'],64)
        empty=scan(dict(VALUES,radius='0'))
        self.assertEqual(empty[-1]['found'],0)
        for x,z in [('-29000000','29000000'),('29000000','-29000000')]:
            self.assertEqual(scan(dict(VALUES,x=x,z=z,radius='0'))[-1]['visited'],1)

    def test_checks_all_rows_prioritizes_selection_and_keeps_one_artifact(self):
        raw=write_nbt({'Regions':(10,{})},root_name='')
        events=[]; order=[];selected=[None]
        def emit(kind,**fields):
            events.append(dict(kind=kind,**fields))
            if kind=='mobcandidate' and fields['candidate']['status']=='unchecked':
                selected[0]=fields['candidate']['id']
        def prepare(values,candidate_id):
            order.append(candidate_id)
            if len(order)==2:raise mob_batch.PlacementRejected('blocked')
            if len(order)==3:raise RuntimeError('scanner unavailable')
            return raw,'exact '+candidate_id
        with tempfile.TemporaryDirectory() as temp, patch.object(mob_batch,'prepare',side_effect=prepare):
            done=mob_batch.run(VALUES,'test',temp,emit,lambda:selected[0])
            self.assertEqual(order[0],selected[0])
            self.assertEqual(done['pending'],0)
            self.assertEqual(done['found'],done['accepted']+done['rejected']+done['errors'])
            self.assertEqual(done['rejected'],1)
            self.assertEqual(done['errors'],1)
            self.assertEqual(len(order),done['found'])
            self.assertEqual(len(list(Path(temp).glob('selected-*'))),1)
            artifact=next(e for e in events if e['kind']=='mobartifact')
            self.assertEqual(artifact['id'],selected[0])
            self.assertEqual(artifact['expected_sha256'], {
                path.name: hashlib.sha256(path.read_bytes()).hexdigest()
                for path in Path(artifact['directory']).iterdir()})
            self.assertEqual((Path(artifact['directory'])/backend.PLAN_NAME).read_text(),'exact '+selected[0])
            self.assertLess(next(i for i,e in enumerate(events) if e['kind']=='mobcandidate'), next(i for i,e in enumerate(events) if e['kind']=='mobartifact'))

    def test_more_than_64_candidates_are_checked_without_truncation(self):
        raw=write_nbt({'Regions':(10,{})},root_name='')
        with tempfile.TemporaryDirectory() as temp, patch.object(mob_batch,'prepare',return_value=(raw,'fixture')) as prepare:
            done=mob_batch.run(dict(VALUES,radius='25'),'large',temp,lambda *_args,**_kwargs:None,lambda:None)
            self.assertGreater(done['found'],64)
            self.assertEqual(done['accepted'],done['found'])
            self.assertEqual(prepare.call_count,done['found'])
            self.assertEqual(done['pending'],0)

    def test_output_ranking_precedes_distance_and_unknown_is_not_zero(self):
        common=dict(region=[0,0],bound=64,distance_squared_quarters=1)
        items=[dict(common,id='near-low',output_spawn_units=160),
               dict(common,id='far-high',output_spawn_units=176,distance_squared_quarters=100),
               dict(common,id='unknown',output_spawn_units=None)]
        self.assertEqual([r['id'] for r in sorted(items,key=mob_batch.rank_key)],['far-high','near-low','unknown'])
        items.append(dict(common,id='excavation',output_spawn_units=1000,clearance_blocks=1))
        self.assertEqual([r['id'] for r in sorted(items,key=mob_batch.rank_key)],['far-high','near-low','unknown','excavation'])

    def test_batch_settings_binding_and_seed_precision(self):
        token=mob_batch.fingerprint(VALUES)
        self.assertNotEqual(token,mob_batch.fingerprint(dict(VALUES,seed='7480190280633614537')))
        self.assertNotEqual(token,mob_batch.fingerprint(dict(VALUES,view='20')))
        self.assertEqual(token,mob_batch.fingerprint(dict(VALUES,max_clearance='1000')))
        self.assertNotEqual(token,mob_batch.fingerprint(dict(VALUES,max_clearance='999')))
        with self.assertRaisesRegex(ValueError,'no longer match'):
            desktop_worker.run(dict(action='mob_prepare',values=VALUES,batch='test',fingerprint='stale'))

    def test_cli_internal_failure_is_not_a_terrain_rejection(self):
        for reason, expected in [
            ('Shared detector export failed: Generated component at 1, 2, 3 conflicts',mob_batch.PlacementRejected),
            ('Shared detector export failed: ModuleNotFoundError: missing runtime',RuntimeError)]:
            result=subprocess.CompletedProcess([],1,'',reason)
            with patch.object(backend,'check_binary'), patch.object(subprocess,'run',return_value=result):
                with self.assertRaises(expected):mob_batch.prepare(VALUES,'2:1:224')

    def test_preparation_keeps_clearance_plan_and_hard_rejections(self):
        def component(args, **kwargs):
            output=Path(kwargs['input'].splitlines()[-1])
            output.mkdir()
            (output/backend.COMBINED_NAME).write_bytes(b'build')
            (output/'rng-combined-plan.txt').write_text('geometry unchanged')
            (output/backend.BULLET_GRID_NAME).write_bytes(b'grid')
            (output/backend.PLAN_NAME).write_text('geometry unchanged')
            return subprocess.CompletedProcess(args,0,'','')
        report='Terrain clearance blocks: 1\n  clear block ID 1 at (1, 2, 3)'
        with patch.object(backend,'check_binary'), patch.object(subprocess,'run',side_effect=component), \
             patch.object(backend,'combine',return_value=(b'build','geometry unchanged\n')), \
             patch.object(backend,'mark_structures',side_effect=lambda data,_:data), \
             patch.object(mob_batch,'mark_mob_clearance',side_effect=lambda data,plan:(data,plan)) as overlay, \
             patch.object(backend,'scan_terrain',return_value=(True,report)) as terrain:
            data, plan=mob_batch.prepare(VALUES,'2:1:224')
            self.assertEqual(data,b'build')
            terrain.assert_called_once_with(b'build','geometry unchanged\n',1000,generated_only=True)
            self.assertIn(report,plan)
            self.assertIn('geometry unchanged',plan)
            overlay.assert_called_once_with(b'build',plan)
            terrain.return_value=(False,'over limit or unsupported biome')
            with self.assertRaisesRegex(mob_batch.PlacementRejected,'over limit'):
                mob_batch.prepare(VALUES,'2:1:224')

    def test_clearance_count_reaches_batch_result(self):
        raw=write_nbt({'Regions':(10,{})},root_name='')
        events=[]
        with tempfile.TemporaryDirectory() as temp, patch.object(mob_batch,'prepare',return_value=(raw,'Terrain clearance blocks: 1000\n')):
            done=mob_batch.run(dict(VALUES,x='2560',z='1280',radius='0'),'clearance',temp,
                               lambda kind,**fields:events.append(json.loads(json.dumps(dict(kind=kind,**fields)))),lambda:None)
        accepted=[e['candidate'] for e in events if e['kind']=='mobcandidate' and e['candidate']['status']=='accepted']
        self.assertEqual(len(accepted),done['accepted'])
        self.assertTrue(accepted)
        self.assertTrue(all(c['clearance_blocks']==1000 and 'ranked below' in c['reason'] for c in accepted))

    def test_artifact_failure_rolls_back_owned_directory(self):
        with tempfile.TemporaryDirectory() as temp:
            dest=Path(temp)/'artifact'
            with patch.object(backend,'read_nbt',side_effect=ValueError('bad NBT')), self.assertRaises(ValueError):
                mob_batch.save_artifact(b'', 'plan', dest)
            self.assertFalse(dest.exists())

if __name__=='__main__': unittest.main()
