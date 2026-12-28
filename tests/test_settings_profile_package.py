# SPDX-License-Identifier: MIT
"""Checks for the settings-profile packager, against Fuji Cookbook's Demo Camera profiles and the published
X-E5 packages; no camera and no original."""

import contextlib
import copy
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import re
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
EVIDENCE = ROOT / "evidence"
FIXTURES = ROOT / "fixtures" / "settings-profile"


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


PACKAGER = load("settings_profile_package", EVIDENCE / "settings_profile_package.py")
REVISION = "0" * 40
DIRECTORY = "hardware-runs/settings-map-x-t99"


def demo(name):
    return json.loads((FIXTURES / ("fuji-cookbook-demo-%s.json" % name)).read_text())


def as_if_real(profile):
    """The Demo Camera's profile with the fields a real body's would have; the Demo Camera's header names it."""
    profile = copy.deepcopy(profile)
    profile.update(simulated=False, transport="ImageCaptureCore")
    profile["camera"] = {"model": "X-T99", "firmware": "1.00"}
    profile["file"]["model_field"] = "X-T99"
    return profile


class Archive:
    """A private archive in a temporary directory, with an inventory pinning one profile's hash."""

    def __init__(self, profile, raw=None):
        self.directory = Path(tempfile.mkdtemp())
        data = raw if raw is not None else json.dumps(profile, indent=2).encode()
        (self.directory / "settings-map.json").write_bytes(data)
        self.inventory = json.dumps({"revision": REVISION, "directory": DIRECTORY, "artifacts": [
            {"path": "settings-map.json", "sha256": hashlib.sha256(data).hexdigest()}]}).encode()


def spec(**over):
    return {"evidenceId": "x-t99-20261209-settings-map", "sourceRevision": REVISION, "sourceDirectory": DIRECTORY,
            "inventory": "x-t99-20261209-settings-map-sources.json", "profile": "settings-map.json",
            "observer": "maintainers", "observedLocalDate": "2026-12-08", **over}


def build(profile, **over):
    archive = Archive(profile)
    return PACKAGER.build_package(archive.directory, archive.inventory, spec(**over), __file__)


