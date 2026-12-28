#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Companion export of one hash-pinned settings-file profile.

A client such as Fuji Cookbook maps a body's settings file on the phone, keeps the files there, and
shares only the profile: offsets, stored codes, the layout and the checksum rule, in the shape
tools/settings-profile.schema.json closes. A run folder the desktop mapper collected holds no profile;
tools/settings_mapper.py analyze rebuilds one from it, and names the program that collected the run.
This module reads one profile of either kind from the private archive after matching the inventory's
SHA-256 and refuses it unless it passes the schema, says its camera was real, carries no operator
note, and holds only strings of the forms reviewed below. It writes the profile, with the time it was
written cut to its date, and a manifest that names the evidence tag the package supports. It never
reads a settings file and never runs camera operations.
"""

import argparse
import collections
import datetime
import json
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from settings_mapper_package import VerifiedArchive, json_bytes, sha256  # noqa: E402

SCHEMA = Path(__file__).resolve().parents[1] / "tools" / "settings-profile.schema.json"
# The clients whose profile strings are reviewed here, and the USB stacks each records for a real body.
CLIENTS = {"Fuji Cookbook": {"ImageCaptureCore"}}
# The profile settings_mapper.py analyze rebuilds from a run another program collected, and the USB stacks
# each such program records for a real body. Its profile of a run of its own names no stack and isn't taken.
ANALYZER = "settings_mapper.py"
COLLECTORS = {"desktop-mapper": {"IOKit", "WPD"}}
OBSERVERS = {"maintainers": "measured_client_profile", "owner": "owner_report_client_profile"}
EVIDENCE_ID = re.compile(r"[a-z0-9]+(-[a-z0-9]+)+\Z")
REVISION = re.compile(r"[0-9a-f]{40}\Z")
# The most bytes a field's stored value may have. A longer string could hold anything, including part
# of a name, so it stops the export.
MOST_STORED_BYTES = 8

HEX = r"0x[0-9A-F]+"
RELATIVE = r"[+-]0x[0-9A-F]+"
STORED = r"(?:[0-9a-f]{2}){1,%d}" % MOST_STORED_BYTES
CODE = r"0x[0-9A-F]{4}"
UNSIGNED = r"[0-9]+(?:\.[0-9]+)?(?:e[+-][0-9]+)?"
NUMBER = "-?" + UNSIGNED
BANK = r"C[1-9]"
# The client's display text for a camera setting's value, such as "ACROS + Ye Filter" or "Auto (White Priority)".
LABEL = r"[A-Za-z0-9][A-Za-z0-9 .+/()'-]{0,39}"
ISO_LABEL = r"(?:[LH] )?[0-9]{2,6}|AUTO[1-9]"
MAP_METHOD = (BANK + r" written over USB \(0xD18C-0xD1A4\); settings file read with GetObjectInfo/GetObject\(0\) "
              r"after each accepted write; bank restored after each sweep")
SURVEY_METHOD = r"settings file read over USB with GetObjectInfo/GetObject\(0\), [0-9]+ times; nothing written"
HAND_METHOD = r"; ISO set by hand on the camera and saved into " + BANK + ", settings file read after each value"
STOPPED = ["stopped by the tester", "the connection ended", "a write to %s went unanswered" % CODE,
           "a read of %s went unanswered" % CODE, BANK + " couldn't be selected",
           CODE + " couldn't be read before the run", r"the camera refused a download \(%s\)" % CODE,
           "a download came back incomplete", "a download went unanswered", "a download was [0-9]+ bytes, not [0-9]+",
           r"putting %s back was refused \(%s\)" % (CODE, CODE), CODE + " didn't read as before after a restore",
           "the recovery copy couldn't be updated", CODE + " didn't read as it did before the run"]
UNKNOWNS = [re.escape("Restart persistence: the run doesn't power-cycle the camera."),
            re.escape("Edited-file acceptance: the mapper never uploads a settings file, so whether the camera "
                      "accepts an edited file (over USB or Bluetooth) is untested here."),
            r"Volatile bytes were learned from [0-9]+ unchanged-state download pairs and may be incomplete\.",
            re.escape("Values outside the swept sets are unmapped."),
            re.escape("Values set by hand are labelled as the tester reported them; nothing checks that the camera "
                      "showed that value."),
            re.escape("Full checksum formula: no constant fits with the exclusions tested; the incremental rule "
                      "still holds for the changes made here.")]
PLACE = {"offset": HEX, "relative": RELATIVE, "c1_offset": HEX, "relative_to_name": RELATIVE}
# A toning test's result: Test A's probe may also not have been written, and Test C may not have run.
PROBE = ["mapped", "accepted, no change in the file", "not read back", "refused"]
# Why a run doesn't write the live film simulation, 0xD001.
LIVE_NOT_WRITTEN = ["AUTO UPDATE CUSTOM SETTING isn't reported off",
                    "the run has no code for this camera, so a restore couldn't tell it is the same camera",
                    "it didn't read as a value before the map, so there is nothing to put back"]
TEST_C_NOT_RUN = ["Test A's probe was taken", "the sweep was skipped before Test A's probe", *LIVE_NOT_WRITTEN,
                  "the live film simulation already read as ACROS, so the test would repeat Test A",
                  "the live film simulation no longer read as it did before the map",
                  "the camera didn't take the live film simulation the test sets"]
INCONCLUSIVE = ["the camera took the probe and the settings file showed no change with it", *TEST_C_NOT_RUN]
# A response code as a client names it in a sentence: with its PTP name, a "?" or nothing after it.
RESPONSE = r"%s(?: [A-Za-z ]{1,40}| \?)?" % HEX
PROBE_DETAIL = "|".join(["mapped", "accepted, no change in the file", "not read back", r"refused \(%s\)" % RESPONSE])
# Why a toning sweep wasn't made: each test's answer.
TONING_NOT_SWEPT = "Test A: (?:%s); (?:Test C: (?:%s)|Test C not run: (?:%s))" % (
    PROBE_DETAIL, PROBE_DETAIL, "|".join(map(re.escape, TEST_C_NOT_RUN)))
FINDINGS = ["an explicit 0xD001 override was unnecessary under these conditions",
            "evidence supporting the override, pending repeatability", "the cause remains unresolved",
            *("inconclusive: " + reason for reason in INCONCLUSIVE)]


def place_forms(prefix):
    return {prefix + "." + key: form for key, form in PLACE.items()}


# Every string a reviewed client writes, by its path in the profile: "*" stands for an object's keys and
# "[]" for a list's items. A string at any other path, or of any other form, stops the export.
# The residue's note names the download it was measured to: the run's last, or the last before values
# set by hand that weren't checked back.
RESIDUE_NOTES = (
    "bytes that differ between the first and last download, outside the volatile bytes and the checksum; a "
    "non-empty list means something the bank restore can't reach changed",
    "bytes that differ between the first download and the last final download before the values set by hand, "
    "outside the volatile bytes and the checksum; the values set by hand weren't checked back",
)
FORMS = {
    "$.tool": "|".join(map(re.escape, CLIENTS)),
    "$.tool_version": r"[0-9]+(?:\.[0-9]+){1,2} \([0-9]+\)",
    "$.transport": "|".join(re.escape(t) for transports in CLIENTS.values() for t in transports),
    "$.generated": r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z",
    "$.camera.model": r"[A-Z0-9][A-Za-z0-9 -]{1,31}",
    "$.camera.firmware": r"[0-9]+\.[0-9]+",
    "$.method": "(?:%s|%s)(?:%s)?" % (MAP_METHOD, SURVEY_METHOD, HAND_METHOD),
    "$.run.sweep": "quick|standard|full",
    "$.run.session_mode": "session|reconnect|same",
    "$.run.auto_update": "on|off|unknown",
    "$.run.stopped_reason": "|".join(STOPPED),
    "$.file.version": r"[0-9A-Za-z.]{1,8}",
    "$.file.model_field": r"[A-Za-z0-9][A-Za-z0-9 -]{0,31}",
    "$.file.payload_start": HEX,
    "$.file.payload_length": HEX,
    "$.volatile.ranges[][]": HEX,
    "$.changes_with_any_setting[][]": HEX,
    "$.checksum.status": "found|ambiguous|not found|not determined|given|given, but it doesn't fit this run's changes",
    "$.checksum.reason": "no write changed the file|no transitions|no u16 tracks the byte-sum of the other changes",
    "$.checksum.offset": HEX,
    "$.checksum.offsets[]": HEX,
    "$.checksum.fit": "learned volatile bytes excluded|learned volatile bytes counted|suspected volatile bytes excluded",
    "$.checksum.rule": re.escape("low u16 changes by the sum of (new - old) over every other changed byte, mod 65536"),
    "$.checksum.suspected_volatile[][]": HEX,
    "$.checksum.full_sum_constant.note": re.escape("the constant's value is left out of the profile"),
    "$.layout.name_offset": HEX,
    "$.layout.name_probes[].found_at": HEX,
    "$.layout.name_probes[].next_byte": HEX,
    "$.layout.name_probes[].note": re.escape("not found as ASCII; UTF-16 or truncated?"),
    "$.layout.name_encoding": "ASCII, NUL after the text|ASCII",
    "$.layout.last_blocks_layout.assumption": "banks are the last [0-9]+ 0x400-aligned blocks of the file",
    "$.layout.record_start_target": HEX,
    "$.layout.record_start_c1": HEX,
    "$.layout.name_relative": RELATIVE,
    "$.layout.stride_measured": "%s|%s" % (HEX, NUMBER),
    "$.fields.*.code": HEX,
    "$.fields.*.status": "mapped|skipped|no change found in the file|no accepted write",
    "$.fields.*.reason": "|".join(["precondition refused", r"value unreadable: %s [A-Za-z ]{1,40}|value unreadable: %s \?"
                                   % (HEX, HEX),
                                   r"held value refused: %s [A-Za-z ]{1,40}|held value refused: %s \?" % (HEX, HEX),
                                   "the bank's grain is Off with a remembered size, which can't be restored exactly on "
                                   "this body; set the bank's grain to any On value in the camera menu to map grain",
                                   TONING_NOT_SWEPT,
                                   re.escape("the camera didn't keep the live film simulation the test sets")]),
    "$.fields.*.preconditions.*": HEX,
    "$.fields.*.refused[].wire": HEX,
    "$.fields.*.refused[].rc": HEX,
    "$.fields.*.not_matched_on_read_back[].wire": HEX,
    "$.fields.*.not_matched_on_read_back[].read": HEX,
    "$.fields.*.not_matched_on_read_back[].outcome": "semantic-only|mismatched|unavailable",
    **place_forms("$.fields.*"),
    **place_forms("$.fields.*.changed_with_field[]"),
    **place_forms("$.fields.*.also_changed[]"),
    "$.fields.*.values[].wire": HEX,
    "$.fields.*.values[].label": LABEL,
    "$.fields.*.values[].stored": STORED,
    "$.fields.*.values[].copies[]": STORED,
    "$.fields.*.values[].read_back": HEX,
    "$.fields.*.same_wire_different_bytes.*[]": STORED,
    "$.fields.*.transform": r"no single linear rule; see values|raw(?: \(signed byte\))? = %s \* value [+-]%s"
                            % (NUMBER, UNSIGNED),
    "$.wb_shift_entries.*.mode": "%s|%s" % (LABEL, HEX),
    **place_forms("$.wb_shift_entries.*.red"),
    **place_forms("$.wb_shift_entries.*.blue"),
    "$.wb_shift_entries.*.red.rc": HEX,
    "$.wb_shift_entries.*.blue.rc": HEX,
    "$.by_hand.*.status": "mapped|no change found in the file",
    **place_forms("$.by_hand.*"),
    **place_forms("$.by_hand.*.changed_with_field[]"),
    **place_forms("$.by_hand.*.also_changed[]"),
    "$.by_hand.*.values[].label": ISO_LABEL,
    "$.by_hand.*.values[].stored": STORED,
    "$.by_hand.*.values[].copies[]": STORED,
    "$.by_hand.*.not_offered[]": ISO_LABEL,
    "$.toning_tests[].property": CODE,
    "$.toning_tests[].key": "mono_wc|mono_mg",
    "$.toning_tests[].A": "|".join(map(re.escape, PROBE + ["no probe"])),
    "$.toning_tests[].B": "part of every test|skipped",
    "$.toning_tests[].B_reason": "|".join(map(re.escape, [
        "this tool opens a new session before every download",
        "the driver owns the session, so this tool can't open a new one"])),
    "$.toning_tests[].C": "|".join(map(re.escape, PROBE + ["not run"])),
    "$.toning_tests[].C_reason": "|".join(map(re.escape, TEST_C_NOT_RUN)),
    "$.toning_tests[].finding": "|".join(map(re.escape, FINDINGS)),
    "$.live_film_simulation.state": "untouched|put back|not put back|unknown",
    "$.live_film_simulation.not_written_because": "|".join(map(re.escape, LIVE_NOT_WRITTEN)),
    **place_forms("$.residue.changed_offsets[]"),
    "$.residue.note": "|".join(map(re.escape, RESIDUE_NOTES)),
    "$.unknowns[]": "|".join(UNKNOWNS),
}
# What differs in a profile analyze rebuilt: the tool's own version and sentences, the collecting program,
# and a time written as local time without an offset, or already cut to its date.
ANALYZER_FORMS = {
    **FORMS,
    "$.tool": re.escape(ANALYZER),
    "$.tool_version": r"[0-9]+\.[0-9]+",
    "$.collected_by.tool": "|".join(map(re.escape, COLLECTORS)),
    "$.collected_by.tool_version": r"[0-9]+\.[0-9]+\.[0-9]+",
    "$.transport": "|".join(sorted(re.escape(t) for transports in COLLECTORS.values() for t in transports)),
    "$.generated": r"[0-9]{4}-[0-9]{2}-[0-9]{2}(?:T[0-9]{2}:[0-9]{2}:[0-9]{2})?",
    # analyze names image sizes and grain as "L 3:2" and "Weak, Small".
    "$.fields.*.values[].label": r"[A-Za-z0-9][A-Za-z0-9 .+/()',:-]{0,39}",
    "$.method": "bank " + BANK + r" written over USB \(0xD18C-0xD1A4\); settings file read with GetObjectInfo/GetObject\(0\) "
                       r"after each accepted write; bank restored after each sweep",
    "$.checksum.full_sum_constant.note": re.escape("the constant's value is kept in analysis-private.json"),
    "$.unknowns[]": "|".join([
        re.escape("Restart persistence: the run doesn't power-cycle the camera."),
        re.escape("Edited-file acceptance: this tool never uploads a settings file, so whether the camera accepts "
                  "an edited file (over USB or Bluetooth) is untested here."),
        r"Volatile bytes were learned from [0-9]+ unchanged-state download pairs and may be incomplete\.",
        re.escape("Values outside the swept sets are unmapped."),
        re.escape("Full checksum formula: no constant fits with the exclusions tested; the incremental rule "
                  "still holds for the changes made here.")]),
}


def compile_forms(forms):
    return {path: re.compile("(?:%s)\\Z" % form) for path, form in forms.items()}


COMPILED = compile_forms(FORMS)
COMPILED_BY_TOOL = {ANALYZER: compile_forms(ANALYZER_FORMS)}
# Objects whose keys the schema constrains, and whose paths name every key alike.
KEYED_OBJECTS = frozenset({"$.fields", "$.wb_shift_entries", "$.by_hand", "$.fields.*.preconditions",
                           "$.fields.*.same_wire_different_bytes"})


def strings(value, path="$"):
    """Every string in a profile with its path, keys of KEYED_OBJECTS written as "*"."""
    if isinstance(value, dict):
        for key, item in value.items():
            yield from strings(item, path + "." + ("*" if path in KEYED_OBJECTS else key))
    elif isinstance(value, list):
        for item in value:
            yield from strings(item, path + "[]")
    elif isinstance(value, str):
        yield path, value


def unreviewed_strings(profile):
    """The paths whose string isn't of a reviewed form, each once and without the string itself."""
    forms = COMPILED_BY_TOOL.get(profile.get("tool"), COMPILED)
    return sorted({path for path, text in strings(profile) if path not in forms or not forms[path].match(text)})


