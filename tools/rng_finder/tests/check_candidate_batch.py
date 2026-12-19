"""Complete multi-mode enumeration, exact identity/export and shared batch failures."""
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import backend
import candidate_batch as batch
import desktop_worker
import mob_batch
import combined_litematic as native
from combine import read_nbt, write_nbt
import check_mob_clearance_litematic as clearance_tests
from check_mob_clearance_litematic import decode

VALUES = dict(seed='12345', x='0', z='0', radius='2', view='10', ore='diamond', level='3', target='4',
              advances='0', difficulty='3', successes='1/3', exact=False, world='', max_clearance='1000')


def scan(mode, values):
    result = subprocess.run(batch.command(mode, values, '-') + ['--candidate-scan'],
                            capture_output=True, text=True, check=True)
    return [json.loads(line) for line in result.stdout.splitlines()]


class CandidateBatchTests(unittest.TestCase):
    def setUp(self):
        runtime = patch('fresh_cleanup.runtime_identity', return_value=('0' * 64, 'test-fixture'))
        runtime.start()
        self.addCleanup(runtime.stop)
        # Generator output is covered by test_fresh_cleanup and the opt-in real smoke check.
        self.generated = patch('fresh_cleanup.generated', return_value=dict(materials={}, records=[]))
        self.generated.start()
        self.addCleanup(self.generated.stop)

    def test_complete_enumeration_and_known_references(self):
        for mode, values in [('Fortune', VALUES), ('Iron', dict(VALUES, radius='128')),
                             ('Gold', dict(VALUES, seed='171656809007210', successes='2/3', radius='0')),
                             ('Gold', dict(VALUES, seed='84785424703645', successes='3/3', radius='0'))]:
            with self.subTest(mode=mode):
                events = scan(mode, values)
                total = 1 + 2 * int(values['radius']) * (int(values['radius']) + 1)
                self.assertEqual(events[-1], dict(kind='enumerated', visited=total, total=total))
                self.assertEqual([e['visited'] for e in events if e['kind']=='enumeration'], list(range(total)))
                rows = [e for e in events if e['kind']=='candidate']
                self.assertTrue(rows)
                self.assertEqual(len(rows), len({r['id'] for r in rows}))
                if mode=='Fortune': self.assertEqual(rows[0]['id'], '0:-1:0')
                if mode=='Gold': self.assertEqual(rows[0]['id'], '0:0:0')
                for row in rows:
                    self.assertIsNone(row['output_spawn_units'])
                    self.assertEqual(row['distance_squared_quarters'],
                                     int(4*sum((row['player'][a]-int(values[k]))**2 for a,k in [(0,'x'),(2,'z')])))
                    variants = list(batch.expand(mode, row))
                    self.assertEqual(len(variants), 5 if mode=='Gold' else 6)
                    self.assertEqual(variants[-1]['target'][1]-row['target'][1], 128 if mode=='Gold' else 160)
        empty = scan('Fortune', dict(VALUES, radius='0'))
        self.assertFalse(any(e['kind']=='candidate' for e in empty))
        large = scan('Fortune', dict(VALUES, radius='25'))
        self.assertGreater(sum(e['kind']=='candidate' for e in large), 64)

    def test_each_relevant_setting_invalidates_identity(self):
        for mode, keys in batch.KEYS.items():
            values=desktop_worker.validate(mode, VALUES)
            token=batch.fingerprint(mode, values)
            for key in keys + ('max_clearance',):
                changed=dict(values, **{key: not values[key] if isinstance(values[key], bool) else str(values[key])+'1'})
                self.assertNotEqual(token,batch.fingerprint(mode,changed), (mode,key))
            with self.assertRaisesRegex(ValueError, 'no longer match'):
                desktop_worker.run(dict(action='mob_prepare',mode=mode,values=values,batch='x',fingerprint='stale'))
            for limit in ('-1','1000001','1.1'):
                with self.assertRaises(desktop_worker.InputError):
                    desktop_worker.validate(mode,dict(VALUES,max_clearance=limit))
            with self.assertRaisesRegex(ValueError, 'outside'):
                batch.prepare(mode,values,'999:999:0')

    def test_shared_checks_complete_without_truncation_and_report_failures(self):
        events=[];calls=[]
        raw=write_nbt({'Regions':(10,{})},root_name='')
        def prepare(mode, values, candidate_id):
            calls.append(candidate_id)
            if len(calls)==2: raise mob_batch.PlacementRejected('bedrock or limit')
            if len(calls)==3: raise RuntimeError('scanner unavailable')
            return raw,'Terrain clearance blocks: 1\n'
        with tempfile.TemporaryDirectory() as temp, patch.object(batch,'prepare',side_effect=prepare):
            done=batch.run('Fortune',dict(VALUES,radius='25'),'all',temp,
                           lambda kind,**fields: events.append(json.loads(json.dumps(dict(kind=kind,**fields)))),lambda:None)
        self.assertGreater(done['found'],64)
        self.assertEqual(len(calls),done['found'])
        self.assertEqual(done['found'],done['accepted']+done['rejected']+done['errors'])
        self.assertEqual((done['pending'],done['rejected'],done['errors']),(0,1,1))
        failures=[e['candidate']['reason'] for e in events if e['kind']=='mobcandidate' and e['candidate']['status'] in ('error','rejected')]
        self.assertEqual(failures,['bedrock or limit','scanner unavailable'])
        items=[dict(id=str(i),region=[0,0],bound=0,distance_squared_quarters=dist,clearance_blocks=count)
               for i,(dist,count) in enumerate([(1,5),(100,0),(4,0),(0,1000)])]
        self.assertEqual([r['id'] for r in sorted(items,key=mob_batch.rank_key)],['2','1','3','0'])

    def test_exact_region_height_and_unchanged_arithmetic_plan(self):
        cases=[('Fortune', VALUES, '0:-1:32'),
               ('Gold', dict(VALUES,seed='171656809007210',successes='2/3',radius='0'), '0:0:32'),
               ('Gold', dict(VALUES,seed='553',successes='1/3',exact=True,advances='29',x='2560',z='2560',radius='0'), '2:2:32')]
        iron=next(e for e in scan('Iron',dict(VALUES,radius='128')) if e['kind']=='candidate')
        cases.append(('Iron',dict(VALUES,radius='128'),iron['id'].rsplit(':',1)[0]+':32'))
        for mode,values,candidate_id in cases:
            with self.subTest(mode=mode), patch.object(backend,'scan_terrain',return_value=(True,'Terrain clearance blocks: 0')) as terrain:
                raw,plan=batch.prepare(mode,values,candidate_id)
                rx,rz,shift=map(int,candidate_id.split(':'))
                self.assertIn(f'Mansion region: {rx}, {rz}',plan)
                self.assertIn(f'{mode} candidate ID: {candidate_id}',plan)
                self.assertIn('Vertical placement shift: +32',plan)
                self.assertIn(batch.fingerprint(mode,values),plan)
                self.assertEqual(terrain.call_args.args[2],1000)
                self.assertTrue(terrain.call_args.kwargs['generated_only'])
                self.assertIn('Maximum terrain clearance: 1000',plan)
                row=next(e for e in scan(mode,values) if e['kind']=='candidate' and e['region']==[rx,rz])
                variant=next(e for e in batch.expand(mode,row) if e['id']==candidate_id)
                player=re.search(r'^(?:Suggested mining/player position|Suggested player position|Player position): ([^\n]+)',plan,re.M)
                actual=[float(v) for v in re.match(r'(-?[\d.]+), (-?[\d.]+), (-?[\d.]+)',player[1]).groups()]
                self.assertEqual(variant['player'],actual)
                root=read_nbt(raw)
                if mode=='Gold':
                    self.assertEqual(root['Blocks'][1].count(90),4096)
                    self.assertIn(f"at least {values['successes']} successful portal random ticks",plan)
                    if values.get('exact'):
                        self.assertIn('Modeled advances: 29',plan)
                        self.assertNotIn('Water transport:',plan)
                        self.assertIn('World.rand.nextInt(2000) = 0',plan)
                    else:
                        self.assertIn('Water transport:',plan)
                if mode=='Iron':
                    self.assertEqual(len(root['Entities'][1][1]),300)
                    overlay_plan=plan+'\nTerrain clearance blocks: 1\n  clear block ID 1 at (0, 200, 0)'
                    converted,_=native.mark_mob_clearance(raw,overlay_plan.replace('Terrain clearance blocks: 0','Scanned baseline: clear'))
                    regions=read_nbt(converted,root_name=None)['Regions'][1]
                    self.assertEqual(sum(len(r[1]['Entities'][1][1]) for r in regions.values()),300)
                    exported_tiles=[t for r in regions.values() for t in r[1]['TileEntities'][1][1]]
                    self.assertEqual(len(exported_tiles),len(root['TileEntities'][1][1]))
                    self.assertEqual([t.get('Items') for t in exported_tiles].count(None),
                                     [t.get('Items') for t in root['TileEntities'][1][1]].count(None))
                    self.assertCountEqual([t.get('Items') for t in exported_tiles],
                                          [t.get('Items') for t in root['TileEntities'][1][1]])
                # Exact export rechecks, never picks an earlier or later passing row.
                with tempfile.TemporaryDirectory() as temp, patch.object(desktop_worker,'emit'):
                    result=desktop_worker.run(dict(action='mob_prepare',mode=mode,values=values,batch='exact',
                        fingerprint=batch.fingerprint(mode,values),id=candidate_id,output=str(Path(temp)/'artifact')))
                    self.assertEqual(result['id'],candidate_id)
                    self.assertEqual((Path(result['directory'])/backend.COMBINED_NAME).read_bytes(),raw)

    def test_gold_preparation_keeps_cleanup_and_clearance_together(self):
        import rng_cleanup
        values=dict(VALUES,seed='171656809007210',successes='2/3',radius='0',world='/saved/copy')
        report='Terrain clearance blocks: 1\n  clear block ID 1 at (-184, 64, 8)'
        replacements={(-300,20,-100):'lava'}
        class World:
            path='/saved/copy'
            time=42
        with patch.object(backend,'scan_terrain',return_value=(True,report)), \
             patch.object(rng_cleanup,'SavedWorld',return_value=World()), \
             patch.object(rng_cleanup,'saved_census',return_value=dict(complete=False, direct_tick_removals=[], protected_geometry=dict(corner=[0,0,0],dimensions=[1,1,1]))), \
             patch.object(rng_cleanup,'cleanup_positions',return_value=(replacements,82)):
            raw,plan=batch.prepare('Gold',values,'0:0:0')
        origin=tuple(map(int,re.search(r'Litematic placement origin: (-?\d+), (-?\d+), (-?\d+)',plan).groups()))
        root,layers,tiles=decode(raw,origin)
        self.assertEqual({p for n,c in layers.items() if n.startswith('Terrain_Clearance_') for p in c},{(-184,64,8)})
        self.assertEqual({p for n,c in layers.items() if n.startswith('Cleanup_') for p in c},set(replacements))
        self.assertEqual(sum(s['Name']==(8,'minecraft:portal') for n,c in layers.items() if n.startswith('RNG_Build_') for s in c.values()),4096)
        self.assertIn('at least 2/3 successful portal random ticks',plan)
        self.assertIn('Water transport:',plan)
        self.assertIn('saved world time: 42',plan)
        self.assertTrue(tiles)

    def test_clearance_limit_rejections_and_scanner_errors_are_never_fallbacks(self):
        # Stop at the shared terrain boundary; no later candidate may replace this exact ID.
        for mode,values,candidate_id in [('Fortune',VALUES,'0:-1:0'),
                ('Iron',dict(VALUES,radius='128'),'-18:40:0'),
                ('Gold',dict(VALUES,seed='171656809007210',radius='0',successes='2/3'),'0:0:0')]:
            for limit in ('0','1000'):
                with self.subTest(mode=mode,limit=limit), patch.object(backend,'scan_terrain',return_value=(False,'terrain exceeds limit')) as terrain:
                    with self.assertRaisesRegex(mob_batch.PlacementRejected,'exceeds limit'):
                        batch.prepare(mode,dict(values,max_clearance=limit),candidate_id)
                    self.assertEqual(terrain.call_args.args[2],int(limit))
            with patch.object(backend,'scan_terrain',side_effect=RuntimeError('scanner failed')):
                with self.assertRaisesRegex(RuntimeError,'scanner failed'):
                    batch.prepare(mode,values,candidate_id)

    def test_cancellation_interrupts_shared_loop_without_claiming_completion(self):
        seen=[]
        def cancel(*_): raise desktop_worker.Cancelled()
        with tempfile.TemporaryDirectory() as temp, patch.object(batch,'prepare',side_effect=cancel):
            with self.assertRaises(desktop_worker.Cancelled):
                batch.run('Fortune',VALUES,'cancel',temp,lambda kind,**fields:seen.append(kind),lambda:None)
        self.assertNotIn('batchdone',seen)
        self.assertNotIn('mobartifact',seen)

    def test_gold_permanent_cleanup_plus_preview_preserves_regions(self):
        schematic,plan,positions=clearance_tests.MobClearanceLitematicTests().fixture()
        replacements={(-100,20,-100),(-101,21,-100)}
        before,origin,_,_=native.combined_litematic(schematic,plan,replacements)
        plan=f'Litematic placement origin: {origin[0]}, {origin[1]}, {origin[2]}\n'+plan
        raw,text=native.mark_mob_clearance(before,plan)
        prior=read_nbt(before,root_name=None)
        root,layers,tiles=decode(raw,origin)
        for name,region in prior['Regions'][1].items(): self.assertEqual(root['Regions'][1][name],region)
        self.assertEqual({p for n,cells in layers.items() if n.startswith('Cleanup_') for p in cells},replacements)
        self.assertEqual({p for n,cells in layers.items() if n.startswith('Terrain_Clearance_') for p in cells},positions)
        self.assertIn('disable only Terrain_Clearance',text)
        self.assertEqual(len(tiles),2)

    def test_native_entities_retain_tags_and_absolute_positions(self):
        schematic,plan,_=clearance_tests.MobClearanceLitematicTests().fixture()
        root=read_nbt(schematic)
        entity={'id':(8,'minecraft:villager'),'Pos':(9,(6,[0.5,0.0,0.5])),
                'Profession':(3,2),'Inventory':(9,(10,[]))}
        root['Entities']=(9,(10,[entity]))
        raw,origin,_,_=native.combined_litematic(write_nbt(root),plan,[])
        entities=[]
        for _,region in read_nbt(raw,root_name=None)['Regions'][1].values():
            for e in region['Entities'][1][1]:
                absolute=dict(e,Pos=(9,(6,[e['Pos'][1][1][i]+region['Position'][1][a][1]+origin[i]
                                          for i,a in enumerate(('x','y','z'))])))
                entities.append(absolute)
        self.assertEqual(entities,[dict(entity,Pos=(9,(6,[-31.5,64.0,-15.5])))])
        root['Entities']=(9,(10,[dict(entity,Leash=(10,{}))]))
        with self.assertRaisesRegex(ValueError,'Unsupported schematic entity'):
            native.combined_litematic(write_nbt(root),plan,[])
        root['Entities']=(9,(10,[dict(entity,Pos=(9,(6,[0.5,-64.5,0.5])))]))
        with self.assertRaisesRegex(ValueError,'no owning build section'):
            native.combined_litematic(write_nbt(root),plan,[])


if __name__=='__main__':unittest.main()
