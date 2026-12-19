"""Versioned process guard with wait4 and pre-termination decision evidence."""
import ctypes
import fcntl
import hashlib
import json
import math
import os
import resource
from pathlib import Path
import selectors
import signal
import subprocess
import threading
import time

def sha(path): return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def append(fd, row):
    raw=(json.dumps(row,sort_keys=True,separators=(',',':'))+'\n').encode()
    while raw:
        count=os.write(fd,raw)
        if count<=0: raise OSError('Incomplete ledger append')
        raw=raw[count:]
    os.fsync(fd)


def accounting(raw):
    if raw and not raw.endswith(b'\n'): raise ValueError('Incomplete ledger; no retry')
    rows=[json.loads(line) for line in raw.splitlines()]
    starts=[];finished=set();seconds=0.0
    for row in rows:
        if row['event']=='reserve':
            if row['attempt']!=len(starts)+1: raise ValueError('Invalid ledger sequence')
            starts.append(row)
        elif row['event']=='kill_decision':
            if not starts or row['attempt']!=len(starts) or row['attempt'] in finished:
                raise ValueError('Kill decision outside active attempt')
        elif row['event']=='finish':
            if not starts or row['attempt']!=len(starts) or row['attempt'] in finished:
                raise ValueError('Invalid finish record')
            value=row['seconds']
            if type(value) not in (int,float) or not math.isfinite(value) or value<0: raise ValueError('Invalid charge')
            finished.add(row['attempt']);seconds+=value
            if row['failure']: raise ValueError('Prior failure; no retry')
        else: raise ValueError('Unknown ledger record')
    if len(finished)!=len(starts): raise ValueError('Unfinished attempt; no retry')
    return len(starts),seconds


def tree_rss(pid, known):
    pending=[pid];seen=set();total=0
    while pending:
        current=pending.pop()
        if current in seen: continue
        seen.add(current);known.add(current)
        try:
            text=Path(f'/proc/{current}/status').read_text()
            for line in text.splitlines():
                if line.startswith('VmRSS:'): total+=int(line.split()[1])*1024
            pending.extend(map(int,Path(f'/proc/{current}/task/{current}/children').read_text().split()))
        except FileNotFoundError: pass
    return total


def kill_group(pid):
    try: os.killpg(pid,signal.SIGKILL);return True
    except ProcessLookupError: return False


def resource_limits():
    """Inherited root limits; the last readable child /proc limits also expose launcher changes."""
    return {name:list(resource.getrlimit(getattr(resource,name))) for name in sorted(dir(resource))
            if name.startswith('RLIMIT_') and name!='RLIMIT_OFILE'}


def cgroup_memory_events():
    """A short, scoped cgroup observation; shared counters do not identify a signal sender."""
    path=None
    try:
        membership=Path('/proc/self/cgroup').read_text()
        group=next(line.split(':',2)[2] for line in membership.splitlines() if line.startswith('0::'))
        if '..' in Path(group).parts: raise ValueError('Unexpected cgroup path')
        path=Path('/sys/fs/cgroup')/group.lstrip('/')/'memory.events'
        with path.open('rb') as stream: raw=stream.read(4097)
        if len(raw)>4096: raise ValueError('memory.events exceeds short-read bound')
        counters={}
        for line in raw.decode('ascii').splitlines():
            name,value=line.split();number=int(value)
            if number<0 or name in counters: raise ValueError('Invalid memory.events counter')
            counters[name]=number
        return dict(available=True,path=str(path),scope='guard cgroup, inherited by child unless moved',counters=counters)
    except (OSError,ValueError,StopIteration) as error:
        return dict(available=False,path=str(path) if path else None,reason=type(error).__name__+': '+str(error)[:300])


def child_parent_guard(parent):
    # Linux fallback if the watchdog is killed; normal failures still kill the whole group.
    libc=ctypes.CDLL(None,use_errno=True)
    if libc.prctl(1,signal.SIGKILL,0,0,0)!=0: raise OSError(ctypes.get_errno(),'PR_SET_PDEATHSIG')
    if os.getppid()!=parent: os.kill(os.getpid(),signal.SIGKILL)


