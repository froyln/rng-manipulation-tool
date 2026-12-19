"""Named GENERATED-only runtime; inactive until exact reviewed local binding exists."""
import hashlib
import json
import os
from pathlib import Path
import sys
from runtime_assets import installed

TOOL = Path(__file__).resolve().parent
BINDING = TOOL / "generated-runtime-current-binding.json"
PROFILE = TOOL / "generated-runtime-current-profile.json"
PROFILE_SHA = "1791d786f0fdc08c2a37ff0cb5958eace6586eef4f656cba316fe40961415961"
BINDING_SHA = "b5b3b0ed8041b81ed6a6fdd7950d427661504ce9683473c32ab00d942c7f5798"
PROFILE_ID = "official-server-generated-s2-current-v2"


def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def selected():
    return inspect_binding(BINDING)


def inspect_binding(path):
    if any(os.environ.get(k) for k in ('THREADSTONE_GENERATED_PROFILE','THREADSTONE_GENERATED_BINDING')):raise ValueError('Generated runtime overrides prohibited.')
    if not path.exists():
        if path.is_symlink():raise ValueError('Generated runtime binding is a broken symlink.')
        return None
    if path.is_symlink() or sha(path)!=BINDING_SHA:raise ValueError('Generated runtime binding identity changed.')
    binding=json.loads(path.read_text())
    if binding!={'schema':'generated-runtime-binding-v2','profile_id':PROFILE_ID,'profile_sha256':PROFILE_SHA}:raise ValueError('Unsupported generated runtime binding.')
    if PROFILE.is_symlink() or sha(PROFILE)!=PROFILE_SHA:raise ValueError('Generated runtime profile identity changed.')
    profile=json.loads(PROFILE.read_text())
    if profile['id']!=PROFILE_ID or profile['scope']!='GENERATED-only Java1.12.2 DEFAULT Overworld; structuresON; emptyoptions':raise ValueError('Unsupported generated runtime domain.')
    if str(Path(sys.executable).absolute())!=profile['python']['path'] or sha(sys.executable)!=profile['python']['sha256']:raise ValueError('Generated runtime Python identity changed.')
    for name in ('JAVA_TOOL_OPTIONS', '_JAVA_OPTIONS', 'JDK_JAVA_OPTIONS', 'CLASSPATH'):
        if name in os.environ:
            raise ValueError('Generated runtime JVM injection.')
    for path,digest in profile['files'].items():
        if sha(installed(path))!=digest:raise ValueError('Generated runtime artifact changed: '+path)
    for name,link in profile['runtime_links'].items():
        if os.readlink(name)!=link['target'] or str(Path(name).resolve())!=link['resolved']:raise ValueError('Generated runtime link drift.')
    for key in ('classes','jar','palette'):
        profile[key]=str(installed(profile[key]))
    profile['class_files']=[str(installed(path)) for path in profile['class_files']]
    directory=Path(profile['classes'])
    if sorted(str(p) for p in directory.rglob('*') if p.is_file())!=sorted(profile['class_files']):raise ValueError('Generated runtime helper shadow files.')
    if any(Path(p).is_symlink() or Path(p).stat().st_mode&0o777!=0o444 for p in profile['class_files']+[profile['jar']]):raise ValueError('Generated runtime artifact is not immutable/read-only.')
    profile['profile_sha256']=PROFILE_SHA
    return profile
