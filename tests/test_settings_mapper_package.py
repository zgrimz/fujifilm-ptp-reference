# SPDX-License-Identifier: MIT
"""Integrity and disclosure checks for the sanitized 2026-11-16 settings_mapper package; no original needed."""

import contextlib
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import re
import struct
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
EVIDENCE = ROOT / "evidence"
PACKAGE = EVIDENCE / "xt50-20261116-settings-mapper"
# The archive directory holds the runs' bank backups, which no inventory lists.
BANK_BACKUPS_LEFT_OUT = 5


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


HELPER = load("settings_mapper_package", EVIDENCE / "settings_mapper_package.py")
EXPORT = load("settings_mapper_export", PACKAGE / "export.py")
STEP_KEYS = {"run", "index", "kind", "download", "previousDownload", "property", "setting", "writtenUnsigned",
             "readbackUnsigned", "originalUnsigned", "response", "outcome", "whiteBalanceMode", "referenceDownload",
             "bank", "preconditions", "nameLength"}


def jsonl(name):
    return [json.loads(line) for line in (PACKAGE / name).read_text().splitlines()]


class SettingsMapperPackageTests(unittest.TestCase):
    def test_artifacts_inventory_and_generators_match_the_manifest(self):
        manifest = json.loads((PACKAGE / "manifest.json").read_text())
        inventory_bytes = (EVIDENCE / EXPORT.SPEC["inventory"]).read_bytes()
        inventory = json.loads(inventory_bytes)
        self.assertEqual(manifest["source"]["inventorySha256"], hashlib.sha256(inventory_bytes).hexdigest())
        self.assertEqual(manifest["source"]["revision"], inventory["revision"])
        self.assertEqual(manifest["source"]["archiveDirectory"], inventory["directory"])
        self.assertEqual(EXPORT.SPEC["sourceRevision"], inventory["revision"])
        self.assertFalse(inventory["originalsIncluded"])
        self.assertEqual(inventory["retrievedDirectoryFileCount"],
                         len(inventory["artifacts"]) + BANK_BACKUPS_LEFT_OUT)
        for name, metadata in manifest["artifacts"].items():
            content = (PACKAGE / name).read_bytes()
            self.assertEqual(len(content), metadata["bytes"], name)
            self.assertEqual(hashlib.sha256(content).hexdigest(), metadata["sha256"], name)
        for file_key, hash_key in (("generator", "generatorSha256"), ("sharedGenerator", "sharedGeneratorSha256")):
            self.assertEqual(hashlib.sha256((PACKAGE / manifest["transform"][file_key]).read_bytes()).hexdigest(),
                             manifest["transform"][hash_key])

    def test_coverage_counts_and_order(self):
        manifest = json.loads((PACKAGE / "manifest.json").read_text())
        runs = json.loads((PACKAGE / "runs.json").read_text())["runs"]
        self.assertEqual([run["run"] for run in runs], [run for run, _ in EXPORT.SPEC["runs"]])
        downloads, changes, steps = jsonl("downloads.jsonl"), jsonl("changes.jsonl"), jsonl("steps.jsonl")
        self.assertEqual(len(downloads), sum(run["downloads"] for run in runs))
        self.assertEqual(len(changes), len(downloads) - 1)
        self.assertEqual(manifest["coverage"]["downloads"], len(downloads))
        self.assertEqual(manifest["coverage"]["steps"], len(steps))
        self.assertEqual(manifest["coverage"]["transitionsBetweenRuns"], len(runs) - 1)

    def test_no_name_text_identity_or_settings_file_is_copied(self):
        for row in jsonl("steps.jsonl"):
            self.assertLessEqual(set(row), STEP_KEYS)
        for row in jsonl("downloads.jsonl"):
            self.assertEqual(row["model"], "X-T50")
            self.assertEqual(row["bytes"], HELPER.FILE_SIZE)
        names = {path.name for path in PACKAGE.iterdir()}
        self.assertEqual(names, {"README.md", "export.py", "manifest.json", "runs.json", "steps.jsonl",
                                 "downloads.jsonl", "changes.jsonl", "checksum.json"})
        for path in PACKAGE.iterdir():
            self.assertNotIn(b"FUJIFILMX-BACKUP", path.read_bytes(), path.name)

    def test_byte_values_only_in_bank_setting_regions(self):
        for row in jsonl("changes.jsonl"):
            for change in row["bankSettingBytes"]:
                self.assertEqual(HELPER.region(int(change["offset"], 16)), ("setting", change["bank"]))
                self.assertLessEqual(set(change), {"bank", "relative", "offset", "old", "new"})
            for offset in row["otherOffsets"]:
                self.assertEqual(HELPER.region(int(offset, 16))[0], "other")

    def test_checksum_constant_is_withheld_and_the_rule_holds_within_runs(self):
        checksum = json.loads((PACKAGE / "checksum.json").read_text())
        self.assertFalse(checksum["constantPublished"])
        self.assertEqual(set(checksum), {"offset", "constantPublished", "distinctWholeFileConstantsPerRun",
                                         "distinctWholeFileConstantsAllRuns", "uncoveredSpansTested",
                                         "distinctWholeFileConstantsAllRunsOutsideUncoveredSpans"})
        self.assertEqual(set(checksum["distinctWholeFileConstantsPerRun"].values()), {1})
        self.assertEqual(checksum["distinctWholeFileConstantsAllRunsOutsideUncoveredSpans"], 1)
        for row in jsonl("changes.jsonl"):
            if row["from"]["run"] == row["to"]["run"]:
                self.assertTrue(row["checksum"]["incrementalRuleHolds"])
            else:
                self.assertIsNone(row["step"])
            self.assertTrue(row["checksum"]["holdsOutsideUncoveredSpans"])

    def test_the_exporter_refuses_a_file_whose_hash_differs(self):
        with tempfile.TemporaryDirectory() as directory:
            archive = Path(directory)
            stamped, run = "map-X-T50-1.32-20261116-000000", "map-X-T50-1.32-20261116-1"
            (archive / "runs" / stamped).mkdir(parents=True)
            steps = json.dumps({"meta": {"model": "X-T50", "firmware": "1.32"}, "files": [], "steps": []}).encode()
            (archive / "runs" / stamped / "steps.json").write_bytes(steps)
            inventory = {"revision": "0" * 40, "directory": "hardware-runs/test",
                         "artifacts": [{"path": "runs/%s/steps.json" % run, "sha256": "0" * 64}]}
            spec = {"evidenceId": "test", "inventory": "unused", "sourceRevision": "0" * 40,
                    "sourceDirectory": "hardware-runs/test", "runs": [(run, None)]}
            with self.assertRaisesRegex(ValueError, "SHA-256 differs"):
                HELPER.build_package(archive, json.dumps(inventory).encode(), spec, PACKAGE / "export.py")

    def test_runs_are_numbered_in_start_order_within_a_day(self):
        with tempfile.TemporaryDirectory() as directory:
            stamped = ["map-X-T50-1.32-20261116-000200", "survey-X-T50-1.32-20261116-000100",
                       "survey-X-T50-1.32-20261117-000000", "map-X-T50-1.32-20261116-000300"]
            for name in stamped + ["notes"]:
                (Path(directory) / "runs" / name).mkdir(parents=True)
            self.assertEqual(HELPER.run_directories(directory),
                             {"survey-X-T50-1.32-20261116-1": stamped[1], "map-X-T50-1.32-20261116-2": stamped[0],
                              "map-X-T50-1.32-20261116-3": stamped[3], "survey-X-T50-1.32-20261117-1": stamped[2]})

    def test_the_package_and_its_inventory_carry_no_time_of_day(self):
        clock = re.compile(rb"\d{8}[-T_]\d{4}|\d{2}:\d{2}")
        for path in [*PACKAGE.iterdir(), EVIDENCE / EXPORT.SPEC["inventory"]]:
            self.assertIsNone(clock.search(path.read_bytes()), path.name)
        for run in json.loads((PACKAGE / "runs.json").read_text())["runs"]:
            self.assertNotIn("startedLocal", run)

    def test_the_exporter_refuses_an_archive_inside_the_checkout(self):
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            HELPER.package_main(EXPORT.SPEC, PACKAGE / "export.py", [str(ROOT / "evidence")])

    def test_region_classification(self):
        c7 = HELPER.record_start(7)
        self.assertEqual(c7, 0x11000)
        self.assertEqual(HELPER.region(c7 + 0x61), ("setting", 7))
        self.assertEqual(HELPER.region(c7 - 0x74), ("setting", 7))
        self.assertEqual(HELPER.region(c7 + 0x1EA), ("name", 7))
        self.assertEqual(HELPER.region(0x34), ("other", None))
        self.assertEqual(HELPER.region(0x108), ("checksum", None))
        data = bytearray(HELPER.FILE_SIZE)
        struct.pack_into("<H", data, HELPER.CHECKSUM, 5)
        self.assertEqual(HELPER.checksum_low(bytes(data)), 5)


if __name__ == "__main__":
    unittest.main()