class Fixtures(unittest.TestCase):
    def test_the_demo_profiles_pass_the_schema_and_say_they_were_simulated(self):
        for name in ("map", "survey"):
            profile = demo(name)
            self.assertEqual(PACKAGER.schema_errors(profile), [], name)
            self.assertIs(profile["simulated"], True, name)
            self.assertIn("by_hand", profile, name)

    def test_every_string_the_client_wrote_is_of_a_reviewed_form(self):
        for name in ("map", "survey"):
            self.assertEqual(PACKAGER.unreviewed_strings(as_if_real(demo(name))), [], name)

    def test_a_residue_measured_before_values_set_by_hand_is_of_a_reviewed_form(self):
        profile = as_if_real(demo("map"))
        profile["residue"]["note"] = PACKAGER.RESIDUE_NOTES[1]
        self.assertEqual(PACKAGER.unreviewed_strings(profile), [])
        profile["residue"]["note"] = PACKAGER.RESIDUE_NOTES[1] + " and more"
        self.assertEqual(PACKAGER.unreviewed_strings(profile), ["$.residue.note"])

    def test_a_sweep_left_alone_for_a_refused_held_value_is_of_a_reviewed_form(self):
        reason = PACKAGER.COMPILED["$.fields.*.reason"]
        self.assertIsNotNone(reason.match("held value refused: 0x201C Invalid DeviceProp Value"))
        self.assertIsNotNone(reason.match("held value refused: 0x201C ?"))
        self.assertIsNone(reason.match("held value refused: 0x201C Invalid DeviceProp Value, at ISO 200"))

    def test_a_toning_test_and_where_the_live_film_simulation_was_left_are_of_reviewed_forms(self):
        profile = as_if_real(demo("map"))
        profile["toning_tests"] = [
            {"property": "0xD193", "key": "mono_wc", "A": "refused", "B": "skipped",
             "B_reason": "the driver owns the session, so this tool can't open a new one", "C": "mapped",
             "C_reason": None, "finding": "evidence supporting the override, pending repeatability"},
            {"property": "0xD194", "key": "mono_mg", "A": "refused", "B": "part of every test",
             "B_reason": "this tool opens a new session before every download", "C": "not run",
             "C_reason": "AUTO UPDATE CUSTOM SETTING isn't reported off",
             "finding": "inconclusive: AUTO UPDATE CUSTOM SETTING isn't reported off"}]
        profile["live_film_simulation"] = {"state": "put back", "not_written_because": None}
        self.assertEqual(PACKAGER.schema_errors(profile), [])
        self.assertEqual(PACKAGER.unreviewed_strings(profile), [])
        profile["toning_tests"][0]["finding"] = "the X-T99 needs the override"
        profile["toning_tests"][1]["C_reason"] = "the tester was in Kyoto"
        profile["live_film_simulation"]["not_written_because"] = "it read 12"
        self.assertEqual(PACKAGER.unreviewed_strings(profile),
                         ["$.live_film_simulation.not_written_because", "$.toning_tests[].C_reason",
                          "$.toning_tests[].finding"])

    def test_a_toning_sweep_neither_test_went_on_to_is_of_a_reviewed_form(self):
        reason = PACKAGER.COMPILED["$.fields.*.reason"]
        for text in ("Test A: refused (0x201C Invalid DeviceProp Value); Test C: refused (0x201C)",
                     "Test A: refused (0x201C ?); Test C: not read back",
                     "Test A: not read back; Test C not run: AUTO UPDATE CUSTOM SETTING isn't reported off"):
            self.assertIsNotNone(reason.match(text), text)
        for text in ("Test A: refused (0x201C); Test C not run: the tester was in Kyoto",
                     "Test A: refused (in Kyoto); Test C: mapped", "Test A: mapped"):
            self.assertIsNone(reason.match(text), text)

    def test_what_a_run_says_of_a_live_film_simulation_it_lost_is_of_a_reviewed_form(self):
        reason = PACKAGER.COMPILED["$.fields.*.reason"]
        self.assertIsNotNone(reason.match("the camera didn't keep the live film simulation the test sets"))
        stopped = PACKAGER.COMPILED["$.run.stopped_reason"]
        self.assertIsNotNone(stopped.match("0xD001 didn't read as it did before the run"))
        self.assertIsNone(stopped.match("0xD001 read 12, not as it did before the run"))

    def test_the_schema_keeps_the_simulation_the_camera_held_out_of_a_profile(self):
        profile = as_if_real(demo("map"))
        profile["live_film_simulation"] = {"state": "untouched", "before": 10}
        self.assertEqual(PACKAGER.schema_errors(profile), ["live_film_simulation"])
        profile["live_film_simulation"] = {"state": "untouched"}
        profile["toning_tests"] = [{"property": "0xD193", "key": "mono_wc", "A": "mapped", "B": "skipped",
                                    "C": "not run", "finding": "the cause remains unresolved", "live": 10}]
        self.assertEqual(PACKAGER.schema_errors(profile), ["toning_tests/0"])

    def test_every_reviewed_form_compiles_to_a_whole_match(self):
        self.assertIsNone(PACKAGER.COMPILED["$.checksum.offset"].match("0x108 and more"))
        self.assertIsNotNone(PACKAGER.COMPILED["$.fields.*.transform"].match("raw (signed byte) = -0.5 * value +3"))


