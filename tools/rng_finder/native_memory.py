"""Read-only Linux cgroup-v2 native admission. It does not reserve memory."""
import json
from pathlib import Path, PurePosixPath
import time

REQUIRED = (2 * 1024 + 512) * 1024**2


def probe(competing_bytes, proc=Path("/proc/self"), meminfo=Path("/proc/meminfo")):
    if type(competing_bytes) is not int or competing_bytes < 0:
        raise ValueError("Unknown competing admissions")
    start = time.monotonic_ns()
    mem = [line.split() for line in meminfo.read_text().splitlines() if line.startswith("MemAvailable:")]
    if len(mem) != 1 or len(mem[0]) != 3 or mem[0][2] != "kB":
        raise ValueError("Unknown host memory availability")
    available = int(mem[0][1]) * 1024
    groups = (proc / "cgroup").read_text().splitlines()
    if len(groups) != 1 or not groups[0].startswith("0::/"):
        raise ValueError("Unqualified memory cgroup hierarchy")
    group = PurePosixPath(groups[0].removeprefix("0::"))
    if ".." in group.parts:
        raise ValueError("Ambiguous memory cgroup path")
    mounts = [line.split(" - ", 1) for line in (proc / "mountinfo").read_text().splitlines()]
    v2 = [first.split() for first, rest in mounts if rest.split()[0] == "cgroup2"]
    if len(v2) != 1 or v2[0][3] != "/" or "\\" in v2[0][4]:
        raise ValueError("Unknown or partially visible cgroup ancestry")
    mount = Path(v2[0][4])
    leaf = mount.joinpath(*group.parts[1:])
    levels = []
    for parent in (leaf, *leaf.parents):
        if parent == mount:
            break
        current = int((parent / "memory.current").read_text())
        if current < 0:
            raise ValueError("Unknown cgroup memory use")
        for name in ("memory.max", "memory.high"):
            raw = (parent / name).read_text().strip()
            if raw != "max":
                levels.append(dict(path=str(parent), limit=name, remaining_bytes=int(raw) - current))
    if not levels and leaf != mount and not (leaf / "memory.max").is_file():
        raise ValueError("Unqualified memory controller")
    bounds = [available, *[limit["remaining_bytes"] for limit in levels]]
    elapsed_ns = time.monotonic_ns() - start
    if elapsed_ns > 250_000_000:
        raise ValueError("Memory admission sample stale")
    return dict(admitted=min(bounds) - competing_bytes > REQUIRED, host_available_bytes=available,
                finite_cgroup_bounds=levels, competing_admission_bytes=competing_bytes,
                required_strictly_above_bytes=REQUIRED, sample_elapsed_ns=elapsed_ns,
                sample_boot_seconds=time.clock_gettime(time.CLOCK_BOOTTIME), reservation=False)


if __name__ == "__main__":
    import sys
    observation = probe(int(sys.argv[1]))
    print(json.dumps(observation, sort_keys=True))
    sys.exit(0 if observation["admitted"] else 1)
