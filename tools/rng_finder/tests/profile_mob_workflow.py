"""Bounded real desktop IPC workload; keep raw profiles outside version control.

Run with an empty output directory. Each child has a 120-second wall limit;
positive and empty searches share a 300-second cumulative initial budget.
"""
import hashlib
import json
import pstats
import cProfile
import resource
import runpy
import os
import signal
from pathlib import Path
import subprocess
import sys
import time

TOOL = Path(__file__).resolve().parents[1]


def bounded_process(command, data, timeout):
    process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, text=True, start_new_session=True)
    try:
        stdout, stderr = process.communicate(data, timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            stdout, stderr = process.communicate(timeout=2)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            stdout, stderr = process.communicate()
        return subprocess.CompletedProcess(command, 124, stdout, stderr + '\nHarness process-group deadline exceeded.\n')
    return subprocess.CompletedProcess(command, process.returncode, stdout, stderr)


def main(destination):
    destination.mkdir(parents=True, exist_ok=False)
    started = time.monotonic()
    reports = []
    for name, seed, x, z, bound in (
            ('positive', '7480190280633614536', '2560', '1280', '224'),
            ('empty', '1', '0', '0', '256')):
        values = dict(seed=seed, mob='witch', x=x, z=z, radius='0', bound=bound,
                      view='10', players_min='1', players_max='1', max_clearance='1000')
        request = dict(action='mob_batch', mode='Mob', values=values, batch=name,
                       output=str(destination / name))
        wall = time.monotonic()
        result = bounded_process([sys.executable, str(Path(__file__).resolve()), '--child',
                                 str(destination / (name + '.profile'))],
                                json.dumps(request) + '\n',
                                timeout=min(120, max(1, 300 - (wall - started))))
        (destination / (name + '.jsonl')).write_text(result.stdout)
        (destination / (name + '.resources')).write_text(result.stderr)
        events = [json.loads(line) for line in result.stdout.splitlines()]
        report = dict(name=name, values=values, wall_seconds=time.monotonic() - wall,
                      exit=result.returncode, final=events[-1] if events else None, exports=[])
        for event in events:
            if event['kind'] == 'mobartifact':
                target = destination / (name + '-export')
                target.mkdir()
                export = dict(action='export', source=event['directory'], destination=str(target))
                export_result = bounded_process([sys.executable, str(TOOL / 'desktop_worker.py')],
                                                json.dumps(export)+'\n', min(120,max(1,300-(time.monotonic()-started))))
                if export_result.returncode:
                    raise RuntimeError(export_result.stdout + export_result.stderr)
                report['exports'] = [dict(name=p.name, sha256=hashlib.sha256(p.read_bytes()).hexdigest())
                                     for p in sorted(target.iterdir())]
        report['wall_with_export_seconds'] = time.monotonic() - wall
        if (destination / (name + '.profile')).is_file():
            with (destination / (name + '.phases')).open('w') as stream:
                pstats.Stats(str(destination / (name + '.profile')), stream=stream).sort_stats('cumulative').print_stats(40)
        reports.append(report)
        (destination / 'summary.json').write_text(json.dumps(reports, indent=2))
        if result.returncode:
            raise RuntimeError(f'{name} failed; retained evidence in {destination}')
    print(json.dumps(reports, indent=2))


if __name__ == '__main__':
    if sys.argv[1] == '--child':
        profiler = cProfile.Profile()
        sys.path.insert(0, str(TOOL))
        try:
            profiler.runcall(runpy.run_path, str(TOOL / 'desktop_worker.py'), run_name='__main__')
        finally:
            profiler.dump_stats(sys.argv[2])
            own = resource.getrusage(resource.RUSAGE_SELF)
            children = resource.getrusage(resource.RUSAGE_CHILDREN)
            print(json.dumps(dict(cpu_user_seconds=own.ru_utime + children.ru_utime,
                                  cpu_system_seconds=own.ru_stime + children.ru_stime,
                                  max_process_rss_kib=max(own.ru_maxrss, children.ru_maxrss))), file=sys.stderr)
    else:
        main(Path(sys.argv[1]).resolve())
