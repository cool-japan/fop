"""Runs the functions of engine.py and api.py with the package fop2 that is installed

    python wheel.py 0.2.0

The number is the version that the package has to have. pypi-publish.yml calls this for each
wheel before it is published.
"""

import importlib.metadata
import os
import pathlib
import re
import subprocess
import sys

# 2026-01-02 03:04:05 UTC, as in engine.rs
DATE = "1767323045"
HERE = pathlib.Path(__file__).parent


def check_the_package(version):
    import fop

    installed = importlib.metadata.version("fop2")
    module = fop.version().split()[-1]
    if not installed == module == version:
        sys.exit(f"the package is {installed}, the module {module}, and not {version}")
    # Not the source next to this file
    place = pathlib.Path(importlib.metadata.distribution("fop2").locate_file("fop")).resolve()
    if pathlib.Path(fop.__file__).resolve().parent != place:
        sys.exit(f"{fop.__file__} is not in the installed package")


def main():
    check_the_package(*sys.argv[1:])
    environment = dict(os.environ, SOURCE_DATE_EPOCH=DATE, PYTHONPATH=str(HERE))
    failed = []
    count = 0
    for file in ["engine", "api"]:
        source = (HERE / f"{file}.py").read_text(encoding="utf-8")
        for name in re.findall(r"^def (test_\w+)\(", source, re.MULTILINE):
            count += 1
            program = f"import {file}; {file}.{name}()"
            command = [sys.executable, "-W", "error", "-B", "-c", program]
            is_good = subprocess.run(command, env=environment).returncode == 0
            print("ok    " if is_good else "FAILED", name, flush=True)
            if not is_good:
                failed.append(name)
    print(f"{count} tests, {len(failed)} failed")
    if failed or count < 50:
        sys.exit(1)


main()