class Package(unittest.TestCase):
    def test_a_maintainers_map_is_published_whole_with_a_measured_tag(self):
        profile = as_if_real(demo("map"))
        outputs = build(profile)
        self.assertEqual(set(outputs), {"profile.json", "manifest.json"})
        self.assertEqual(json.loads(outputs["profile.json"]), {**profile, "generated": profile["generated"][:10]})
        self.assertEqual(PACKAGER.schema_errors(json.loads(outputs["profile.json"])), [])
        manifest = json.loads(outputs["manifest.json"])
        self.assertEqual(manifest["evidenceKind"], "measured_client_profile")
        self.assertEqual(manifest["evidenceTag"], "Measured: X-T99 fw 1.00, 2026-12-08")
        self.assertEqual(manifest["client"], {"tool": "Fuji Cookbook", "version": "1.2 (18)",
                                              "transport": "ImageCaptureCore"})
        self.assertEqual(manifest["coverage"]["byHand"], {"iso": {"status": "mapped", "values": 6, "notOffered": 1}})
        self.assertEqual(manifest["artifacts"]["profile.json"]["sha256"],
                         hashlib.sha256(outputs["profile.json"]).hexdigest())
        self.assertEqual(build(profile), outputs, "the export is deterministic")

    def test_a_package_carries_the_profiles_date_without_its_time_of_day(self):
        profile = as_if_real(demo("map"))
        self.assertRegex(profile["generated"], r"T\d{2}:\d{2}:\d{2}Z\Z")
        outputs = build(profile)
        manifest = json.loads(outputs["manifest.json"])
        self.assertEqual(manifest["time"]["profileGeneratedDate"], profile["generated"][:10])
        for name, content in outputs.items():
            self.assertNotRegex(content.decode(), r"\d{2}:\d{2}", name)

    def test_an_owners_survey_carries_an_owner_report_tag_once_they_agree(self):
        profile = as_if_real(demo("survey"))
        with self.assertRaisesRegex(ValueError, "after the owner agrees"):
            build(profile, observer="owner")
        manifest = json.loads(build(profile, observer="owner", ownerAgreedToPublication=True)["manifest.json"])
        self.assertEqual(manifest["evidenceKind"], "owner_report_client_profile")
        self.assertEqual(manifest["evidenceTag"], "Owner report: X-T99 fw 1.00, Fuji Cookbook settings map")
        self.assertEqual(manifest["coverage"]["bankCount"], None)

    def test_a_local_date_far_from_the_profiles_utc_date_is_refused(self):
        with self.assertRaisesRegex(ValueError, "more than a day"):
            build(as_if_real(demo("map")), observedLocalDate="2026-12-01")

    def test_what_the_record_cannot_publish_is_refused(self):
        def changed(edit):
            profile = as_if_real(demo("map"))
            edit(profile)
            return profile

        refusals = {
            "a simulated camera": (lambda p: p.update(simulated=True), "simulated"),
            "no word on simulation": (lambda p: p.pop("simulated"), "doesn't say"),
            "no transport": (lambda p: p.pop("transport"), "doesn't say"),
            "a connection kind, not a USB stack": (lambda p: p.update(transport="usb"), "$.transport"),
            "another client": (lambda p: p.update(tool="settings_mapper.py"), "no strings are reviewed"),
            "no firmware": (lambda p: p["camera"].update(firmware=None), "no model or firmware"),
            "an operator note": (lambda p: p["run"].update(note="XF 23mm"), "operator note"),
            "a key the schema closes out": (lambda p: p.update(serial="12345678"), "fails the schema"),
            "a free-text unknown": (lambda p: p["unknowns"].append("Body 4AB12345, lent by a friend."), "$.unknowns[]"),
            "a label that isn't a setting's": (lambda p: p["fields"]["film_simulation"]["values"][0]
                                               .update(label="Trip to Kyoto\nday 2"), "values[].label"),
            "a long stored string": (lambda p: p["fields"]["sharpness"]["values"][0]
                                     .update(stored="4b796f746f2054726970"), "values[].stored"),
            "an ISO label that isn't one": (lambda p: p["by_hand"]["iso"]["not_offered"].append("Kyoto"),
                                            "not_offered[]"),
            "local time": (lambda p: p.update(generated="2026-12-08T00:00:00"), "$.generated"),
            "the demo's header name": (lambda p: p["file"].update(model_field="Demo Camera (no hardware)"),
                                       "$.file.model_field"),
        }
        for name, (edit, message) in refusals.items():
            with self.subTest(name), self.assertRaises(ValueError) as raised:
                build(changed(edit))
            self.assertIn(message, str(raised.exception))
            self.assertNotIn("Kyoto", str(raised.exception), "a refusal names the path, not the text")

    def test_a_profile_whose_hash_differs_from_the_inventory_is_not_read(self):
        archive = Archive(as_if_real(demo("map")))
        (archive.directory / "settings-map.json").write_text("{}")
        with self.assertRaisesRegex(ValueError, "SHA-256 differs"):
            PACKAGER.build_package(archive.directory, archive.inventory, spec(), __file__)

    def test_the_archive_stays_outside_the_repository_and_check_compares_every_artifact(self):
        archive = Archive(as_if_real(demo("map")))
        output = Path(tempfile.mkdtemp())
        inventory = Path(tempfile.mkdtemp()) / "sources.json"
        inventory.write_bytes(archive.inventory)
        package_spec = spec(inventory=str(inventory))

        def main(*argv):
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                return PACKAGER.package_main(package_spec, __file__, [*argv, "--output-dir", str(output)])

        with self.assertRaises(SystemExit):
            main(str(ROOT / "fixtures"))
        self.assertEqual(list(output.iterdir()), [])
        self.assertEqual(main(str(archive.directory)), 0)
        self.assertEqual(main(str(archive.directory), "--check"), 0)
        (output / "profile.json").write_text("{}")
        with self.assertRaises(SystemExit):
            main(str(archive.directory), "--check")