def schema_errors(profile):
    try:
        import jsonschema
    except ImportError:
        raise ValueError("the schema check needs jsonschema: pip install -r requirements-test.txt")
    validator = jsonschema.Draft202012Validator(json.loads(SCHEMA.read_bytes()),
                                                format_checker=jsonschema.FormatChecker())
    return ["/".join(str(p) for p in error.absolute_path) or "(top level)" for error in validator.iter_errors(profile)]


def review(profile):
    """Refuse a profile the record can't publish as it stands; return nothing when it can."""
    errors = schema_errors(profile)
    if errors:
        raise ValueError("the profile fails the schema at " + ", ".join(sorted(set(errors))))
    collector = profile.get("collected_by")
    if profile.get("tool") == ANALYZER:
        if collector is None:
            raise ValueError("no strings are reviewed for this client")
        if collector["tool"] not in COLLECTORS:
            raise ValueError("no strings are reviewed for the program that collected the run")
        if profile.get("transport") is not None and profile["transport"] not in COLLECTORS[collector["tool"]]:
            raise ValueError("strings of no reviewed form at $.transport")
    elif profile.get("tool") not in CLIENTS:
        raise ValueError("no strings are reviewed for this client")
    elif collector is not None:
        raise ValueError("a client's own profile names no other program as the run's collector")
    if "simulated" not in profile or "transport" not in profile:
        raise ValueError("the profile doesn't say whether its camera was simulated, or how it was reached")
    if profile["simulated"] is not False:
        raise ValueError("the profile's camera was simulated, so it describes no body")
    if profile["camera"]["model"] is None or profile["camera"]["firmware"] is None:
        raise ValueError("the profile names no model or firmware")
    if profile["run"].get("note") is not None:
        raise ValueError("the profile carries an operator note, which nothing here reviews")
    unreviewed = unreviewed_strings(profile)
    if unreviewed:
        raise ValueError("strings of no reviewed form at " + ", ".join(unreviewed))


