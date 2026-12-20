"""Run the public Python reference worker with its original assembly path."""

import os
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import backend
import desktop_worker


if __name__ == '__main__':
    backend.BINARY = Path(sys.argv[1]).resolve(strict=True)
    os.environ['RNG_PYTHON_ASSEMBLY'] = '1'
    sys.exit(desktop_worker.main())
