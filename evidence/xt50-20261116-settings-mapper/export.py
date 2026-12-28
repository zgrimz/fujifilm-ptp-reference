#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Reviewed projection of the 2026-11-16 settings_mapper runs; private originals are read, never copied."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from settings_mapper_package import package_main

SIGMA = "Sigma 18-50mm f/2.8 DC DN Contemporary"
SPEC = {"evidenceId": "xt50-20261116-settings-mapper",
        "inventory": "xt50-20261116-sources.json",
        "sourceRevision": "c14f5280fb5d99c3b892423d13043cd989ea6a78",
        "sourceDirectory": "hardware-runs/settings-mapper-x-t50-2026-11-16",
        # In start order, numbered as settings_mapper_package.run_directories numbers them. The originals
        # don't record the lens; these are the operator's account.
        "runs": [("survey-X-T50-1.32-20261116-1", SIGMA),
                 ("survey-X-T50-1.32-20261116-2", SIGMA),
                 ("map-X-T50-1.32-20261116-3", SIGMA),
                 ("map-X-T50-1.32-20261116-4", SIGMA),
                 ("map-X-T50-1.32-20261116-5", "Fujifilm XF 23mm f/2.8 R WR")]}


if __name__ == "__main__":
    raise SystemExit(package_main(SPEC, __file__))