def evidence_tag(profile, spec):
    """The tag a claim resting on this package carries. A Measured tag gives the date in the maintainers' time zone,
    as the record's other tags do; the client recorded UTC, so the spec gives it, within a day of the UTC date."""
    camera = "%s fw %s" % (profile["camera"]["model"], profile["camera"]["firmware"])
    if spec["observer"] == "owner":
        return "Owner report: %s, %s settings map" % (camera, (profile.get("collected_by") or profile)["tool"])
    observed = datetime.date.fromisoformat(spec["observedLocalDate"])
    if abs(observed - datetime.date.fromisoformat(profile["generated"][:10])) > datetime.timedelta(days=1):
        raise ValueError("the local date is more than a day from the profile's UTC date")
    return "Measured: %s, %s" % (camera, observed.isoformat())


def coverage(profile):
    run = profile["run"]
    return {"bank": run["bank"], "bankCount": run["bank_count"], "sweep": run["sweep"], "downloads": run["downloads"],
            "completed": run["completed"], "checksum": profile["checksum"]["status"],
            "fieldsByStatus": dict(sorted(collections.Counter(f["status"] for f in profile["fields"].values()).items())),
            "byHand": {key: {"status": field["status"], "values": len(field.get("values", [])),
                             "notOffered": len(field.get("not_offered", []))}
                       for key, field in sorted((profile.get("by_hand") or {}).items())}}