XE5 = EVIDENCE / "xe5-20261215-settings-profile"
XE5_SECOND = EVIDENCE / "xe5-20261220-settings-profile"


def xe5_profile():
    return json.loads((XE5 / "profile.json").read_text())


class AnalyzedRuns(unittest.TestCase):
    """A profile settings_mapper.py analyze rebuilt from a run the desktop mapper collected."""

    def test_the_analysis_strings_are_of_reviewed_forms(self):
        profile = xe5_profile()
        self.assertEqual(profile["tool"], "settings_mapper.py")
        self.assertEqual(PACKAGER.schema_errors(profile), [])
        self.assertEqual(PACKAGER.unreviewed_strings(profile), [])
        self.assertIn("$.method", PACKAGER.unreviewed_strings({**profile, "tool": "Fuji Cookbook"}))

    def test_an_owners_run_is_tagged_by_the_program_that_collected_it(self):
        profile = {**xe5_profile(), "generated": "2026-12-16T00:00:00"}
        with self.assertRaisesRegex(ValueError, "after the owner agrees"):
            build(profile, observer="owner")
        outputs = build(profile, observer="owner", ownerAgreedToPublication=True, runDate="2026-12-15",
                        sourceNote="a scrubbed copy")
        manifest = json.loads(outputs["manifest.json"])
        self.assertEqual(manifest["evidenceTag"], "Owner report: X-E5 fw 1.12, desktop-mapper settings map")
        self.assertEqual(manifest["client"], {"tool": "settings_mapper.py", "version": "0.1", "transport": "WPD",
                                              "collectedBy": {"tool": "desktop-mapper", "version": "0.1.0"}})
        self.assertEqual(manifest["source"]["note"], "a scrubbed copy")
        self.assertEqual(manifest["time"]["runDate"], "2026-12-15")
        self.assertEqual(json.loads(outputs["profile.json"])["generated"], "2026-12-16")
        for name, content in outputs.items():
            self.assertNotRegex(content.decode(), r"\d{2}:\d{2}", name)

    def test_what_the_record_cannot_publish_is_refused(self):
        def changed(edit):
            profile = xe5_profile()
            edit(profile)
            return profile

        refusals = {
            "the mapper's own run, which names no collector": (lambda p: p.pop("collected_by"), "no strings are reviewed"),
            "a collecting program nothing is reviewed for": (lambda p: p["collected_by"].update(tool="Kyoto mapper"),
                                                              "program that collected"),
            "a collector's version that isn't one": (lambda p: p["collected_by"].update(tool_version="Kyoto"),
                                                     "$.collected_by.tool_version"),
            "the simulated transport": (lambda p: p.update(transport="simulated"), "$.transport"),
            "another client's USB stack": (lambda p: p.update(transport="ImageCaptureCore"), "$.transport"),
            "a simulated camera": (lambda p: p.update(simulated=True), "simulated"),
            "no word on simulation": (lambda p: p.pop("simulated"), "doesn't say"),
            "an operator note": (lambda p: p["run"].update(note="Kyoto"), "operator note"),
            "a method the analysis doesn't write": (lambda p: p.update(method=p["method"] + " in Kyoto"), "$.method"),
            "a client's profile naming a collector": (lambda p: p.update(tool="Fuji Cookbook"),
                                                      "names no other program"),
        }
        for name, (edit, message) in refusals.items():
            with self.subTest(name), self.assertRaises(ValueError) as raised:
                build(changed(edit), observer="owner", ownerAgreedToPublication=True)
            self.assertIn(message, str(raised.exception))
            self.assertNotIn("Kyoto", str(raised.exception), "a refusal names the path, not the text")


