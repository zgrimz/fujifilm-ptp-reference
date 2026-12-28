# SPDX-License-Identifier: MIT
"""Disclosure checks that hold for every private-source inventory in evidence/."""

import json
from pathlib import Path
import re
import unittest

EVIDENCE = Path(__file__).resolve().parents[1] / "evidence"
# Where a bank backup is kept: bankprobe.py and settings_mapper.py write backups/bankprobe-<model>-C<bank>-<time>.json,
# the desktop mapper writes backups/C<bank>.json, and one archive directory holds them in usb-backups/. A settings
# backup file in a backups folder is binary, and a bankprobe log has no bank in its name.
BANK_BACKUP = re.compile(r"(^|/)([^/]*-)?backups/[^/]*\.json$|(^|/)bankprobe-[^/]*-C\d+-[^/]*\.json$")


class SourceInventoryTests(unittest.TestCase):
    def test_no_inventory_lists_a_bank_backup(self):
        """A package publishes the bank's values, so a hash over the backup would stand in for the bank's name."""
        inventories = sorted(EVIDENCE.glob("*-sources.json"))
        self.assertTrue(inventories)
        for inventory in inventories:
            with self.subTest(inventory=inventory.name):
                paths = [item["path"] for item in json.loads(inventory.read_text())["artifacts"]]
                self.assertEqual([path for path in paths if BANK_BACKUP.search(path)], [])

    def test_the_pattern_tells_a_bank_backup_from_a_log_and_a_settings_file(self):
        for path in ("runs/map-X-T50-1.32-20261116-3/backups/bankprobe-X-T50-C6-2.json",
                     "runs/map-X-E5-1.12-20261215-1/backups/C1.json",
                     "usb-backups/c3.json",
                     "bankprobe-X-T50-C7-1-live.json"):
            self.assertRegex(path, BANK_BACKUP)
        for path in ("logs/bankprobe-20261015-232441.json",
                     "backups/bluetooth-backup-2026-11-17-1.bin",
                     "runs/map-X-T50-1.32-20261116-3/steps.json"):
            self.assertNotRegex(path, BANK_BACKUP)


if __name__ == "__main__":
    unittest.main()
