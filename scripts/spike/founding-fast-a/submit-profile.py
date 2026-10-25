#!/usr/bin/env python3
"""FOUNDING-FAST-A adaptation of the original founding-profile submit helper."""
from pathlib import Path
import runpy
import sys
sys.argv += ['--mode', 'profile']
runpy.run_path(str(Path(__file__).with_name('submit.py')), run_name='__main__')