class XE5Package(unittest.TestCase):
    """The published package of an X-E5 owner's first run against its inventory, exporter and expectations file."""

    PACKAGE = XE5
    # What the archive holds in place of the camera's settings files, as the manifest and inventory word it.
    ARCHIVED_AS = "scrubbed copy"
    # The archive directory holds the run's bank backups, which no inventory lists.
    BANK_BACKUPS_LEFT_OUT = 2
    FIELDS_BY_STATUS = {"mapped": 21, "no accepted write": 2}
    # The settings the expectations file doesn't restate from this profile: Image Size and Image Quality, which it
    # leaves out, and the Monochromatic Color axes, which this run had refused.
    NOT_RESTATED = {"0xD18E", "0xD18F", "0xD193", "0xD194"}

    @classmethod
    def setUpClass(cls):
        cls.export = load(cls.PACKAGE.name.replace("-", "_") + "_export", cls.PACKAGE / "export.py")
        cls.manifest = json.loads((cls.PACKAGE / "manifest.json").read_text())
        cls.profile = json.loads((cls.PACKAGE / "profile.json").read_text())
        cls.inventory_bytes = (EVIDENCE / cls.export.SPEC["inventory"]).read_bytes()
        cls.inventory = json.loads(cls.inventory_bytes)

    def test_artifacts_inventory_and_generators_match_the_manifest(self):
        source, spec = self.manifest["source"], self.export.SPEC
        self.assertEqual(source["inventorySha256"], hashlib.sha256(self.inventory_bytes).hexdigest())
        self.assertEqual((source["revision"], source["archiveDirectory"]),
                         (self.inventory["revision"], self.inventory["directory"]))
        self.assertEqual((spec["sourceRevision"], spec["sourceDirectory"]),
                         (self.inventory["revision"], self.inventory["directory"]))
        self.assertFalse(self.inventory["originalsIncluded"])
        self.assertEqual(self.inventory["retrievedDirectoryFileCount"],
                         len(self.inventory["artifacts"]) + self.BANK_BACKUPS_LEFT_OUT)
        pinned = {item["path"]: item["sha256"] for item in self.inventory["artifacts"]}
        self.assertEqual(source["profileSha256"], pinned[spec["profile"]])
        for name, metadata in self.manifest["artifacts"].items():
            content = (self.PACKAGE / name).read_bytes()
            self.assertEqual((len(content), hashlib.sha256(content).hexdigest()),
                             (metadata["bytes"], metadata["sha256"]), name)
        transform = self.manifest["transform"]
        for file_key, hash_key in (("generator", "generatorSha256"), ("sharedGenerator", "sharedGeneratorSha256")):
            self.assertEqual(hashlib.sha256((self.PACKAGE / transform[file_key]).read_bytes()).hexdigest(),
                             transform[hash_key])

    def test_it_is_an_owners_report_published_with_their_agreement_and_says_what_the_archive_holds(self):
        self.assertEqual(self.export.SPEC["observer"], "owner")
        self.assertIs(self.export.SPEC["ownerAgreedToPublication"], True)
        self.assertEqual(self.manifest["evidenceKind"], "owner_report_client_profile")
        self.assertEqual(self.manifest["evidenceTag"], "Owner report: X-E5 fw 1.12, desktop-mapper settings map")
        self.assertIn(self.ARCHIVED_AS, self.manifest["source"]["note"])
        self.assertIn(self.ARCHIVED_AS, self.inventory["inventoryScope"])

    def test_the_package_and_its_inventory_carry_no_time_of_day(self):
        clock = re.compile(rb"\d{8}[-T_]\d{4}|\d{2}:\d{2}")
        for path in [*self.PACKAGE.iterdir(), EVIDENCE / self.export.SPEC["inventory"]]:
            self.assertIsNone(clock.search(path.read_bytes()), path.name)

    def test_the_profile_is_one_the_exporter_would_publish(self):
        profile = self.profile
        PACKAGER.review(profile)
        self.assertEqual(profile["camera"], {"model": "X-E5", "firmware": "1.12"})
        self.assertEqual((profile["transport"], profile["simulated"]), ("WPD", False))
        self.assertEqual(self.manifest["coverage"]["fieldsByStatus"], self.FIELDS_BY_STATUS)
        self.assertEqual(self.manifest["coverage"]["byHand"], {"iso": {"status": "mapped", "values": 29, "notOffered": 1}})

    def test_the_expectations_file_restates_the_profile(self):
        expected = json.loads((ROOT / "tools" / "expectations" / "x-e5-fw112.json").read_text())
        profile = self.profile
        self.assertEqual(expected["body"], "X-E5 fw 1.12")
        self.assertEqual((expected["file_size"], expected["bank_count"], expected["stride"]),
                         (profile["file"]["size"], profile["run"]["bank_count"], profile["layout"]["stride_measured"]))
        self.assertEqual((expected["checksum_offset"], expected["c1_name_offset"]),
                         (profile["checksum"]["offset"], profile["layout"]["name_offset"]))
        mapped = {field["code"]: field["c1_offset"] for field in profile["fields"].values()
                  if field["status"] == "mapped"}
        restated = {code: offset for code, offset in expected["c1_fields"].items() if code in mapped}
        self.assertEqual(restated, {code: mapped[code] for code in restated})
        self.assertEqual({field["code"] for field in profile["fields"].values()} - set(restated), self.NOT_RESTATED)
        self.assertEqual(expected["c1_by_hand"], {"iso": profile["by_hand"]["iso"]["c1_offset"]})


