#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Reviewed export of the profile rebuilt from an X-E5 owner's 2026-12-20 desktop-mapper run; the private
archive is read, never copied."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from settings_profile_package import package_main

SPEC = {"evidenceId": "xe5-20261220-settings-profile",
        "inventory": "xe5-20261220-sources.json",
        "sourceRevision": "5f0f6377bf3f6d2e5225f7638f3b929845188e3d",
        "sourceDirectory": "hardware-runs/settings-mapper-x-e5-2026-12-20",
        "profile": "derived/profile.json",
        "observer": "owner",
        "ownerAgreedToPublication": True,
        # The run's date is the owner's local date, from the run folder the desktop mapper named.
        "runDate": "2026-12-20",
        "sourceNote": "The archive holds the run folder as the owner sent it. The desktop mapper that made it "
                      "withholds identity itself: each settings file holds the header fields the analysis reads "
                      "and the bytes that changed during the run, and zero everywhere else, the serial number "
                      "included, and the bank names the run wrote over are filler. The maintainers rebuilt the "
                      "profile from that folder with tools/settings_mapper.py analyze."}


if __name__ == "__main__":
    raise SystemExit(package_main(SPEC, __file__))
