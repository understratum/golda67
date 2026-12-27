"""Reuse fork fault cases with the private run-and-join composition."""
import pathlib
import runpy
import sys

sys.argv.append('joined')
runpy.run_path(str(pathlib.Path(__file__).with_name('linux_scope_start_fault.py')), run_name='__main__')
