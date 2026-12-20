"""Compare dynamic profile selection using read-only data and public code."""
import argparse
import json
from pathlib import Path
import subprocess
from unittest.mock import patch

from check_dynamic_binding import SUBSET, WORKER, fixture
import populated_cleanup
import populated_dynamic
import populated_farm


def compare(tool):
    with patch.object(populated_cleanup, 'REGISTRATION', tool / 'populated-reference-binding.json'), \
            patch.object(populated_dynamic, 'TOOL', tool), \
            patch.object(populated_dynamic, 'BINDING', tool / populated_dynamic.BINDING.name), \
            patch.object(populated_farm, 'BINDING', tool / populated_farm.BINDING.name), \
            patch.object(populated_farm, 'CONTEXT_BINDING', tool / populated_farm.CONTEXT_BINDING.name):
        profile = populated_dynamic.identity()
    assert profile is not None
    _, binding = fixture(profile)

    def inspect(value, **kwargs):
        request = dict(format='dynamic-binding', path=str(tool), binding=value, targets=SUBSET, **kwargs)
        return subprocess.run([WORKER.resolve()], input=json.dumps(request), text=True,
                              capture_output=True, timeout=90)

    result = inspect(binding)
    assert result.returncode == 0, result.stderr[:150]
    assert json.loads(result.stdout) == {'coverage_valid': True, 'receipt_verified': False}
    for result in (inspect(dict(binding, observer='changed')), inspect(binding, profile=profile)):
        assert result.returncode and not result.stdout
    print('Registered dynamic identity and synthetic request matched. Drift and ambiguous profile rejected.')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('tool', type=Path)
    compare(parser.parse_args().tool.resolve())
