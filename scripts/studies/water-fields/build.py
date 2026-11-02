#!/usr/bin/env python3
"""Executed by snaprun in a pinned snapshot. Only the identical measurement example is added."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
source = Path(sys.argv[1]).resolve()
shutil.copyfile(source, Path('crates/cubarium/examples/water_fields_profile.rs'))
subprocess.run(['nice', '-n', '19', 'cargo', 'build', '--release', '-p', 'cubarium',
                '--example', 'water_fields_profile', '-j', '2'], check=True,
               env=os.environ | {'CARGO_BUILD_JOBS': '2'})
