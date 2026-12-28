#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Sanitized companion export of hash-pinned settings_mapper.py runs.

The originals are settings backup files, which carry the body's serial number and other identifying
data, plus step logs that hold bank names. This module reads them, checks every file it reads against
the private-source inventory, and writes byte offsets, bank-setting byte values, step outcomes and
checksum arithmetic. It never writes a settings file, a name, a byte outside the allowlisted bank
regions, or the checksum's whole-file constant, and it never runs camera operations.
"""

import argparse
import collections
import hashlib
import json
from pathlib import Path
import re
import struct

FILE_SIZE = 70524
MAGIC = b"FUJIFILMX-BACKUP"
CHECKSUM = 0x108
CHECKSUM_SPAN = range(CHECKSUM, CHECKSUM + 4)
PAYLOAD_START = 0xA8
RECORD_C1 = 0xF800
RECORD_STRIDE = 0x400
NAME_RELATIVE = 0x1EA
NAME_FIELD = 26
# Bank settings sit from 0x80 before a record's start up to its name; only those bytes keep values.
SETTINGS_BEFORE_RECORD = 0x80
WRITTEN_BANKS = (6, 7)
# The bytes seen to change between runs without the checksum following, widened to dialin-tools'
# X100VI spans; used only to test whether one whole-file constant fits, never to publish it.
UNCOVERED_SPANS = (range(0xF6BC, 0xF6D6), range(0xF71E, 0xF72A))

STEP_KINDS = frozenset({"baseline", "noop", "reference", "name", "write", "wb_entry", "check_name", "final"})
HEX = re.compile(r"0x[0-9A-Fa-f]{1,8}\Z")
PURPOSE = re.compile(r"[A-Za-z0-9_ ]{1,48}\Z")
LOCAL_TIME = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\Z")
# The mapper names a run directory by its local start time. A package numbers a day's runs in start
# order instead, and carries no time of day.
ARCHIVE_RUN = re.compile(r"((?:survey|map)-X-T50-1\.32-(\d{8}))-(\d{6})\Z")
RUN_NAME = re.compile(r"(survey|map)-X-T50-1\.32-\d{8}-[1-9]\d?\Z")


def record_start(bank):
    return RECORD_C1 + (bank - 1) * RECORD_STRIDE


def region(offset):
    """Classify an offset as the checksum, a written bank's settings or name, or anything else."""
    if offset in CHECKSUM_SPAN:
        return ("checksum", None)
    for bank in WRITTEN_BANKS:
        start = record_start(bank)
        if start - SETTINGS_BEFORE_RECORD <= offset < start + NAME_RELATIVE:
            return ("setting", bank)
        if start + NAME_RELATIVE <= offset < start + NAME_RELATIVE + NAME_FIELD:
            return ("name", bank)
    return ("other", None)


def relative(offset, bank):
    delta = offset - record_start(bank)
    return ("+" if delta >= 0 else "-") + "0x%X" % abs(delta)


def hex_code(value):
    if not isinstance(value, str) or not HEX.fullmatch(value):
        raise ValueError("expected a hexadecimal code")
    return "0x%04X" % int(value, 16)


def small_int(value, maximum=0xFFFF):
    if type(value) is not int or not 0 <= value <= maximum:
        raise ValueError("expected a bounded unsigned integer")
    return value


def optional(value, convert):
    return None if value is None else convert(value)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def json_bytes(value):
    return (json.dumps(value, ensure_ascii=True, indent=1) + "\n").encode("utf-8")


def jsonl_bytes(rows):
    return b"".join((json.dumps(row, ensure_ascii=True, separators=(",", ":")) + "\n").encode("utf-8") for row in rows)


def run_directories(archive_directory):
    """The archive's run directories by the names a package gives them: a day's runs, numbered in start order."""
    runs = Path(archive_directory) / "runs"
    stamped = sorted((match.group(2), match.group(3), match.group(1), path.name)
                     for path in (runs.iterdir() if runs.is_dir() else ())
                     if (match := ARCHIVE_RUN.fullmatch(path.name)))
    numbered, in_day = {}, collections.Counter()
    for day, _, prefix, name in stamped:
        in_day[day] += 1
        numbered["%s-%d" % (prefix, in_day[day])] = name
    return numbered