class XE5SecondPackage(XE5Package):
    """The published package of the same owner's second run, which placed Monochromatic Color."""

    PACKAGE = XE5_SECOND
    ARCHIVED_AS = "withholds identity itself"
    BANK_BACKUPS_LEFT_OUT = 0
    FIELDS_BY_STATUS = {"mapped": 23}
    NOT_RESTATED = {"0xD18E", "0xD18F"}

    def test_both_axes_are_placed_and_stored_as_18_minus_the_value(self):
        for key, offset in (("mono_wc", "0xF858"), ("mono_mg", "0xF85A")):
            field = self.profile["fields"][key]
            self.assertEqual((field["status"], field["c1_offset"], field["width"]), ("mapped", offset, 1), key)
            self.assertEqual({value["value"]: value["stored"] for value in field["values"]},
                             {value: "%02x" % (18 - value) for value in (-18, -10, -1, 0, 1, 10, 18)}, key)

    def test_it_agrees_with_the_first_run_wherever_both_mapped_a_setting(self):
        first = xe5_profile()
        for key, field in first["fields"].items():
            if field["status"] != "mapped":
                continue
            second = self.profile["fields"][key]
            self.assertEqual((second["c1_offset"], second["width"], second["values"]),
                             (field["c1_offset"], field["width"], field["values"]), key)
        for part in ("file", "layout", "wb_shift_entries"):
            self.assertEqual(self.profile[part], first[part], part)
        self.assertEqual(self.profile["checksum"]["offset"], first["checksum"]["offset"])
        iso_codes = [{value["label"]: value["stored"] for value in profile["by_hand"]["iso"]["values"]}
                     for profile in (self.profile, first)]
        self.assertEqual(iso_codes[0], iso_codes[1])
        self.assertEqual(self.profile["by_hand"]["iso"]["c1_offset"], first["by_hand"]["iso"]["c1_offset"])


if __name__ == "__main__":
    unittest.main()
