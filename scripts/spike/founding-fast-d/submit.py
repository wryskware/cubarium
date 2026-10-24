#!/usr/bin/env python3
"""Submit exact placement checks, parity and eidolon profiles; never wait."""
from pathlib import Path
import runpy
import sys

here = Path(__file__).resolve().parent
sys.argv += ['--name', 'founding-fast-d', '--base', '62a2cb5c',
             '--checks-script', str(here / 'checks.sh')]
runpy.run_path(str(here.parent / 'founding-fast-a/submit.py'), run_name='__main__')
