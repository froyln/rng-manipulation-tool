"""Advanced Witch's separately pinned current-JDK StrictMath backend; no RNG ownership."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
PROFILE = ROOT/'tools/rng_finder/examples/strict-runtime.json'
PROFILE_SHA256 = '448dd1d2e01636e2f3f3b8c9386ba9eed5c1ccf9a57383b01d1b9aa2cb9df1b8'
_backend = None


def digest(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def profile():
    if digest(PROFILE) != PROFILE_SHA256:
        raise ValueError('Advanced StrictMath profile changed')
    value = json.loads(PROFILE.read_text())
    if value['schema'] != 'advanced-witch-strictmath-v1':
        raise ValueError('Advanced StrictMath profile schema')
    for entry in value['jdk_files']:
        if digest(entry['path']) != entry['sha256']:
            raise ValueError('Advanced StrictMath JDK changed')
    if digest(ROOT/value['source']) != value['source_sha256']:
        raise ValueError('Advanced StrictMath source changed')
    for name in ('JAVA_TOOL_OPTIONS', '_JAVA_OPTIONS', 'JDK_JAVA_OPTIONS', 'CLASSPATH'):
        if os.environ.get(name):
            raise ValueError('Advanced StrictMath JVM environment override: '+name)
    return value


def backend():
    global _backend
    value = profile()
    if _backend is None:
        directory = tempfile.TemporaryDirectory(prefix='advanced-strict-')
        try:
            subprocess.run([value['jdk_files'][1]['path'], '-proc:none', '-cp', directory.name,
                '-d', directory.name, str(ROOT/value['source'])],
                check=True, capture_output=True, timeout=20)
            _backend = directory, digest(Path(directory.name)/'StrictGaussian.class')
        except BaseException:
            directory.cleanup()
            raise
    directory, compiled = _backend
    if digest(Path(directory.name)/'StrictGaussian.class') != compiled:
        raise ValueError('Advanced StrictMath cached class changed')
    return value, directory.name


def multiplier(bits):
    if not isinstance(bits, str) or not re.fullmatch('[0-9a-f]{16}', bits):
        raise ValueError('Advanced StrictMath requires raw double bits')
    value, directory = backend()
    return subprocess.run([value['jdk_files'][0]['path'], '-Xmx64m', '-cp', directory,
        'StrictGaussian', bits], check=True, capture_output=True, text=True, timeout=5).stdout.strip()
