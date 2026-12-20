"""Compatibility entry point for the standalone Rust calculator builder."""
from pathlib import Path
import subprocess

TOOL = Path(__file__).resolve().parent


def build():
    subprocess.run(['cargo', 'run', '--locked', '--manifest-path', 'witch/Cargo.toml',
                    '--bin', 'build-engines'], cwd=TOOL, check=True)


if __name__ == '__main__':
    build()