class VerifiedArchive:
    """Reads files from the archive directory only after matching the inventory's SHA-256.

    The inventory and every caller name a run directory as run_directories does.
    """

    def __init__(self, directory, inventory):
        self.directory = Path(directory)
        self.hashes = {item["path"]: item["sha256"] for item in inventory["artifacts"]}
        self.runs = run_directories(directory)
        self.read = set()

    def bytes(self, relative_path):
        expected = self.hashes.get(relative_path)
        if expected is None:
            raise ValueError("file not in the inventory: " + relative_path)
        parts = relative_path.split("/")
        if parts[0] == "runs" and len(parts) > 1:
            if parts[1] not in self.runs:
                raise ValueError("no such run in the archive: " + parts[1])
            parts[1] = self.runs[parts[1]]
        data = self.directory.joinpath(*parts).read_bytes()
        if sha256(data) != expected:
            raise ValueError("SHA-256 differs from the inventory: " + relative_path)
        self.read.add(relative_path)
        return data

    def json(self, relative_path):
        return json.loads(self.bytes(relative_path))


def plan(keys):
    if keys is None:
        return None
    if not all(isinstance(key, str) and re.fullmatch(r"[a-z_]{1,32}", key) for key in keys):
        raise ValueError("unexpected plan entry")
    return list(keys)


def precondition(write):
    """A write the mapper made to put the bank in a state the swept setting needs."""
    if write["outcome"] not in ("matched", "semantic-only", "mismatched", "refused"):
        raise ValueError("unexpected outcome")
    return {"writtenUnsigned": small_int(write["wire"]), "response": hex_code(write["rc"]),
            "readbackUnsigned": optional(write.get("read"), small_int), "outcome": write["outcome"]}


def step_row(run, step):
    kind = step["kind"]
    if kind not in STEP_KINDS:
        raise ValueError("unexpected step kind")
    row = {"run": run, "index": small_int(step["idx"]), "kind": kind,
           "download": optional(step.get("file"), small_int), "previousDownload": optional(step.get("prev_file"), small_int)}
    if "property" in step:
        row["property"] = "name" if step["property"] == "name" else hex_code(step["property"])
    if "key" in step:
        if not re.fullmatch(r"[a-z_]{1,32}", step["key"]):
            raise ValueError("unexpected setting key")
        row["setting"] = step["key"]
    for source, target in (("wire", "writtenUnsigned"), ("read", "readbackUnsigned")):
        if source in step:
            row[target] = small_int(step[source])
    if kind == "reference":
        row["originalUnsigned"] = row.pop("writtenUnsigned", None)
    for source, target in (("rc", "response"),):
        if source in step:
            row[target] = hex_code(step[source])
    if "outcome" in step:
        if step["outcome"] not in ("matched", "semantic-only", "mismatched", "refused"):
            raise ValueError("unexpected outcome")
        row["outcome"] = step["outcome"]
    if "mode" in step:
        row["whiteBalanceMode"] = hex_code(step["mode"])
    if "ref" in step:
        row["referenceDownload"] = small_int(step["ref"])
    if "bank" in step:
        row["bank"] = small_int(step["bank"], 7)
    if "preconditions" in step:
        row["preconditions"] = {hex_code(key): precondition(value) for key, value in sorted(step["preconditions"].items())}
    if "text" in step:
        # A name written by the run is synthetic, but the name it restores is the owner's; keep the length only.
        row["nameLength"] = len(step["text"])
    return row


def download_row(run, entry, data):
    if not PURPOSE.fullmatch(entry["purpose"]):
        raise ValueError("unexpected download purpose")
    payload_start, payload_length = struct.unpack_from("<I", data, 0x98)[0], struct.unpack_from("<I", data, 0xA0)[0]
    return {"run": run, "download": small_int(entry["id"]), "purpose": entry["purpose"], "bytes": len(data),
            "objectFormat": "0x%04X" % small_int(entry["object_format"]),
            "objectSize": small_int(entry["object_size"], 0xFFFFFFFF),
            "magic": data[:16] == MAGIC, "version": data[0x10:0x14].decode("ascii"),
            "model": data[0x14:0x34].rstrip(b"\x00").decode("ascii"),
            "payloadStart": "0x%X" % payload_start, "payloadLength": "0x%X" % payload_length,
            "checksumHigh16": struct.unpack_from("<H", data, CHECKSUM + 2)[0]}


def checksum_low(data):
    return struct.unpack_from("<H", data, CHECKSUM)[0]


