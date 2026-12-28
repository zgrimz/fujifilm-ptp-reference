#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Reviewed export of the profile rebuilt from an X-E5 owner's 2026-12-15 desktop-mapper run; the private
archive is read, never copied."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from settings_profile_package import package_main

SPEC = {"evidenceId": "xe5-20261215-settings-profile",
        "inventory": "xe5-20261215-sources.json",
        "sourceRevision": "c13b01bab58c9bf4074fe873345f84b5cbee7d97",
        "sourceDirectory": "hardware-runs/settings-mapper-x-e5-2026-12-15",
        "profile": "derived/profile.json",
        "observer": "owner",
        "ownerAgreedToPublication": True,
        # The run's date is the owner's local date, from the run folder the desktop mapper named.
        "runDate": "2026-12-15",
        "sourceNote": "The archive holds a scrubbed copy of the run the owner sent: identifying fields of the "
                      "settings files and the bank names were replaced by filler of the same length and byte sum "
                      "before archiving, and the run as received isn't archived. The maintainers rebuilt the "
                      "profile from that copy with tools/settings_mapper.py analyze."}


if __name__ == "__main__":
    raise SystemExit(package_main(SPEC, __file__))
