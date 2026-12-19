"""End-to-end schedules and independent JDK reset vectors; no Minecraft trial."""
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

TOOL=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(TOOL))
import quad_worker as quad
import desktop_worker as worker


def values():
    return dict(quad_seed='3',quad_afk='2328,80,3528',quad_hut1='145,215;2320,68,3440,2328,74,3446',
                quad_provenance='Declared retained seed3 northern box; independent capture not asserted by scheduler',
                quad_players='1',quad_history='Infer from max players',quad_reset='Bounded nextInt(60) x4',
                quad_search='Known region',quad_center='0,0',quad_radius='0',quad_low='0',quad_high='0')


class QuadTests(unittest.TestCase):
    def test_native_center_witness_and_24_128_retention_edges(self):
        witness={**values(),'quad_afk':'0.5,67,3.5','quad_hut1':'1,0;16,64,0,24,70,6'}
        self.assertEqual(quad.validate(witness)['huts'][0]['chunk'],[1,0])
        self.assertEqual((24.5-.5)**2+(68-67)**2+(6.5-3.5)**2,586)
        for afk,hut,accepted in [('0.5,64,0.5','1,0;24,64,0,24,64,0',True),
                                 ('1,64,0.5','1,0;24,64,0,24,64,0',False),
                                 ('24.5,192,0.5','1,0;24,64,0,24,64,0',True),
                                 ('24.5,192.001,0.5','1,0;24,64,0,24,64,0',False),
                                 ('-0.5,64,0.5','-2,0;-25,64,0,-25,64,0',True),
                                 ('-1,64,0.5','-2,0;-25,64,0,-25,64,0',False)]:
            with self.subTest(afk=afk,hut=hut):
                v={**values(),'quad_afk':afk,'quad_hut1':hut}
                if accepted:quad.validate(v)
                else:
                    with self.assertRaisesRegex(quad.FieldError,'discrete spawn center'):quad.validate(v)

    def invoke(self, v, output):
        result=subprocess.run([sys.executable,str(TOOL/'desktop_worker.py')],input=json.dumps(dict(action='quad_schedule',values=v,output=str(output)))+'\n',text=True,capture_output=True,timeout=20)
        self.assertNotIn('Traceback',result.stderr)
        return result,[json.loads(line) for line in result.stdout.splitlines()]

    def test_default_and_radius27_export_and_tamper(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            for radius,count in [(0,1),(1,27)]:
                v=values();v.update(quad_search='Region radius',quad_radius=str(radius),quad_high='2' if radius else '0',quad_center='-1,-1281')
                output=root/str(radius);result,events=self.invoke(v,output)
                self.assertEqual(result.returncode,0,events)
                data=json.loads((output/'quad-schedule.json').read_text())
                self.assertEqual(len(data['schedules']),count)
                self.assertEqual(len({(tuple(r['region']),r['advance']) for r in data['schedules']}),count)
                self.assertEqual(data['request']['region'],[-1,-2])
                self.assertEqual(data['status'],'input_schedule_only');self.assertNotIn('births',data)
                self.assertIn('inference',data['assumptions'][-1])
                self.assertTrue(any(e['kind']=='progress' and f'{count}/{count}' in e['stage'] for e in events))
                destination=root/('export'+str(radius));destination.mkdir();worker.export_files(output,destination)
                self.assertEqual(json.loads((destination/'quad-schedule.json').read_text()),data)
                self.assertIn('witches not predicted',(destination/'quad-schedule.txt').read_text())
                (output/'quad-schedule.json').write_text('{}')
                with self.assertRaisesRegex(ValueError,'changed'):worker.export_files(output,destination)

    def test_validation_before_engine_and_field_errors(self):
        mutations=[dict(quad_hut2=values()['quad_hut1']),dict(quad_seed=str(1<<63)),dict(quad_high='1001'),dict(quad_radius='9'),
                   dict(quad_search='Region radius',quad_radius='8',quad_high='1000'),dict(quad_low='2',quad_high='1'),
                   dict(quad_hut1='200,215;3200,68,3440,3208,74,3446'),dict(quad_hut1='145,215;2320,75,3440,2328,74,3446'),
                   dict(quad_provenance=''),dict(quad_hut1=''),dict(quad_afk='nan,80,3528'),dict(quad_seed=3),dict(quad_afk=None)]
        for mutation in mutations:
            with self.subTest(mutation=mutation),patch.object(quad.subprocess,'Popen') as process:
                with self.assertRaises(quad.FieldError):quad.run({**values(),**mutation},'/unused',lambda *a,**k:None)
                process.assert_not_called()
        with tempfile.TemporaryDirectory() as directory:
            result,events=self.invoke({**values(),'quad_high':'1001'},Path(directory)/'result')
            self.assertEqual(result.returncode,1);self.assertEqual(events[-1]['field'],'quad_high')
        negative=quad.validate({**values(),'quad_afk':'-0.1,100,-0.1','quad_hut1':'-1,-1;-14,64,-14,-6,70,-8'})
        self.assertEqual(negative['player'],[-1,-1])

    def test_exact_captured_order_and_hut_membership(self):
        v=values();order=[[x,z] for x in range(138,153) for z in range(213,228)][::-1]
        v.update(quad_history='Captured exact order',quad_order=json.dumps(order),quad_order_provenance='Explicit capture declaration')
        with tempfile.TemporaryDirectory() as directory:
            output=Path(directory)/'result';result,events=self.invoke(v,output);self.assertEqual(result.returncode,0,events)
            data=json.loads((output/'quad-schedule.json').read_text());self.assertEqual(data['order'],order)
            self.assertIsNone(data['inferred_capacity'])
            self.assertEqual(data['hut_membership'][0]['order_index'],order.index([145,215]))
        with self.assertRaises(quad.FieldError):quad.validate({**v,'quad_order':'[[145,215]]'})

    def test_four_huts_known_region_matches_radius_zero(self):
        v=values()
        v.update(quad_hut2='144,215;2306,68,3440,2314,74,3446',quad_hut3='145,226;2320,64,3616,2328,70,3622',
                 quad_hut4='144,226;2306,64,3616,2314,70,3622')
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);outputs=[]
            for mode in ['Known region','Region radius']:
                output=root/mode;result,events=self.invoke({**v,'quad_search':mode},output)
                self.assertEqual(result.returncode,0,events);outputs.append(json.loads((output/'quad-schedule.json').read_text()))
            self.assertEqual(outputs[0]['schedules'],outputs[1]['schedules'])
            self.assertEqual(len(outputs[0]['hut_membership']),4)

    def test_large_valid_schedule_streams_past_pipe_capacity(self):
        with tempfile.TemporaryDirectory() as directory:
            output=Path(directory)/'result'
            result,events=self.invoke({**values(),'quad_search':'Region radius','quad_radius':'8','quad_high':'3'},output)
            self.assertEqual(result.returncode,0,events)
            data=json.loads((output/'quad-schedule.json').read_text())
            self.assertEqual(len(data['schedules']),1156)

    def test_jdk_reset_overflow_and_forced_rejection(self):
        engine,_=quad.identity()
        # Force first next(31) to2147483647 using the inverse LCG; no search or fitted vector.
        mask=(1<<48)-1;internal=((2147483647<<17)-11)*pow(25214903917,-1,1<<48)&mask
        external=internal^25214903917
        cases=[(0,0,0),(-(1<<63),-23438,23437),((1<<63)-1,23437,-23438),(external-10387319,0,0)]
        with tempfile.TemporaryDirectory() as directory:
            subprocess.run(['javac','-d',directory,str(TOOL/'tests/QuadResetReference.java')],check=True,capture_output=True)
            for seed,x,z in cases:
                reference=subprocess.run(['java','--add-opens=java.base/java.util=ALL-UNNAMED','-cp',directory,'QuadResetReference',str(seed),str(x),str(z)],check=True,text=True,capture_output=True)
                rows=[json.loads(s) for s in subprocess.run([str(engine)],input=f'{seed} {x} {z} 0 2 bounded\n',check=True,text=True,capture_output=True).stdout.splitlines()]
                self.assertEqual(len(rows),3);self.assertEqual(len(reference.stdout.splitlines()),3)
                for row,line in zip(rows,reference.stdout.splitlines()):
                    expected=list(map(int,line.split(',')))
                    self.assertEqual([int(row[k]) for k in ['reset_entry_state','reset_state','reset_raw_draws','advance','advance_state']],expected)
                if seed==external-10387319:
                    self.assertGreater(rows[0]['reset_raw_draws'],4)
                    raw=json.loads(subprocess.run([str(engine)],input=f'{seed} 0 0 0 0 raw\n',check=True,text=True,capture_output=True).stdout)
                    self.assertNotEqual(raw['reset_state'],rows[0]['reset_state'])

    @unittest.skipUnless(os.name=='posix','Linux desktop cancellation')
    def test_cancel_parent_reaps_engine(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);pidfile=root/'pid';engine=root/'engine'
            engine.write_text('#!/usr/bin/env python3\nimport os,pathlib,time\npathlib.Path('+repr(str(pidfile))+').write_text(str(os.getpid()))\ntime.sleep(60)\n');engine.chmod(0o755)
            script='import sys;sys.path.insert(0,'+repr(str(TOOL))+');import desktop_worker as w,quad_worker as q;q.identity=lambda:('+repr(str(engine))+',"test");sys.exit(w.main())'
            process=subprocess.Popen([sys.executable,'-c',script],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,start_new_session=True)
            try:
                process.stdin.write(json.dumps(dict(action='quad_schedule',values=values(),output=str(root/'result')))+'\n');process.stdin.flush()
                deadline=time.monotonic()+5
                while not pidfile.exists() and time.monotonic()<deadline:time.sleep(.01)
                self.assertTrue(pidfile.exists());pid=int(pidfile.read_text());process.send_signal(signal.SIGTERM)
                out,err=process.communicate(timeout=5);self.assertIn('cancelled',out);self.assertNotIn('Traceback',err)
                self.assertFalse(Path('/proc/'+str(pid)).exists());self.assertFalse((root/'result').exists())
            finally:
                if process.poll() is None:os.killpg(process.pid,signal.SIGKILL);process.wait()


if __name__=='__main__':unittest.main()
