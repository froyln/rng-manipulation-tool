"""Run the accepted P01 native helper with a bounded, request-derived domain."""
import hashlib
import fcntl
import importlib.util
import json
import os
from pathlib import Path
import shutil
import signal
import sys
import tempfile
import time

import populated_cleanup as facade
import populated_farm
from runtime_assets import installed

TOOL = Path(__file__).resolve().parent
BINDING = TOOL / 'populated-dynamic-binding.json'
PACKAGE_SHA = '1a122653c7f01cf2dff6d41967447ea069c2c50c44a5463566ad0c737b34a995'
PROFILE = 'P01-dynamic-final-v1'
ENVIRONMENT = ('JAVA_TOOL_OPTIONS', '_JAVA_OPTIONS', 'JDK_JAVA_OPTIONS', 'CLASSPATH')
RUNS = TOOL / 'target/populated-dynamic-runs'
TASK_CAP = 3 * 1024**3
REFERENCE_CAP = 768 * 1024**2
ACCOUNTING_RESERVE = 1024**2


class Deadline:
    def __init__(self, seconds=190):
        self.end = time.monotonic() + seconds

    def check(self):
        if time.monotonic() >= self.end:
            raise TimeoutError('Inclusive population caller deadline exceeded')


def owned_bytes(root):
    return sum(path.stat().st_size for path in root.rglob('*')
               if path.is_file() and not path.is_symlink())


def write_evidence(path, data):
    with path.open('x') as stream:
        json.dump(data,stream,sort_keys=True)
        stream.write('\n')
        stream.flush()
        os.fsync(stream.fileno())