def bounded(command, ledger, directory, preflight, *, wall=30, total=60, max_starts=2,
            rss=768*1024*1024, log_cap=8*1024*1024, interval=.01,postflight=None,output_path=None,binding=None,output_cap=1_048_576):
    """Tests supply fake children and smaller limits; production uses fixed ceilings."""
    ledger=Path(ledger);directory=Path(directory)
    ledger.parent.mkdir(parents=True,exist_ok=True)
    if ledger.is_symlink() or Path(str(ledger)+'.lock').is_symlink(): raise ValueError('Ledger symlink')
    with open(str(ledger)+'.lock','a+b') as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        starts,spent=accounting(ledger.read_bytes() if ledger.exists() else b'')
        if starts>=max_starts or spent+wall>total: raise ValueError('Shared start/time budget cannot reserve attempt')
        fd=os.open(ledger,os.O_WRONLY|os.O_CREAT|os.O_APPEND,0o600)
        attempt=starts+1;started=time.monotonic();process=None;selector=None;log=None
        failure=None;code=None;written=0;observed=0;peak=0;root_peak=0;known=set();handlers={}
        root_usage=None;raw_status=None;kill_decisions=[];group_cleaned=False;child_limits=None;child_limits_error='Not yet observed'
        decision_predicate=None;decision_value=None;decision_limit=None
        memory_before=cgroup_memory_events();inherited_limits=resource_limits()
        append(fd,dict(event='reserve',attempt=attempt,reserved_seconds=wall,command_sha256=hashlib.sha256(json.dumps(command).encode()).hexdigest(),
                       command=list(command),inherited_resource_limits=inherited_limits,cgroup_memory_events_before=memory_before,
                       binding=binding or {},limits=dict(wall=wall,total=total,max_starts=max_starts,rss_bytes=rss,log_bytes=log_cap,interval=interval,
                                                        output_path=str(output_path) if output_path else None,output_bytes=output_cap)))
        def terminate(predicate,value,limit):
            nonlocal group_cleaned,failure
            decision=dict(event='kill_decision',attempt=attempt,pid=process.pid,signal=signal.SIGKILL,
                          timestamp_ns=time.time_ns(),monotonic_seconds=time.monotonic(),elapsed_seconds=time.monotonic()-started,
                          predicate=predicate,measured_value=value,limit=limit,root_reaped=code is not None)
            try: append(fd,decision)  # fsync the decision before requesting termination.
            except OSError as error:
                # Losing the journal must not disable cleanup or consume a second root wait.
                decision['recording_failure']=type(error).__name__+': '+str(error)
                failure=failure or 'Kill-decision journal failure'
            decision['signal_requested']=kill_group(process.pid)
            kill_decisions.append(decision);group_cleaned=True
        def reaped(status,usage):
            nonlocal code,root_peak,root_usage,raw_status
            raw_status=status;code=os.waitstatus_to_exitcode(status);process.returncode=code
            root_peak=usage.ru_maxrss*1024
            root_usage=dict(user_cpu_seconds=usage.ru_utime,system_cpu_seconds=usage.ru_stime,
                            max_rss_bytes=root_peak,raw_wait_status=status)
        try:
            directory.mkdir(parents=True,exist_ok=False)
            log=(directory/'prefix.log').open('xb')
            preflight()  # Reserve first: identity/Popen failures consume an attempt and stop retries.
            def interrupted(number,frame): raise InterruptedError('Watchdog signal '+str(number))
            if threading.current_thread() is threading.main_thread():
                for number in (signal.SIGTERM,signal.SIGINT):
                    handlers[number]=signal.signal(number,interrupted)
            parent=os.getpid()
            process=subprocess.Popen(command,stdin=subprocess.DEVNULL,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,
                                     cwd=directory,start_new_session=True,preexec_fn=lambda:child_parent_guard(parent))
            os.set_blocking(process.stdout.fileno(),False)
            selector=selectors.DefaultSelector();selector.register(process.stdout,selectors.EVENT_READ)
            while True:
                elapsed=time.monotonic()-started
                peak=max(peak,tree_rss(process.pid,known))
                try: child_limits=Path(f'/proc/{process.pid}/limits').read_text()
                except OSError as error: child_limits_error=type(error).__name__+': '+str(error)
                if elapsed>=wall or spent+elapsed>=total:
                    failure='wall/shared time limit';decision_predicate='wall' if elapsed>=wall else 'shared_time'
                    decision_value=elapsed if elapsed>=wall else spent+elapsed;decision_limit=wall if elapsed>=wall else total
                elif peak>rss:
                    failure='sampled process-tree RSS limit';decision_predicate='sampled_tree_rss';decision_value=peak;decision_limit=rss
                elif output_path and Path(output_path).exists() and Path(output_path).stat().st_size>output_cap:
                    failure='palette output size limit';decision_predicate='output_bytes';decision_value=Path(output_path).stat().st_size;decision_limit=output_cap
                if failure: break
                if code is None:
                    waited,status,usage=os.wait4(process.pid,os.WNOHANG)
                    if waited:
                        reaped(status,usage)
                        terminate('root_exit_descendant_cleanup',code,None)
                        if root_peak>rss: failure='root peak RSS limit'
                        elif code: failure='child exit '+str(code)
                        if failure: break
                for key,_ in selector.select(min(interval,max(0,wall-elapsed))):
                    chunk=os.read(key.fd,65536)
                    if not chunk: selector.unregister(key.fileobj);continue
                    observed+=len(chunk);keep=min(len(chunk),log_cap-written)
                    log.write(chunk[:keep]);written+=keep
                    if keep<len(chunk):
                        failure='raw log limit';decision_predicate='observed_pipe_bytes';decision_value=observed;decision_limit=log_cap;break
                if failure or (code is not None and not selector.get_map()): break
        except BaseException as error:
            failure=type(error).__name__+': '+str(error)
        finally:
            if process is not None:
                if not group_cleaned:
                    terminate(decision_predicate or ('guard_exception' if failure else 'final_descendant_cleanup'),
                              decision_value if decision_predicate else failure,decision_limit)
                if code is None:
                    _,status,usage=os.wait4(process.pid,0)
                    reaped(status,usage)
                if process.stdout:
                    while observed<log_cap+65536:
                        try: chunk=os.read(process.stdout.fileno(),min(65536,log_cap+65536-observed))
                        except BlockingIOError: break
                        if not chunk: break
                        observed+=len(chunk);keep=min(len(chunk),log_cap-written)
                        log.write(chunk[:keep]);written+=keep
                    process.stdout.close()
                    if observed>log_cap and not failure: failure='raw log limit'
            if selector: selector.close()
            if log: log.flush();os.fsync(log.fileno());log.close()
            for number,handler in handlers.items(): signal.signal(number,handler)
            if not failure and postflight:
                try: postflight()
                except BaseException as error: failure='Verification '+type(error).__name__+': '+str(error)
            elapsed=time.monotonic()-started
            if not failure and (elapsed>wall or spent+elapsed>total): failure='final wall/shared time limit'
            if not failure and root_peak>rss: failure='final root peak RSS limit'
            record=dict(event='finish',attempt=attempt,seconds=elapsed,exit=code,failure=failure,
                        spawned=process is not None,pid=process.pid if process else None,observed_pids=sorted(known),
                        sampled_tree_peak_bytes=peak,root_wait4_peak_bytes=root_peak,
                        retained_log_bytes=written,observed_pipe_bytes=observed,log_sha256=sha(directory/'prefix.log') if log else None)
            record.update(root_wait4_rusage=root_usage,raw_wait_status=raw_status,command=list(command),
                          inherited_resource_limits=inherited_limits,child_resource_limits_last_read=child_limits,
                          child_resource_limits_available=child_limits is not None,
                          child_resource_limits_unavailable_reason=child_limits_error if child_limits is None else None,
                          cgroup_memory_events_before=memory_before,cgroup_memory_events_after=cgroup_memory_events(),
                          kill_decisions=kill_decisions,
                          root_signal_observation=('guard_SIGKILL_requested_before_root_wait' if any(not d['root_reaped'] and d['signal_requested'] for d in kill_decisions)
                                                   else 'SIGKILL_observed_before_guard_termination' if code==-signal.SIGKILL else None))
            append(fd,record);os.close(fd)
        if failure: raise RuntimeError(json.dumps(record,sort_keys=True))
        return record