def build_package(archive_directory, inventory_bytes, spec, exporter_path):
    if not EVIDENCE_ID.fullmatch(spec["evidenceId"]) or not REVISION.fullmatch(spec["sourceRevision"]):
        raise ValueError("unexpected evidence identifier or archive revision")
    if spec["observer"] not in OBSERVERS:
        raise ValueError("the observer is the maintainers or the camera's owner")
    if spec["observer"] == "owner" and spec.get("ownerAgreedToPublication") is not True:
        raise ValueError("an owner's profile is published only after the owner agrees")
    inventory = json.loads(inventory_bytes)
    if inventory["revision"] != spec["sourceRevision"] or inventory["directory"] != spec["sourceDirectory"]:
        raise ValueError("inventory does not describe the reviewed archive")
    archive = VerifiedArchive(archive_directory, inventory)
    original = archive.bytes(spec["profile"])
    profile = json.loads(original)
    review(profile)
    published = {**profile, "generated": profile["generated"][:10]}
    collector = profile.get("collected_by")
    outputs = {"profile.json": (json.dumps(published, ensure_ascii=True, indent=1, sort_keys=True) + "\n").encode()}
    shared = Path(__file__).resolve()
    manifest = {
        "format": "fuji-settings-profile-package-v1", "evidenceId": spec["evidenceId"],
        "evidenceKind": OBSERVERS[spec["observer"]], "evidenceTag": evidence_tag(profile, spec),
        "source": {"access": "private archive", "archiveDirectory": spec["sourceDirectory"],
                   "revision": spec["sourceRevision"], "inventory": "../" + spec["inventory"],
                   "inventorySha256": sha256(inventory_bytes), "profileSha256": sha256(original),
                   "filesRead": len(archive.read),
                   **({"note": spec["sourceNote"]} if spec.get("sourceNote") else {})},
        "camera": {"model": profile["camera"]["model"], "firmware": profile["camera"]["firmware"],
                   "provenance": "the collecting program's record of GetDeviceInfo" if collector
                                 else "the client's record of GetDeviceInfo"},
        "client": {"tool": profile["tool"], "version": profile["tool_version"], "transport": profile["transport"],
                   **({"collectedBy": {"tool": collector["tool"], "version": collector["tool_version"]}}
                      if collector else {})},
        "time": {"profileGeneratedDate": published["generated"],
                 "timezone": "the analysis's local date, not the run's; the profile records no time of the run"
                             if collector else "UTC, as the client recorded it",
                 "timeOfDay": "left out",
                 **({"runDate": spec["runDate"]} if spec.get("runDate") else {})},
        "conditions": {"autoUpdateCustomSetting": profile["run"]["auto_update"],
                       "autoUpdateProvenance": "the tester's answer, as the client recorded it",
                       "lens": None, "usbMode": None, "shootingBank": None},
        "coverage": coverage(profile),
        "interpretation": {
            "profile.json": ("the profile tools/settings_mapper.py analyze rebuilt from the run folder the "
                             "collecting program saved, keys sorted and generated cut to its date; its schema is "
                             "../../tools/settings-profile.schema.json" if collector else
                             "the profile as the client wrote it, keys sorted and generated cut to its date; its "
                             "schema is ../../tools/settings-profile.schema.json"),
            "by_hand": "labels are the values the tester said they set; nothing checked what the camera showed",
            "comparison": "tools/settings_mapper.py --expect FILE compare profile.json compares it with a published "
                          "layout"},
        "transform": {"generator": "export.py", "generatorSha256": sha256(Path(exporter_path).read_bytes()),
                      "sharedGenerator": "../" + shared.name, "sharedGeneratorSha256": sha256(shared.read_bytes()),
                      "sharedModules": {"../settings_mapper_package.py":
                                        sha256((shared.parent / "settings_mapper_package.py").read_bytes())},
                      "originalUnchanged": True, "reserialized": True,
                      "neverInTheProfile": ["settings files", "the serial number", "bank names",
                                            "the bank's values before the run", "the tester's notes",
                                            "the checksum's whole-file constant"],
                      "generatedFacts": "No times, conditions or observations are invented; AUTO UPDATE is labeled "
                                        "as the tester's answer."},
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
            print("Verified the profile against the inventory and all %d deterministic artifacts." % len(outputs))
        else:
            args.output_dir.mkdir(parents=True, exist_ok=True)
            for name, value in outputs.items():
                (args.output_dir / name).write_bytes(value)
            print("Wrote %d artifacts; the original is unchanged." % len(outputs))
    except (OSError, ValueError, KeyError) as error:
        parser.error(str(error))
    return 0
