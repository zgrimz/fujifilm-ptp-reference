# SPDX-License-Identifier: MIT
"""Offline tests: every map runs against settings_mapper_fake.FakeXT50; no camera, no network."""

import argparse
import contextlib
import copy
import io
import json
import os
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
HERE = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "tools")
sys.path.insert(0, HERE)

import settings_mapper as sm  # noqa: E402
import settings_mapper_fake as fc  # noqa: E402


def quiet(*a, **k):
    pass


def make_args(**over):
    args = argparse.Namespace(bank=7, check_bank=6, no_check_bank=False, sweep="standard", props=None,
                              session_mode="session", auto_update="unknown", yes=True, expect=None,
                              checksum_offset=None, note="XF 23mm attached")
    vars(args).update(over)
    return args


def run_map(cam=None, input_fn=input, out=quiet, tmp=None, **over):
    cam = cam or fc.FakeXT50()
    cam.open()
    cam.start_session()
    tmp = tmp or tempfile.mkdtemp()
    with contextlib.redirect_stdout(io.StringIO()):
        run_dir, profile = sm.cmd_map(cam, make_args(**over), tmp, out=out, input_fn=input_fn)
    return cam, run_dir, profile


def load_run(run_dir):
    with open(os.path.join(run_dir, "steps.json")) as f:
        saved = json.load(f)
    files = []
    for m in saved["files"]:
        with open(os.path.join(run_dir, "raw", "%04d.bin" % m["id"]), "rb") as f:
            files.append(f.read())
    return files, saved["steps"], saved["meta"]


def with_iso_set_by_hand(files, steps, codes, outside=0x2E0, bank_record=0x11000):
    """Another client's steps after a map: a reconnect with nothing set, then each ISO value saved into the
    bank, which changes the bank's byte at +0xA2 and a byte outside the banks to the value's code."""
    files, steps = list(files), list(steps)

    def add(step):
        steps.append({**step, "idx": len(steps)})

    def download(blob):
        files.append(bytes(blob))
        return len(files) - 1

    last = len(files) - 1
    blob = bytearray(files[last])
    blob[0x40] ^= 0x01  # a byte a reconnect moves
    after = download(blob)
    add({"kind": "unchanged", "file": after, "prev_file": last})
    for label, code in codes:
        before = after
        blob[bank_record + 0xA2] = code
        blob[outside] = code
        after = download(blob)
        add({"kind": "by_hand", "setting": "iso", "label": label, "file": after, "prev_file": before})
    add({"kind": "not_offered", "setting": "iso", "label": "L 125"})
    return files, steps


