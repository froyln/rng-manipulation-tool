"""Three-pack conditional output versus native mob gates and initialization."""
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import json
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import backend
from terrain_scan import _classpath

cases=[]
for species in ('witch','creeper','skeleton','enderman','zombie','spider'):
    events=[json.loads(l) for l in subprocess.check_output([str(backend.BINARY),'--mob-scan','12345',species,'0','0','15','64','10'],text=True).splitlines()]
    records=[e for e in events if e['kind']=='candidate' and e.get('output_spawn_units') is not None]
    representatives={e['output_spawn_units']:e for e in records}
    for expected,e in representatives.items():
        points=e['attempts']
        initial=e['initial']
        cases.append((species,expected,e,initial,[(x-initial[0],z-initial[2]) for x,y,z in points]))
assert cases and len({expected for _,expected,*_ in cases})>1,cases
with tempfile.TemporaryDirectory() as temp:
    temp=Path(temp);cp=_classpath()
    compiled=subprocess.run(['javac','-proc:none','-cp',cp,'-d',str(temp)]+[str(Path(__file__).with_name(n)) for n in ('MobRoofProbe.java','MobPackProbe.java')],capture_output=True,text=True)
    assert not compiled.returncode,compiled.stderr
    fixture=temp/'cases.txt';lines=[]
    for i,(species,expected,e,initial,points) in enumerate(cases):
        px=int(e['player'][0]-.5)-initial[0];pz=int(e['player'][2]-.5)-initial[2]
        lines.append(f'{i} {species} 12345 '+ ' '.join(map(str,[*e['region'],e['bound'],px,pz]))+' '+' '.join(str(v) for point in points for v in point))
    fixture.write_text('\n'.join(lines))
    result=subprocess.run(['java','-Xmx768m','-cp',str(temp)+os.pathsep+cp,'MobPackProbe',str(fixture)],capture_output=True,text=True,timeout=120)
    assert not result.returncode,result.stderr[-2000:]
    observed={int(line.split()[0]):int(line.split()[1]) for line in result.stdout.splitlines() if re.fullmatch(r'\d+ \d+',line)}
    assert len(observed)==len(cases),(result.stdout,cases)
    for i,(_,expected,*_) in enumerate(cases):assert observed[i]==expected,(i,observed[i],cases[i])
    (backend.TOOL_DIR/'target/mob-feedback-checks/output-native-fixture.txt').write_text(fixture.read_text())
    (backend.TOOL_DIR/'target/mob-feedback-checks/output-native-results.txt').write_text(result.stdout)
print(f'{len(cases)} full first-chunk output estimates match native gates/initialization across all64 pack-length combinations; distinct outputs verified')