def change_row(before, after, data_before, data_after, step_index):
    if len(data_before) != len(data_after):
        raise ValueError("downloads differ in size")
    settings, names, other = [], collections.Counter(), []
    delta_other = delta_covered = 0
    for offset, (old, new) in enumerate(zip(data_before, data_after)):
        if old == new:
            continue
        kind, bank = region(offset)
        if kind == "checksum":
            continue
        delta_other += new - old
        if not any(offset in span for span in UNCOVERED_SPANS):
            delta_covered += new - old
        if kind == "setting":
            settings.append({"bank": bank, "relative": relative(offset, bank), "offset": "0x%X" % offset,
                             "old": old, "new": new})
        elif kind == "name":
            names[bank] += 1
        else:
            other.append("0x%X" % offset)
    low_delta = (checksum_low(data_after) - checksum_low(data_before)) % 0x10000
    return {"from": before, "to": after, "step": step_index,
            "bankSettingBytes": settings,
            "nameBytesChanged": {str(bank): count for bank, count in sorted(names.items())},
            "otherOffsets": other,
            "checksum": {"lowDelta": low_delta, "sumOfOtherChanges": delta_other % 0x10000,
                         "incrementalRuleHolds": low_delta == delta_other % 0x10000,
                         "sumOutsideUncoveredSpans": delta_covered % 0x10000,
                         "holdsOutsideUncoveredSpans": low_delta == delta_covered % 0x10000}}


def whole_file_constant(data, leave_out_uncovered):
    total = 0
    for offset in range(PAYLOAD_START, len(data)):
        if offset in CHECKSUM_SPAN or (leave_out_uncovered and any(offset in span for span in UNCOVERED_SPANS)):
            continue
        total += data[offset]
    return (checksum_low(data) - total) % 0x10000


def build_package(archive_directory, inventory_bytes, spec, exporter_path):
    inventory = json.loads(inventory_bytes)
    if inventory["revision"] != spec["sourceRevision"] or inventory["directory"] != spec["sourceDirectory"]:
        raise ValueError("inventory does not describe the reviewed archive")
    archive = VerifiedArchive(archive_directory, inventory)
    runs, steps, downloads, changes = [], [], [], []
    constants_by_run, constants_all, constants_uncovered = {}, set(), set()
    previous = None
    for run, lens in spec["runs"]:
        if not RUN_NAME.fullmatch(run):
            raise ValueError("unexpected run name")
        log = archive.json("runs/%s/steps.json" % run)
        meta = log["meta"]
        if meta["model"] != "X-T50" or meta["firmware"] != "1.32":
            raise ValueError("unexpected camera metadata")
        mapped = run.startswith("map-")
        runs.append({"run": run, "kind": "map" if mapped else "survey",
                     "sweep": meta.get("sweep"), "bank": meta.get("bank"), "checkBank": meta.get("check_bank"),
                     "autoUpdateReported": meta.get("auto_update"), "plan": plan(meta.get("plan")),
                     "completed": meta.get("completed"), "downloads": len(log["files"]),
                     "lensReportedByOperator": lens})
        if mapped and (not LOCAL_TIME.fullmatch(meta["started"])
                       or meta["started"][:10].replace("-", "") != run.split("-")[-2]):
            raise ValueError("unexpected start time")
        files = {}
        for entry in log["files"]:
            data = archive.bytes("runs/%s/raw/%04d.bin" % (run, entry["id"]))
            if len(data) != FILE_SIZE or data[:16] != MAGIC:
                raise ValueError("not an X-T50 settings file of the reviewed size")
            files[entry["id"]] = data
            downloads.append(download_row(run, entry, data))
            constants_all.add(whole_file_constant(data, False))
            constants_uncovered.add(whole_file_constant(data, True))
            constants_by_run.setdefault(run, set()).add(whole_file_constant(data, False))
        step_for = {step["file"]: step["idx"] for step in log["steps"] if step.get("file") is not None}
        if mapped:
            steps.extend(step_row(run, step) for step in log["steps"])
        ids = sorted(files)
        if previous is not None:
            changes.append(change_row(previous[0], {"run": run, "download": ids[0]}, previous[1], files[ids[0]], None))
        for before, after in zip(ids, ids[1:]):
            changes.append(change_row({"run": run, "download": before}, {"run": run, "download": after},
                                      files[before], files[after], step_for.get(after)))
        previous = ({"run": run, "download": ids[-1]}, files[ids[-1]])
    checksum = {"offset": "0x%X" % CHECKSUM, "constantPublished": False,
                "distinctWholeFileConstantsPerRun": {run: len(values) for run, values in constants_by_run.items()},
                "distinctWholeFileConstantsAllRuns": len(constants_all),
                "uncoveredSpansTested": ["0x%X-0x%X" % (span.start, span.stop - 1) for span in UNCOVERED_SPANS],
                "distinctWholeFileConstantsAllRunsOutsideUncoveredSpans": len(constants_uncovered)}
    within = [row for row in changes if row["from"]["run"] == row["to"]["run"]]
    outputs = {
        "runs.json": json_bytes({"format": "fuji-settings-mapper-runs-v1", "runs": runs}),
        "steps.jsonl": jsonl_bytes(steps),
        "downloads.jsonl": jsonl_bytes(downloads),
        "changes.jsonl": jsonl_bytes(changes),
        "checksum.json": json_bytes(checksum),
    }
    manifest = {
        "format": "fuji-settings-mapper-sanitized-package-v1", "evidenceId": spec["evidenceId"],
        "evidenceKind": "measured_original_sanitized_derivative",
        "source": {"access": "private archive", "archiveDirectory": spec["sourceDirectory"],
                   "revision": spec["sourceRevision"], "inventory": "../" + spec["inventory"],
                   "inventorySha256": sha256(inventory_bytes), "filesRead": len(archive.read)},
        "camera": {"model": "X-T50", "firmware": "1.32", "provenance": "original_report",
                   "usbMode": "USB RAW CONV./BACKUP RESTORE, required by the tool; not recorded per run"},
        "conditions": {"autoUpdateCustomSetting": "operator-reported per run; see runs.json",
                       "lens": "operator-reported per run, not in the originals; see runs.json",
                       "iso": None, "imageFormat": None, "shootingBank": None},
        "time": {"runOrder": "start order within the day, from the archive's directory names",
                 "startTimes": "left out", "perDownloadTimestamps": "absent"},
        "coverage": {"runs": len(runs), "downloads": len(downloads), "steps": len(steps),
                     "transitionsWithinRuns": len(within), "transitionsBetweenRuns": len(changes) - len(within),
                     "withinRunTransitionsWithChanges": sum(row["checksum"]["lowDelta"] != 0 or bool(row["bankSettingBytes"]) or bool(row["otherOffsets"]) or bool(row["nameBytesChanged"]) for row in within),
                     "transcriptsRead": 0},
        "interpretation": {
            "offsets": "absolute file offsets; relative ones are from the bank record's start, 0xF800 + (bank - 1) * 0x400",
            "bankSettingBytes": "byte values only for offsets from 0x80 before C6's and C7's records up to their names",
            "nameBytesChanged": "a count per bank; name bytes are never copied",
            "otherOffsets": "offsets outside those regions and the checksum, without values",
            "checksum": "the low u16 at 0x108; lowDelta and sums are mod 65536; the whole-file constant is withheld",
            "between-run transitions": "step is null: the tool wrote nothing between the runs",
            "originalUnsigned": "the bank's value before the sweep, from the step log",
            "nameLength": "length of the name the step wrote or compared; the text is omitted"},
        "transform": {"generator": "export.py", "generatorSha256": sha256(Path(exporter_path).read_bytes()),
                      "sharedGenerator": "../settings_mapper_package.py",
                      "sharedGeneratorSha256": sha256(Path(__file__).read_bytes()),
                      "originalUnchanged": True, "losslessBackup": False,
                      "omissions": ["settings files", "serial number and header identity strings beyond model and version",
                                    "names and every name byte", "byte values outside the allowlisted bank regions",
                                    "the checksum's whole-file constant and absolute values", "transcripts",
                                    "bank backups", "analysis-private.json", "profile.json and expectation-check.json, which the derived files supersede"],
                      "generatedFacts": "No times, conditions or observations are invented; lens and AUTO UPDATE are labeled as the operator's account."},
        "artifacts": {name: {"sha256": sha256(value), "bytes": len(value)} for name, value in outputs.items()},
    }
    outputs["manifest.json"] = json_bytes(manifest)
    return outputs