def sha(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def checked(path, expected):
    path = installed(path)
    if path.is_symlink() or not path.is_file() or sha(path) != expected:
        raise facade.Unavailable('Named population dependency changed or missing: ' + str(path))
    return path


def load_package():
    if not BINDING.exists() and not BINDING.is_symlink():
        return None
    try:
        registration = json.loads(BINDING.read_text())
    except (ValueError, OSError) as error:
        raise facade.Unavailable('Named dynamic population binding unreadable') from error
    immutable = Path(facade.registration()['evidence_directory']).parent / 'product-v2/caller-package.json'
    if BINDING.is_symlink() or registration != {'profile': PROFILE, 'package_sha256': PACKAGE_SHA}:
        raise facade.Unavailable('Named dynamic population binding changed')
    return json.loads(checked(immutable, PACKAGE_SHA).read_text())


def identity():
    package = load_package()
    if package is None:
        return None
    producer = package['producer']
    try:
        farm=populated_farm.registration(checked)
    except (OSError,ValueError) as error:
        raise facade.Unavailable(str(error)) from error
    return dict(reference=PROFILE, package_sha256=PACKAGE_SHA, farm=farm,
                context_sha256=producer['context_sha256'], entity_policy=package['native_package']['auxiliary_entity_context'],
                runtime_profile_sha256=producer['runtime_profile_sha256'],
                settings=producer['settings'], observer=producer['observer_revision'],
                validator=sha(TOOL / 'populated_dynamic.py'), facade=sha(TOOL / 'populated_cleanup.py'),
                decoder=producer['validator_identity']['populated_reference_v3.py'],
                farm_decoder=sha(TOOL/'populated_farm.py'),
                memory_gate=sha(TOOL/'native_memory.py'),
                cleanup_ready=False, target_influence_closed=False, rng_sync_proven=False)


def verify(package):
    if any(name in os.environ for name in ENVIRONMENT):
        raise facade.Unavailable('Native population runtime overrides are unsupported')
    if sys.executable != '/usr/bin/python3':
        raise facade.Unavailable('Native population requires the registered /usr/bin/python3')
    native = package['native_package']
    for name, digest in native['files'].items():
        checked(name, digest)
    profile_path = Path(native['compiled_seal_path']).with_name('profile-complete.json')
    profile = json.loads(checked(profile_path, native['runtime_profile_sha256']).read_text())
    for name, link in profile['links'].items():
        if not Path(name).is_symlink() or os.readlink(name) != link['target'] or str(Path(name).resolve()) != link['resolved']:
            raise facade.Unavailable('Population runtime symlink drift: ' + name)
    checked(native['baseline_context_path'], native['accepted_context_sha256'])
    seal = json.loads(checked(native['compiled_seal_path'], native['compiled_seal_sha256']).read_text())
    logical_classes = Path(native['class_directories']['mapped'])
    classes = installed(logical_classes)
    expected = {name for name in seal['files'] if Path(name).parent == logical_classes}
    if not expected or {path for path in classes.rglob('*') if path.is_file()} != {installed(name) for name in expected}:
        raise facade.Unavailable('Population helper class membership drift')
    for name in expected:
        checked(name, seal['files'][name])
    checked(TOOL / 'scanner_process_v2.py', native['process_guard_sha256'])
    checked(TOOL / 'populated_reference_v3.py', package['producer']['validator_identity']['populated_reference_v3.py'])


def run(value, profile, cancelled, deadline, accept):
    deadline.check()
    RUNS.mkdir(parents=True, exist_ok=True)
    if RUNS.is_symlink() or (RUNS/'.lock').is_symlink():
        raise facade.Unavailable('Owned population storage path changed')
    with (RUNS/'.lock').open('a+b') as lock:
        try:
            fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise facade.Unavailable('Another population attempt owns the task storage. Retry after it finishes.') from error
        used = owned_bytes(RUNS)
        remaining = min(TASK_CAP - used,shutil.disk_usage(RUNS).free)
        cap = populated_farm.REFERENCE_CAP if profile.get('farm') else REFERENCE_CAP
        required = cap + ACCOUNTING_RESERVE
        if remaining < required:
            raise facade.Unavailable(f'Population evidence storage uses {used} bytes of {TASK_CAP} bytes. Requires {required} free bytes. Archive owned attempts before retrying.')
        deadline.check()
        attempt = Path(tempfile.mkdtemp(prefix='P01-',dir=RUNS))
        ledger = attempt / 'guard.jsonl'
        stdout = attempt / 'request/native/prefix.log'
        write_evidence(attempt/'input.json',value)
        started = time.monotonic()
        try:
            result, verify_current = execute(value,profile,cancelled,deadline,attempt,ledger)
            if accept is not None:
                accept(result)
            if cancelled():
                raise facade.Unavailable('Native population cancelled')
            if owned_bytes(RUNS) > TASK_CAP:
                raise facade.Unavailable('Population evidence storage exceeded the task cap. Archive owned attempts before retrying.')
            deadline.check()
            pending=attempt/'pending-outcome.json'
            write_evidence(pending,dict(status='validated',seconds=time.monotonic()-started,ledger=str(ledger)))
            deadline.check()
            pending.rename(attempt/'outcome.json')
            return result, verify_current
        except BaseException as error:
            write_evidence(attempt/'first-failure.json',dict(status='failed',error_type=type(error).__name__,
                           error=str(error)[:16384],seconds=time.monotonic()-started,ledger=str(ledger),
                           log=str(stdout),request=str(attempt/'input.json')))
            raise


def execute(value, profile, cancelled, deadline, attempt, ledger):
    package = load_package()
    if package is None or identity() != profile:
        raise facade.Unavailable('Population profile changed; prepare again')
    native = package['native_package']
    farm=profile.get('farm')
    reference_cap=populated_farm.REFERENCE_CAP if farm else REFERENCE_CAP
    trace_cap=min(native['resource']['trace_bytes'],populated_farm.TRACE_CAP) if farm else native['resource']['trace_bytes']
    native_finished=False
    memory_samples=[]
    def verify_current():
        if identity() != profile:
            raise facade.Unavailable('Population profile changed; prepare again')
        verify(package)

    def preflight():
        deadline.check()
        if cancelled():
            raise facade.Unavailable('Native population cancelled')
        verify_current()
        deadline.check()
        if not native_finished and farm and farm.get('snapshot_scope')=='all-loaded-v2':
            from native_memory import probe
            memory=probe(0)
            if not memory['admitted']:
                raise facade.Unavailable('Native context capture requires host and cgroup headroom above 2 GiB + 512 MiB: '+json.dumps(memory,sort_keys=True))
            memory_samples.append(memory)
            write_evidence(attempt/f'memory-admission-{len(memory_samples)}.json',memory)
            if time.clock_gettime(time.CLOCK_BOOTTIME)-memory['sample_boot_seconds']>.25:
                raise facade.Unavailable('Native context memory admission sample became stale')

    guard_path = checked(TOOL / 'scanner_process_v2.py', native['process_guard_sha256'])
    spec = importlib.util.spec_from_file_location('p01_dynamic_process', guard_path)
    guard = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(guard)
    preflight()
    from populated_reference_v3 import canonical_entities, side_effects, snapshot

    # One isolated JVM per cache miss preserves constructor context and static generator state.
    directory = attempt / 'request'
    output = directory / 'native'
    command = ['/usr/bin/env', '-u', 'LD_LIBRARY_PATH', '-u', 'LD_PRELOAD']
    command += facade.native_command(value, native, directory)
    original_rss = guard.tree_rss
    window = min(120 if farm and farm.get('snapshot_scope')=='all-loaded-v2' else 180,deadline.end-time.monotonic()-2)
    if window <= 0:
        raise TimeoutError('Population native window and cleanup reserve exhausted')
    write_evidence(attempt/'launch.json',dict(argv=command,native_wall=window,deadline=deadline.end,
                   rss=native['resource']['rss'],log_cap=native['resource']['stdout_bytes'],
                   trace_cap=trace_cap,reference_cap=reference_cap,task_cap=TASK_CAP))

    def monitored(pid, known):
        deadline.check()
        if cancelled():
            raise facade.Unavailable('Native population cancelled')
        used = owned_bytes(attempt)
        if used > reference_cap or owned_bytes(RUNS) > TASK_CAP:
            raise facade.Unavailable(f'Native population storage reached {used} bytes for this attempt. Reduce the footprint or archive prior attempts.')
        return original_rss(pid, known)

    guard.tree_rss = monitored
    try:
        guard.bounded(command, ledger, output, preflight,
                      wall=window,
                      total=180, max_starts=1, rss=native['resource']['rss'],
                      log_cap=native['resource']['stdout_bytes'], interval=.1,
                      output_path=output/'trace.bin', output_cap=trace_cap,
                      binding={'profile': PROFILE, 'request_key': facade.request_key(value)})
        native_finished=True
    except RuntimeError as error:
        record = json.loads(ledger.read_text().splitlines()[-1]) if ledger.is_file() else {}
        failure = record.get('failure') or ''
        if failure.startswith('InterruptedError: Watchdog signal '):
            signum = int(failure.rsplit(' ',1)[1])
            handler = signal.getsignal(signum)
            if callable(handler):
                handler(signum,None)
        log = output / 'prefix.log'
        if log.exists() and 'generated>512-or-duplicate' in log.read_text(errors='replace'):
            counts=output/'coverage-failure.txt'
            if counts.is_file():
                observed=counts.read_text().splitlines()
                if observed[0]=='generated=513':
                    raise facade.Unavailable('Native generation reached 513 distinct columns, cap 512. Reduce the footprint. Check '+str(ledger)) from error
            raise facade.Unavailable('Native generation hit the 512-column cap or a duplicate generation event. Reduce the footprint. Check ' + str(ledger)) from error
        raise
    preflight()
    raw=read_output(output/'snapshot.bin',128*1024**2)
    snapshots=populated_farm.snapshot(raw,value['columns']) if farm else snapshot(raw)
    deadline.check()
    if farm:
        expected={(x,z) for x,_,z in value['columns']}
    else:
        x0,z0,x1,z1=value['snapshot_rectangle']
        expected={(x,z) for x in range(x0,x1+1) for z in range(z0,z1+1)}
    captured={(x,z) for phase,x,z in snapshots['columns'] if phase==2}
    context=bool(farm and farm.get('snapshot_scope')=='all-loaded-v2')
    if farm and snapshots.get('scope')!=farm.get('snapshot_scope','targets-v1'):
        raise facade.Unavailable('Native context snapshot protocol mismatch')
    if not (expected<=captured if context else captured==expected):
        raise facade.Unavailable('Native final snapshot does not cover the full requested rectangle')
    effects, uuid_exclusions = canonical_entities(side_effects(read_output(output / 'side-effects.bin', 16 * 1024**2)))
    deadline.check()
    loaded = {tuple(map(int, key.split(','))) for key, _ in effects['chunks']}
    if not set(value['external_requests']) <= loaded or len(loaded) != len(effects['chunks']):
        raise facade.Unavailable('Native loaded coverage mismatch')
    if context and captured!=loaded:
        raise facade.Unavailable('Native context arrays do not match the entire provider registry')
    coverage={}
    frontier=[]
    if farm:
        initial,generated,populated,count=map(int,read_output(output/'coverage.txt',128).splitlines())
        if not (0<=initial<=generated<=512 and len(loaded)==count<=generated
                and len(expected)<=populated<=generated and len(value['external_requests'])<=generated):
            raise facade.Unavailable('Native farm generated, populated or loaded coverage mismatch')
        coverage=dict(initial_generated=initial,generated=generated,populated=populated,loaded=count)
        if farm.get('fluid_closure')=='native-frontier-v1':
            seen=set()
            previous=None
            for line in read_output(output/'fluid-frontier.txt',16384).decode('ascii').splitlines():
                row=tuple(map(int,line.split(',')))
                if len(row)!=3:
                    raise facade.Unavailable('Invalid fluid-frontier receipt')
                step,x,z=row
                if (not 0<=step<16 or not(-1875000<=x<1875000 and -1875000<=z<1875000)
                        or (previous is not None and row<=previous) or (x,z) in seen
                        or (x,z) not in loaded or [x,z] in value['external_requests']):
                    raise facade.Unavailable('Fluid-frontier receipt membership or order mismatch')
                seen.add((x,z));previous=row;frontier.append(list(row))
            if len(frontier)>512:
                raise facade.Unavailable('Fluid-frontier receipt exceeds loaded cap')
    return dict(complete=True, snapshot=snapshots, effects=effects, uuid_exclusions=uuid_exclusions,
                loaded=sorted(loaded), coverage=coverage, frontier_requests=frontier, ledger=str(ledger)), verify_current


def read_output(path, cap):
    with path.open('rb') as stream:
        raw = stream.read(cap + 1)
    if len(raw) > cap:
        raise facade.Unavailable(f'Population output {path.name} exceeds {cap} bytes')
    return raw


def inventory(seed, columns, profile, *, cancelled, progress, deadline, accept=None):
    deadline.check()
    value = facade.request(seed, columns, profile)
    try:
        result, _ = facade.prepare(value, lambda req: run(req, profile, cancelled, deadline, accept),
                                   cancelled=cancelled, progress=progress, check=deadline.check)
    except (OSError, RuntimeError, ValueError) as error:
        raise facade.Unavailable(str(error)) from error
    binding = dict(profile, producer={'seed': seed}, request_key=facade.request_key(value),
                   target_columns=len(columns), columns=value['columns'], loaded_columns=len(result['loaded']),
                   frontier_requests=result.get('frontier_requests',[]),
                   observation='Final arrays, side effects and loaded coverage. Incoming influence unknown.')
    return binding, result


def validate(binding, columns):
    profile = identity()
    if profile is None:
        raise facade.Unavailable('Dynamic population binding unavailable')
    value = facade.request(binding['producer']['seed'], binding['columns'], profile)
    coverage = {(x,z): y for x,y,z in value['columns']}
    if any(coverage.get((x,z),-1) < y for x,y,z in columns):
        raise facade.Unavailable('Population artifact exceeds validated request coverage')
    if binding['request_key'] != facade.request_key(value):
        raise facade.Unavailable('Stale population request; prepare again')
    verify(load_package())