class StandardMap(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.cam, cls.run_dir, cls.profile = run_map()

    def test_recovers_the_fake_layout(self):
        self.assertEqual(fc.compare_profile(self.profile, self.cam), [])

    def test_checksum_full_sum_constant_found_and_kept_private(self):
        ck = self.profile["checksum"]
        self.assertTrue(ck["full_sum_constant"]["exclusions_tested"]["field_and_volatile"])
        with open(os.path.join(self.run_dir, "analysis-private.json")) as f:
            private = json.load(f)
        self.assertEqual(private["checksum_constants"]["field_and_volatile"], ["0x%X" % fc.K])
        self.assertNotIn("0x%X" % fc.K, json.dumps(self.profile))

    def test_profile_and_transcript_hold_no_serial_or_original_name(self):
        serial_forms = [fc.FAKE_SERIAL, fc.FAKE_SERIAL.encode().hex(), fc.FAKE_SERIAL.encode("utf-16-le").hex()]
        name_forms = [fc.ORIGINAL_NAME, fc.ORIGINAL_NAME.encode().hex()]
        with open(os.path.join(self.run_dir, "profile.json")) as f:
            profile_text = f.read()
        with open(os.path.join(self.run_dir, "transcript.json")) as f:
            transcript_text = f.read()
        for form in serial_forms + name_forms:
            self.assertNotIn(form, profile_text)
        for form in serial_forms:
            self.assertNotIn(form, transcript_text)

    def test_analyze_rebuilds_the_same_fields(self):
        args = argparse.Namespace(run_dir=self.run_dir, expect=None, checksum_offset=None)
        profile, _ = sm.cmd_analyze(args, out=quiet)
        self.assertEqual(profile["fields"], self.profile["fields"])
        self.assertEqual(profile["checksum"], self.profile["checksum"])

    def test_note_is_kept_with_the_run(self):
        self.assertEqual(self.profile["run"]["note"], "XF 23mm attached")

    def test_iso_set_by_hand_is_mapped_in_the_bank_record(self):
        files, steps, meta = load_run(self.run_dir)
        files, steps = with_iso_set_by_hand(files, steps, [("L 64", 0x01), ("200", 0x06), ("AUTO1", 0x1A)])
        profile, _ = sm.analyze(files, steps, meta)
        iso = profile["by_hand"]["iso"]
        self.assertEqual((iso["status"], iso["relative"], iso["c1_offset"], iso["width"]),
                         ("mapped", "+0xA2", "0xF8A2", 1))
        self.assertEqual(iso["values"], [{"label": "L 64", "stored": "01", "copies": ["01"]},
                                         {"label": "200", "stored": "06", "copies": ["06"]},
                                         {"label": "AUTO1", "stored": "1a", "copies": ["1a"]}])
        self.assertEqual(iso["changed_with_field"], [{"offset": "0x2E0", "relative": "-0x10D20"}])
        self.assertEqual(iso["not_offered"], ["L 125"])
        self.assertNotIn("also_changed", iso, "the reconnect's byte isn't taken for the setting's")
        self.assertEqual(self.profile["fields"], profile["fields"])

    def test_a_run_with_nothing_set_by_hand_has_no_by_hand_section(self):
        self.assertNotIn("by_hand", self.profile)

    def test_film_simulation_side_effect_is_reported_not_mapped(self):
        f = self.profile["fields"]["film_simulation"]
        self.assertEqual(f["relative"], "+0x64")
        self.assertIn("+0x6A", [x["relative"] for x in f.get("also_changed", [])])


class Variants(unittest.TestCase):
    def test_quick_sweep_without_check_bank(self):
        cam, _, profile = run_map(sweep="quick", no_check_bank=True)
        self.assertEqual(profile["checksum"]["offset"], "0x108")
        self.assertNotIn("stride_measured", profile["layout"])
        sims = {int(v["wire"], 16): int(v["stored"], 16) for v in profile["fields"]["film_simulation"]["values"]}
        self.assertEqual(sims, {k: fc.SIM_CODE[k] for k in (1, 2, 11, 12, 20)})
        self.assertEqual(profile["fields"]["highlight"]["transform"], "raw = 2 * value +4")

    def test_full_sweep_writes_every_kelvin_and_toning_value(self):
        cam, _, profile = run_map(sweep="full", props="kelvin,mono_wc,mono_mg", no_check_bank=True,
                                  checksum_offset=0x108)
        kelvin = profile["fields"]["kelvin"]
        stored = {int(v["wire"], 16): int.from_bytes(bytes.fromhex(v["stored"]), "little") for v in kelvin["values"]}
        self.assertEqual(stored, {k: k for k in range(2500, 10001, 10)})
        self.assertEqual(kelvin["relative"], "-0x74")
        for key in ("mono_wc", "mono_mg"):
            f = profile["fields"][key]
            got = {fc.s16(int(v["wire"], 16)): int(v["stored"], 16) for v in f["values"]}
            self.assertEqual(got, {w: w // 10 + 18 for w in range(-180, 181, 10)}, key)
            self.assertNotIn("refused", f)
        # ACROS leaves the camera's remembered monochrome simulation behind; no bank property restores it.
        now, before = copy.deepcopy(cam.banks), copy.deepcopy(cam.initial_banks)
        for banks in (now, before):
            banks[7].pop("mono_memory")
        self.assertEqual(now, before)

    def test_grain_off_with_remembered_size_is_skipped(self):
        cam = fc.FakeXT50()
        cam.banks[7]["props"][0xD195] = 6
        cam.initial_banks = copy.deepcopy(cam.banks)
        cam, _, profile = run_map(cam, props="name,grain", no_check_bank=True)
        self.assertEqual(profile["fields"]["grain"]["status"], "skipped")
        self.assertEqual(cam.banks[7]["props"][0xD195], 6)

    def test_unconfirmed_run_writes_nothing(self):
        cam = fc.FakeXT50()
        with self.assertRaises(sm.bp.PTPError):
            run_map(cam, input_fn=lambda prompt: "6", yes=False)
        self.assertEqual(cam.banks, cam.initial_banks)
        self.assertEqual(cam.downloads, 0)

    def test_published_expectations_are_compared(self):
        shipped = os.path.join(HERE, "expectations", "x100vi-fw110.dialin.json")
        cam, run_dir, profile = run_map(expect=shipped)
        with open(os.path.join(run_dir, "expectation-check.json")) as f:
            check = json.load(f)
        self.assertEqual(check["body"], "X100VI fw 1.10")
        statuses = {r["item"]: r["status"] for r in check["rows"]}
        # The fake's file follows dialin-tools' published X100VI map, so every published field lines up.
        self.assertEqual(set(statuses.values()), {"same"}, statuses)
        self.assertEqual(len(statuses), 5 + 17)
        with open(shipped) as f:
            exp = json.load(f)
        exp["stride"] = "0x100"
        rows = {r["item"]: r["status"] for r in sm.compare_expectations(profile, exp)["rows"]}
        self.assertEqual(rows["stride"], "different")
        with open(os.path.join(run_dir, "profile.json")) as f:
            self.assertNotIn("X100VI", f.read())

    def test_a_by_hand_field_is_compared_when_the_expectations_give_one(self):
        _, _, profile = run_map(sweep="quick", no_check_bank=True)
        exp = {"public": True, "body": "X-T50", "source": "a test", "c1_by_hand": {"iso": "0xF8A2"}}

        def status(profile):
            return {r["item"]: r["status"] for r in sm.compare_expectations(profile, exp)["rows"]}["c1 iso (by hand)"]

        self.assertEqual(status(profile), "not measured")
        self.assertEqual(status({**profile, "by_hand": {"iso": {"status": "mapped", "c1_offset": "0xf8a2"}}}), "same")
        self.assertEqual(status({**profile, "by_hand": {"iso": {"status": "mapped", "c1_offset": "0xF8A5"}}}),
                         "different")

    def test_expectations_without_a_source_are_refused(self):
        path = os.path.join(tempfile.mkdtemp(), "no-source.json")
        with open(path, "w") as f:
            json.dump({"public": True, "body": "X-T50", "file_size": 1}, f)
        with self.assertRaises(SystemExit):
            sm.load_expectations(path)
        cam = fc.FakeXT50()
        with self.assertRaises(SystemExit):
            run_map(cam, expect=path)
        self.assertEqual(cam.banks, cam.initial_banks)


def property_writes(cam):
    """The property codes the map sent SetDevicePropValue for, in order."""
    return [int(e["params"][0], 16) for e in cam.log if e.get("op") == "0x%04X" % sm.bp.OP_SET_PROP]


class MissingProperties(unittest.TestCase):
    def test_a_body_that_lacks_some_bank_properties_maps_and_its_backups_hold_nulls(self):
        lacks = {0xD18E, 0xD18F, 0xD1A3, 0xD1A4}  # the four an X100V answers 0x200A for
        cam, run_dir, profile = run_map(fc.FakeXT50(model="X100V", absent=lacks))
        self.assertEqual(fc.compare_profile(profile, cam), [])
        self.assertFalse(lacks & set(property_writes(cam)))
        _, _, meta = load_run(run_dir)
        self.assertTrue(meta["completed"])
        names = sorted(os.listdir(os.path.join(run_dir, "backups")))
        self.assertEqual(len(names), 2)
        for name in names:
            with open(os.path.join(run_dir, "backups", name)) as f:
                backup = json.load(f)
            self.assertEqual({code: backup["props"][code] for code in ("0xD18E", "0xD18F", "0xD1A3", "0xD1A4")},
                             dict.fromkeys(("0xD18E", "0xD18F", "0xD1A3", "0xD1A4")))
            self.assertEqual(backup["refused"], dict.fromkeys(("0xD18E", "0xD18F", "0xD1A3", "0xD1A4"), "0x200A"))
            self.assertEqual(backup["props"]["0xD192"], "0x000B")
            # bankprobe.py restore takes the backup, and leaves the four out.
            self.assertEqual(sm.bp.absent_props(sm.bp.json_to_bank(backup)), lacks)


class OtherBodies(unittest.TestCase):
    """The bodies the map takes and refuses, as the desktop mapper's tests/map.rs covers them."""

    def test_a_body_the_record_doesnt_rule_out_maps(self):
        cam, run_dir, profile = run_map(fc.FakeXT50(model="X100VI"))
        self.assertEqual(fc.compare_profile(profile, cam), [])
        _, _, meta = load_run(run_dir)
        self.assertEqual((meta["model"], meta["completed"], profile["camera"]["model"]), ("X100VI", True, "X100VI"))

    def test_a_body_the_record_finds_no_bank_path_on_is_refused_before_any_write(self):
        cam, tmp = fc.FakeXT50(model="X-T3"), tempfile.mkdtemp()
        with self.assertRaises(sm.NotMappable) as caught:
            run_map(cam, tmp=tmp)
        self.assertIn("X-T3", str(caught.exception))
        self.assertIn("survey", str(caught.exception))
        self.assertEqual((property_writes(cam), cam.downloads, os.listdir(tmp)), ([], 0, []))

    def test_a_model_is_told_from_its_successor(self):
        self.assertTrue(sm.has_no_bank_path("X-T30"))
        self.assertTrue(sm.has_no_bank_path("FUJIFILM X-Pro3"))
        self.assertFalse(sm.has_no_bank_path("X-T30 II"))
        self.assertFalse(sm.has_no_bank_path("X-T50"))

    def test_a_four_bank_body_maps_its_last_bank_and_checks_the_one_below(self):
        cam, run_dir, profile = run_map(fc.FakeXT50(banks=4), bank=None, check_bank=None)
        _, _, meta = load_run(run_dir)
        self.assertEqual((meta["bank"], meta["check_bank"], meta["bank_count"], meta["completed"]), (4, 3, 4, True))
        self.assertEqual(fc.compare_profile(profile, cam, bank=4, check_bank=3), [])

    def test_a_one_bank_body_has_no_check_bank(self):
        cam, run_dir, profile = run_map(fc.FakeXT50(banks=1), bank=None, check_bank=None)
        _, _, meta = load_run(run_dir)
        self.assertEqual((meta["bank"], meta["check_bank"], meta["completed"]), (1, None, True))
        self.assertEqual(fc.compare_profile(profile, cam, bank=1, check_bank=None), [])

    def test_the_check_bank_defaults_to_the_bank_below_or_c2(self):
        def banks(count, **over):
            return sm.default_banks(make_args(**{"bank": None, "check_bank": None, **over}), count)
        self.assertEqual(banks(7), (7, 6))
        self.assertEqual(banks(7, bank=1), (1, 2))
        self.assertEqual(banks(7, bank=5, check_bank=2), (5, 2))
        self.assertEqual(banks(7, no_check_bank=True), (7, None))
        self.assertEqual(banks(1), (1, None))

    def test_a_bank_property_that_answers_general_error_refuses_the_map_and_puts_the_selector_back(self):
        cam, tmp = fc.FakeXT50(refuse_reads_of=0xD196), tempfile.mkdtemp()
        with self.assertRaises(sm.NotMappable) as caught:
            run_map(cam, tmp=tmp)
        self.assertIn("0xD196 in C1", str(caught.exception))
        self.assertIn("survey", str(caught.exception))
        self.assertEqual(set(property_writes(cam)), {sm.bp.BANK_SELECT})
        self.assertEqual(cam.selector, cam.initial_selector)
        self.assertEqual((cam.banks, cam.downloads, os.listdir(tmp)), (cam.initial_banks, 0, []))

    def test_a_body_without_a_bank_selector_is_refused(self):
        cam = fc.FakeXT50(absent={sm.bp.BANK_SELECT})
        with self.assertRaises(sm.NotMappable) as caught:
            run_map(cam)
        self.assertIn("no custom banks", str(caught.exception))
        self.assertEqual(property_writes(cam), [])

    def test_the_operator_is_asked_for_the_bodys_dr400_floor(self):
        lines = []
        run_map(fc.FakeXT50(model="X-T30 II"), out=lines.append, sweep="quick", props="name", no_check_bank=True)
        self.assertIn("set C7's ISO to 640 or higher", "\n".join(lines))
        self.assertEqual(sm.iso_floor_text("X-T50"), "500")
        self.assertEqual(sm.iso_floor_text("FUJIFILM GFX100 II"), "320")
        self.assertEqual(sm.iso_floor_text("X-E4"), "four times the camera's base ISO")

    def test_a_published_layout_of_another_body_is_named_as_one(self):
        shipped = os.path.join(HERE, "expectations", "x100vi-fw110.dialin.json")
        for model, said in (("X-T50", True), ("X100VI", False)):
            lines = []
            run_map(fc.FakeXT50(model=model), out=lines.append, expect=shipped, sweep="quick", props="name",
                    no_check_bank=True)
            self.assertEqual("another body's than this %s's" % model in "\n".join(lines), said, model)


class Survey(unittest.TestCase):
    def test_survey_reads_without_writing(self):
        cam = fc.FakeXT50()
        cam.open()
        cam.start_session()
        args = argparse.Namespace(session_mode="session", expect=None, checksum_offset=None)
        run_dir, survey = sm.cmd_survey(cam, args, tempfile.mkdtemp(), out=quiet)
        self.assertEqual(survey["file"]["size"], fc.SIZE)
        self.assertEqual(survey["file"]["model_field"], "X-T50")
        self.assertEqual(survey["volatile"]["ranges"], [["0xF6BC", "0xF6C6"], ["0xF71E", "0xF72A"]])
        self.assertFalse(any(e["op"] == "0x%04X" % sm.bp.OP_SET_PROP for e in cam.log))
        self.assertEqual(cam.selector, cam.initial_selector)
        with open(os.path.join(run_dir, "survey.json")) as f:
            self.assertNotIn(fc.FAKE_SERIAL, f.read())


class Analysis(unittest.TestCase):
    def test_checksum_found_when_volatile_bytes_were_not_learned(self):
        _, run_dir, profile = run_map(sweep="quick", no_check_bank=True)
        with open(os.path.join(run_dir, "steps.json")) as f:
            saved = json.load(f)
        files = []
        for m in saved["files"]:
            with open(os.path.join(run_dir, "raw", "%04d.bin" % m["id"]), "rb") as f:
                files.append(f.read())
        steps = [s for s in saved["steps"] if s["kind"] != "noop"]
        again, _ = sm.analyze(files, steps, saved["meta"])
        self.assertEqual(again["checksum"]["offset"], "0x108")
        self.assertEqual(again["checksum"]["fit"], "suspected volatile bytes excluded")
        self.assertEqual(again["fields"]["film_simulation"]["relative"], "+0x64")

    def test_scrub_log_drops_settings_data(self):
        cam = fc.FakeXT50()
        cam.log = [{"op": "0x1009", "data_in": "46554a49"}, {"op": "0x1015", "data_in": "0700"}]
        sm.scrub_log(cam)
        self.assertTrue(cam.log[0]["data_in"].startswith("(4 bytes"))
        self.assertEqual(cam.log[1]["data_in"], "0700")

    def test_a_byte_that_moves_with_every_change_is_reported_with_the_field(self):
        size, a, b, side = fc.SIZE, 0x10FB4, 0x1102F, 0x11100

        def blob(iq, side_value):
            f = bytearray(size)
            f[0:16] = b"FUJIFILMX-BACKUP"
            f[a], f[b], f[side] = iq, iq, side_value
            f[0x108:0x10A] = ((sum(f[0xA8:]) + 0x1234) & 0xFFFF).to_bytes(2, "little")
            return bytes(f)

        files = [blob(2, 0), blob(0, 0), blob(2, 5), blob(1, 5)]
        steps = [{"idx": 0, "kind": "reference", "key": "image_quality", "property": "0xD18F", "wire": 4, "file": 0},
                 {"idx": 1, "kind": "write", "key": "image_quality", "property": "0xD18F", "wire": 2, "file": 1,
                  "prev_file": 0, "rc": "0x2001", "read": 2, "outcome": "matched"},
                 {"idx": 2, "kind": "write", "key": "image_quality", "property": "0xD18F", "wire": 4, "file": 2,
                  "prev_file": 1, "rc": "0x2001", "read": 4, "outcome": "matched"},
                 {"idx": 3, "kind": "write", "key": "image_quality", "property": "0xD18F", "wire": 3, "file": 3,
                  "prev_file": 2, "rc": "0x2001", "read": 3, "outcome": "matched"}]
        profile, _ = sm.analyze(files, steps, {"bank": 7, "bank_count": 7})
        f = profile["fields"]["image_quality"]
        self.assertEqual([c["offset"] for c in f["changed_with_field"]], ["0x1102F"])
        self.assertEqual([x["offset"] for x in f["also_changed"]], ["0x11100"])
        self.assertEqual([v["copies"] for v in f["values"]], [["00"], ["02"], ["01"]])

    def test_one_byte_run_is_ambiguous_until_the_checksum_offset_is_given(self):
        size, field = fc.SIZE, 0x10FB9

        def blob(v):
            f = bytearray(size)
            f[0:16] = b"FUJIFILMX-BACKUP"
            f[field] = v
            f[0x108:0x10A] = ((sum(f[0xA8:]) + 0x0C0C) & 0xFFFF).to_bytes(2, "little")
            return bytes(f)

        files = [blob(1), blob(0), blob(1)]
        steps = [{"idx": 0, "kind": "reference", "key": "lens_modulation_optimizer", "property": "0xD1A3", "wire": 2, "file": 0},
                 {"idx": 1, "kind": "write", "key": "lens_modulation_optimizer", "property": "0xD1A3", "wire": 1, "file": 1,
                  "prev_file": 0, "rc": "0x2001", "read": 1, "outcome": "matched"},
                 {"idx": 2, "kind": "write", "key": "lens_modulation_optimizer", "property": "0xD1A3", "wire": 2, "file": 2,
                  "prev_file": 1, "rc": "0x2001", "read": 2, "outcome": "matched"}]
        guessed, _ = sm.analyze(files, steps, {"bank": 7, "bank_count": 7})
        self.assertEqual(guessed["checksum"]["status"], "ambiguous")
        # Unable to tell the two apart, the run puts the field on the checksum, which lies so far before C7's
        # record that the same distance before C1's is outside the file: there is no C1 position to give.
        f = guessed["fields"]["lens_modulation_optimizer"]
        self.assertEqual((f["offset"], f["relative"]), ("0x108", "-0x10EF8"))
        self.assertNotIn("c1_offset", f)
        self.assertNotIn("0x-", json.dumps(guessed))
        told, _ = sm.analyze(files, steps, {"bank": 7, "bank_count": 7}, checksum_offset=0x108)
        self.assertEqual(told["checksum"]["status"], "given")
        self.assertEqual(told["checksum"]["transitions_fitted"], 2)
        f = told["fields"]["lens_modulation_optimizer"]
        self.assertEqual((f["offset"], f["relative"]), ("0x10FB9", "-0x47"))
        self.assertEqual([v["stored"] for v in f["values"]], ["00", "01"])
        self.assertNotIn("changed_with_field", f)
        wrong, _ = sm.analyze(files, steps, {"bank": 7, "bank_count": 7}, checksum_offset=0x200)
        self.assertEqual(wrong["checksum"]["status"], "given, but it doesn't fit this run's changes")
        self.assertNotIn("0x-", json.dumps(wrong))

    def test_fit_linear(self):
        self.assertEqual(sm.fit_linear([(-2, 0), (0, 4), (4, 12)]), (2.0, 4.0))
        self.assertIsNone(sm.fit_linear([(0, 0), (1, 6), (2, 5)]))


    def test_a_run_another_program_collected_names_it_and_how_it_reached_the_camera(self):
        _, run_dir, own = run_map(sweep="quick", no_check_bank=True)
        files, steps, meta = load_run(run_dir)
        self.assertNotIn("collected_by", own)
        self.assertNotIn("transport", own)
        self.assertIn("via bankprobe", own["method"])
        theirs, _ = sm.analyze(files, steps, {**meta, "tool": "desktop-mapper", "tool_version": "0.1.0",
                                              "transport": "WPD", "simulated": False})
        self.assertEqual(theirs["tool"], "settings_mapper.py")
        self.assertEqual(theirs["collected_by"], {"tool": "desktop-mapper", "tool_version": "0.1.0"})
        self.assertEqual((theirs["transport"], theirs["simulated"]), ("WPD", False))
        self.assertNotIn("bankprobe", theirs["method"])
        self.assertEqual(sm.profile_schema_errors(theirs), [])
        self.assertEqual(theirs["fields"], own["fields"])

    def test_a_run_that_tested_toning_carries_the_findings_and_never_the_simulation_it_read(self):
        _, run_dir, own = run_map(sweep="quick", no_check_bank=True)
        files, steps, meta = load_run(run_dir)
        self.assertNotIn("toning_tests", own)
        self.assertNotIn("live_film_simulation", own)
        test = {"property": "0xD193", "key": "mono_wc", "A": "refused", "B": "skipped",
                "B_reason": "the driver owns the session, so this tool can't open a new one", "C": "mapped",
                "C_reason": None, "finding": "evidence supporting the override, pending repeatability"}
        live = {"property": "0xD001", "at_check": 1, "before": 1, "before_rc": "0x2001", "after_counting_banks": 1,
                "state": "put back", "not_written_because": None}
        theirs, _ = sm.analyze(files, steps, {**meta, "tool": "desktop-mapper", "tool_version": "0.1.0",
                                              "transport": "WPD", "simulated": False,
                                              "toning_tests": [{**test, "live": 12}], "live_film_simulation": live})
        self.assertEqual(theirs["toning_tests"], [test])
        self.assertEqual(theirs["live_film_simulation"], {"state": "put back", "not_written_because": None})
        self.assertEqual(sm.profile_schema_errors(theirs), [])


class ProfileSchema(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import jsonschema  # only these tests need it; the mapper itself uses the standard library
        with open(os.path.join(HERE, "settings-profile.schema.json")) as f:
            cls.schema = json.load(f)
        jsonschema.Draft202012Validator.check_schema(cls.schema)
        cls.validator = jsonschema.Draft202012Validator(cls.schema, format_checker=jsonschema.FormatChecker())
        _, cls.run_dir, cls.profile = run_map()

    def errors(self, profile):
        return [(list(e.absolute_path), e.message) for e in self.validator.iter_errors(profile)]

    def test_profiles_the_mapper_writes_pass(self):
        grain_off = fc.FakeXT50()
        grain_off.banks[7]["props"][0xD195] = 6
        grain_off.initial_banks = copy.deepcopy(grain_off.banks)
        profiles = {"standard": self.profile,
                    "quick, no check bank": run_map(sweep="quick", no_check_bank=True)[2],
                    "grain skipped": run_map(grain_off, props="name,grain", no_check_bank=True)[2],
                    "checksum given": run_map(props="lens_modulation_optimizer", no_check_bank=True,
                                              checksum_offset=0x108)[2],
                    "ISO set by hand": sm.analyze(*with_iso_set_by_hand(*load_run(self.run_dir)[:2], [("200", 6)]),
                                                  load_run(self.run_dir)[2])[0],
                    "nothing written": sm.analyze([b"FUJIFILMX-BACKUP"], [{"idx": 0, "kind": "baseline", "file": 0}],
                                                  {})[0]}
        for name, profile in profiles.items():
            self.assertEqual(self.errors(profile), [], name)

    def test_every_swept_setting_has_a_field_name(self):
        self.assertEqual(set(self.schema["properties"]["fields"]["propertyNames"]["enum"]), set(sm.SWEEP_BY_KEY))

    def test_another_client_may_add_its_transport_and_say_the_camera_was_simulated(self):
        profile = {**self.profile, "transport": "ImageCaptureCore", "simulated": True}
        self.assertEqual(self.errors(profile), [])
        self.assertNotEqual(self.errors({**profile, "simulated": "yes"}), [])

    def test_another_client_may_add_iso_set_by_hand(self):
        sharpness = self.profile["fields"]["sharpness"]
        place = {k: sharpness[k] for k in ("offset", "relative", "c1_offset", "relative_to_name", "width") if k in sharpness}
        iso = {"status": "mapped", **place,
               "values": [{"label": "L 64", "stored": "0c"}, {"label": "AUTO1", "stored": "01"}],
               "not_offered": ["L 125"]}
        profile = {**self.profile, "by_hand": {"iso": iso}}
        self.assertEqual(self.errors(profile), [])
        self.assertEqual(self.errors({**self.profile, "by_hand": {"iso": {"status": "no change found in the file"}}}), [])
        self.assertNotEqual(self.errors({**profile, "by_hand": {"iso": {"status": "mapped"}}}), [])
        self.assertNotEqual(self.errors({**profile, "by_hand": {"shutter_speed": iso}}), [])
        leaks = {"the bank's original": {**iso, "original": "0c"},
                 "a value with a wire code": {**iso, "values": [{"label": "L 64", "stored": "0c", "wire": "0x15"}]}}
        for name, leak in leaks.items():
            self.assertNotEqual(self.errors({**profile, "by_hand": {"iso": leak}}), [], name)
        unlabelled = {**iso, "values": [{"stored": "0c"}]}
        self.assertNotEqual(self.errors({**profile, "by_hand": {"iso": unlabelled}}), [])

    def test_what_a_profile_never_carries_is_refused(self):
        def changed(edit):
            profile = copy.deepcopy(self.profile)
            edit(profile)
            return profile

        leaks = {
            "a serial": lambda p: p.update(serial=fc.FAKE_SERIAL),
            "a serial with the camera": lambda p: p["camera"].update(serial=fc.FAKE_SERIAL),
            "the bank's name": lambda p: p["run"].update(bank_name=fc.ORIGINAL_NAME),
            "an original value": lambda p: p["fields"]["sharpness"].update(original="0x0"),
            "the checksum constant": lambda p: p["checksum"]["full_sum_constant"].update(constant="0x%X" % fc.K),
            "bytes outside a field": lambda p: p["residue"].update(bytes="00ff"),
            "a written value's file": lambda p: p["fields"]["sharpness"]["values"][0].update(file="46554a49"),
        }
        for name, edit in leaks.items():
            self.assertNotEqual(self.errors(changed(edit)), [], name)



class Compare(unittest.TestCase):
    """compare reads a saved profile, such as another client's, and writes nothing beside it."""

    @classmethod
    def setUpClass(cls):
        cls.shipped = os.path.join(HERE, "expectations", "x100vi-fw110.dialin.json")
        _, _, profile = run_map()
        cls.profile = {**profile, "transport": "ImageCaptureCore", "simulated": False}

    def compare(self, profile, *expect):
        directory = tempfile.mkdtemp()
        path = os.path.join(directory, "profile.json")
        with open(path, "w") as f:
            json.dump(profile, f)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            status = sm.main([*(expect or ("--expect", self.shipped)), "compare", path])
        return status, out.getvalue(), os.listdir(directory)

    def test_a_profile_that_matches_exits_zero_and_writes_nothing(self):
        status, text, files = self.compare(self.profile)
        self.assertEqual(status, 0)
        self.assertIn("22 same, 0 different, 0 not measured", text)
        self.assertEqual(files, ["profile.json"])

    def test_a_different_layout_exits_one(self):
        profile = copy.deepcopy(self.profile)
        profile["layout"]["stride_measured"] = "0x100"
        status, text, _ = self.compare(profile)
        self.assertEqual(status, 1)
        self.assertIn("21 same, 1 different, 0 not measured", text)

    def test_a_simulated_camera_is_named(self):
        status, text, _ = self.compare({**self.profile, "simulated": True})
        self.assertEqual(status, 0)
        self.assertIn("simulated: it describes no body", text)

    def test_a_profile_the_schema_refuses_is_not_compared(self):
        with self.assertRaises(SystemExit) as raised:
            self.compare({**self.profile, "serial": fc.FAKE_SERIAL})
        self.assertIn("doesn't match settings-profile.schema.json", str(raised.exception.code))

    def test_compare_needs_a_published_layout(self):
        with self.assertRaises(SystemExit) as raised:
            self.compare(self.profile, "--timeout", "5000")
        self.assertIn("needs --expect", str(raised.exception.code))

class ShippedExpectations(unittest.TestCase):
    """tools/expectations/x-t50-fw132.json against the published X-T50 package it restates."""

    PACKAGE = os.path.join(os.path.dirname(HERE), "evidence", "xt50-20261116-settings-mapper")

    @classmethod
    def setUpClass(cls):
        cls.expected = sm.load_expectations(os.path.join(HERE, "expectations", "x-t50-fw132.json"))

    def rows(self, name):
        with open(os.path.join(self.PACKAGE, name)) as f:
            return [json.loads(line) for line in f]

    def test_every_field_is_a_swept_bank_setting(self):
        self.assertEqual(self.expected["body"], "X-T50 fw 1.32")
        for code in self.expected["c1_fields"]:
            self.assertIn(int(code, 16), sm.SWEEP_BY_CODE, code)

    def test_iso_is_at_chapter_12s_place_in_c1s_record(self):
        # docs/12-settings-file.md: the name is at +0x1EA from the record's start and ISO's code at +0xA2.
        record_start = int(self.expected["c1_name_offset"], 16) - 0x1EA
        self.assertEqual(int(self.expected["c1_by_hand"]["iso"], 16), record_start + 0xA2)
        self.assertNotIn(self.expected["c1_by_hand"]["iso"], self.expected["c1_fields"].values())

    def test_every_download_has_the_file_size(self):
        self.assertEqual({row["bytes"] for row in self.rows("downloads.jsonl")}, {self.expected["file_size"]})

    def test_each_c1_offset_moved_one_stride_per_bank_later_when_c7_was_written(self):
        # The package's bank bytes are C6's and C7's; C7's position is C1's plus six strides.
        stride = int(self.expected["stride"], 16)
        changed = {(row["to"]["run"], row["to"]["download"]): {int(b["offset"], 16) for b in row["bankSettingBytes"]
                                                               if b["bank"] == 7}
                   for row in self.rows("changes.jsonl")}
        for code, c1 in self.expected["c1_fields"].items():
            writes = [s for s in self.rows("steps.jsonl") if s["kind"] == "write" and s["property"] == code
                      and s.get("download") is not None]
            self.assertTrue(writes, code)
            c7 = int(c1, 16) + 6 * stride
            self.assertTrue(any(c7 in changed[(s["run"], s["download"])] for s in writes), code)


if __name__ == "__main__":
    unittest.main()