def package_main(spec, exporter_path, argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="the private archive directory, outside the repository")
    parser.add_argument("--output-dir", type=Path, default=Path(exporter_path).resolve().parent)
    parser.add_argument("--check", action="store_true", help="compare deterministic artifacts without writing")
    args = parser.parse_args(argv)
    module_path = Path(__file__).resolve()
    repository = next((parent for parent in module_path.parents if (parent / ".git").exists()), module_path.parents[1])
    if args.archive.resolve().is_relative_to(repository):
        parser.error("keep the archive outside the repository")
    try:
        inventory_bytes = (module_path.parent / spec["inventory"]).read_bytes()
        outputs = build_package(args.archive, inventory_bytes, spec, exporter_path)
        if args.check:
            for name, expected in outputs.items():
                if (args.output_dir / name).read_bytes() != expected:
                    raise ValueError("generated artifact differs: " + name)
            print("Verified every file read against the inventory and all %d deterministic artifacts." % len(outputs))
        else:
            args.output_dir.mkdir(parents=True, exist_ok=True)
            for name, value in outputs.items():
                (args.output_dir / name).write_bytes(value)
            print("Wrote %d sanitized artifacts; originals unchanged." % len(outputs))
    except (OSError, ValueError, KeyError) as error:
        parser.error(str(error))
    return 0
