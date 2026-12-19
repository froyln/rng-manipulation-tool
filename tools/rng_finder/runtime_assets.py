"""Resolve immutable receipt paths against the installed local artifact set."""
from pathlib import Path

RECEIPT_ROOT = Path.home() / '.local/share/rng-finder/receipts'
INSTALL_ROOT = Path.home() / '.local/share/rng-finder/runtime'


def installed(path):
    logical = Path(path)
    if logical.is_relative_to(RECEIPT_ROOT):
        relative = logical.relative_to(RECEIPT_ROOT)
        if '..' in relative.parts:
            raise ValueError('Invalid runtime receipt path')
        return INSTALL_ROOT / relative
    return logical
