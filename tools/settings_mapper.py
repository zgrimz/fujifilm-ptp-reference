#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""
settings_mapper.py — find where a Fujifilm body keeps each custom-bank setting inside its settings
backup file (FUJIFILMX-BACKUP), by writing one setting at a time over USB and comparing the file.

The file is the one a Bluetooth restore uploads, so its layout, value codes and checksum are what a
wireless recipe writer needs. This tool learns them over USB only: it never uploads a settings file,
never uses Bluetooth, and restores the bank it writes. It works from public sources and the camera's
own answers; the swept values come from fujifilm-ptp-reference's X-T50 measurements.

Bodies: `map` refuses the four the record finds no bank path on (X-T20, X-T3, X-T30, X-Pro3; record
docs/07-cameras.md#summary) and suggests `survey` instead. Any other body must first pass the record's
new-body walk (docs/08-methods.md#minimum-evidence-for-a-new-body): the bank selector reads, each bank
selected from C1 up until one is refused reads back as selected and answers every bank property, and
the selector goes back. A property answered DeviceProp Not Supported (0x200A) is one the body lacks: the
sweep skips it, the bank backups record it as null, and bankprobe's restore leaves it out. The swept
values stay the X-T50's, so another body's refusals are recorded for `analyze` to report. This script
has mapped only an X-T50.

Built on bankprobe.py, beside it in tools/: its transport, bank snapshots, write checks and bank
restore are used unchanged.

Requirements:  python3 (3.11+), `pip install pyusb`, libusb (`brew install libusb` on macOS).
Camera:        USB connection setting = USB RAW CONV./BACKUP RESTORE; auto power off = OFF.
macOS:         quit Image Capture, Photos and X RAW Studio first.

Commands
  selftest                       run a full map against a simulated camera (no camera needed)
  survey                         read-only: model, firmware, and the settings file downloaded three
                                 times (header, size, bytes that change on their own)
  map [--bank N]                 check the body, write each setting to bank N (default: the camera's
                                 last bank), download the file after each write, restore the bank,
                                 and build a profile (offsets, codes, checksum); it also writes a
                                 name once into the check bank (default: the bank below N; none with
                                 --no-check-bank or on a one-bank body)
  analyze RUN_DIR                rebuild the profile from a saved run (no camera)
  compare PROFILE                compare a profile.json, from this tool or another client, with the
                                 layout --expect names; writes nothing (no camera; needs jsonschema)

  --expect FILE                  compare the result with a published layout that records its source,
                                 such as tools/expectations/x100vi-fw110.dialin.json (dialin-tools'
                                 X100VI)

Before connecting your camera
  Connecting third-party software might void your camera's warranty. `map` writes bank N many
  times; use a bank you can spare. Set that bank's ISO to the body's DR400 floor or higher first
  (docs/04-custom-slots.md#iso-gating); `map` says which. Every run directory holds raw settings
  files, which contain the body's serial number in cleartext: keep settings-mapper-runs/ private.
  Only profile.json is meant for sharing, and only after you have read it.
"""

import argparse
import collections
import copy
import datetime as _dt
import json
import os
import struct
import sys
import time

sys.dont_write_bytecode = True  # importing bankprobe must not leave __pycache__ in the reference checkout

TOOL_VERSION = "0.1"
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import bankprobe as bp  # noqa: E402

OP_GET_OBJECT_INFO = 0x1008
OP_GET_OBJECT = 0x1009
MAGIC = b"FUJIFILMX-BACKUP"
OBJECT_SCRUBBED_OPS = {"0x%04X" % OP_GET_OBJECT_INFO, "0x%04X" % OP_GET_OBJECT}

# Wire values a bank setting is swept through. "standard" values are the X-T50 fw 1.32 sets in
# fujifilm-ptp-reference docs/03-encodings.md; other bodies may refuse some of them, which the run
# records rather than treats as an error.
TENTHS = {0xD19D, 0xD19E, 0xD19F, 0xD1A0, 0xD1A2, 0xD193, 0xD194}  # wire = menu value x 10
NR_MENU = {0x8000: -4, 0x7000: -3, 0x4000: -2, 0x3000: -1, 0x2000: 0, 0x1000: 1, 0x0000: 2, 0x6000: 3, 0x5000: 4}
WB_MODES = [0x0002, 0x0004, 0x0006, 0x0008, 0x8001, 0x8002, 0x8003, 0x8006, 0x8007, 0x8008, 0x8009,
            0x800A, 0x8020, 0x8021]
WB_NAMES = {0x0002: "Auto", 0x0004: "Daylight", 0x0006: "Incandescent", 0x0008: "Underwater",
            0x8001: "Fluorescent 1", 0x8002: "Fluorescent 2", 0x8003: "Fluorescent 3", 0x8006: "Shade",
            0x8007: "Color temperature", 0x8008: "Custom 1", 0x8009: "Custom 2", 0x800A: "Custom 3",
            0x8020: "Auto White Priority", 0x8021: "Auto Ambience Priority"}
SIM_PROVIA = 0x01
SIM_ACROS = 0x0C
LABELS = {  # meanings from fujifilm-ptp-reference docs/03-encodings.md, for reading the profile
    0xD192: bp.FILM_SIMS, 0xD199: WB_NAMES,
    0xD18E: {1: "S 3:2", 4: "M 3:2", 7: "L 3:2", 8: "L 16:9", 9: "L 1:1"},
    0xD18F: {1: "RAW", 2: "FINE", 3: "NORMAL", 4: "FINE+RAW", 5: "NORMAL+RAW"},
    0xD190: {100: "DR100", 200: "DR200", 400: "DR400", 0xFFFF: "Auto"},
    0xD191: {0: "Off", 1: "Weak", 2: "Strong", 0x8000: "Auto"},
    0xD195: {1: "Off", 2: "Weak, Small", 3: "Strong, Small", 4: "Weak, Large", 5: "Strong, Large"},
    0xD196: {1: "Off", 2: "Weak", 3: "Strong"}, 0xD197: {1: "Off", 2: "Weak", 3: "Strong"},
    0xD198: {1: "Off", 2: "Weak", 3: "Strong"},
    0xD1A3: {1: "On", 2: "Off"}, 0xD1A4: {1: "sRGB", 2: "Adobe RGB"},
}


class Sweep:
    def __init__(self, code, key, standard, quick=None, pre=None, full=None):
        self.code, self.key = code, key
        self.standard = [v & 0xFFFF for v in standard]
        self.quick = [v & 0xFFFF for v in (quick if quick is not None else standard)]
        self.full = [v & 0xFFFF for v in (full if full is not None else standard)]
        # Settings the sweep needs first: Color is refused on monochrome simulations, toning on colour
        # ones, Kelvin outside the Kelvin mode, and the tones while D-Range Priority is on.
        self.pre = pre or {}


def _steps(lo, hi, step):
    return list(range(lo, hi + 1, step))


SWEEPS = [
    Sweep(0xD192, "film_simulation", _steps(1, 20, 1), [1, 2, 11, 12, 20]),
    Sweep(0xD18E, "image_size", [1, 4, 7, 8, 9], [1, 7]),
    Sweep(0xD18F, "image_quality", [1, 2, 3, 4, 5], [2, 4]),
    Sweep(0xD191, "d_range_priority", [0, 1, 2, 0x8000], [0, 2]),
    Sweep(0xD190, "dynamic_range", [100, 200, 400, 0xFFFF], [100, 0xFFFF], {0xD191: 0}),
    Sweep(0xD19D, "highlight", _steps(-20, 40, 5), [-20, 0, 40], {0xD191: 0}),
    Sweep(0xD19E, "shadow", _steps(-20, 40, 5), [-20, 0, 40], {0xD191: 0}),
    Sweep(0xD19F, "color", _steps(-40, 40, 10), [-40, -10, 0, 10, 40], {0xD192: SIM_PROVIA}),
    Sweep(0xD1A0, "sharpness", _steps(-40, 40, 10), [-40, 0, 40]),
    Sweep(0xD1A2, "clarity", _steps(-50, 50, 10), [-50, 0, 50]),
    Sweep(0xD1A1, "high_iso_nr", list(NR_MENU), [0x8000, 0x2000, 0x5000]),
    Sweep(0xD196, "color_chrome", [1, 2, 3]),
    Sweep(0xD197, "color_chrome_fx_blue", [1, 2, 3]),
    Sweep(0xD198, "smooth_skin", [1, 2, 3]),
    Sweep(0xD195, "grain", [2, 3, 4, 5, 1], [2, 5, 1]),
    Sweep(0xD199, "white_balance", WB_MODES, [0x0002, 0x0004, 0x8007, 0x8020]),
    # Full: the X-T50 manual's 2500-10000 K in 10 K steps.
    Sweep(0xD19C, "kelvin", [2500, 3000, 5300, 6500, 10000], [2500, 10000], {0xD199: 0x8007},
          full=_steps(2500, 10000, 10)),
    Sweep(0xD19A, "wb_shift_red", _steps(-9, 9, 1), [-9, 0, 9], {0xD199: 0x0002}),
    Sweep(0xD19B, "wb_shift_blue", _steps(-9, 9, 1), [-9, 0, 9], {0xD199: 0x0002}),
    # Full: the X-T50's measured toning grid, every 10 from -180 to +180.
    Sweep(0xD193, "mono_wc", [-180, -100, -10, 0, 10, 100, 180], [-180, 0, 180], {0xD192: SIM_ACROS},
          full=_steps(-180, 180, 10)),
    Sweep(0xD194, "mono_mg", [-180, -100, -10, 0, 10, 100, 180], [-180, 0, 180], {0xD192: SIM_ACROS},
          full=_steps(-180, 180, 10)),
    Sweep(0xD1A3, "lens_modulation_optimizer", [1, 2]),
    Sweep(0xD1A4, "color_space", [1, 2]),
]
SWEEP_BY_KEY = {s.key: s for s in SWEEPS}
SWEEP_BY_CODE = {s.code: s for s in SWEEPS}
# What a run's meta records of one toning setting's tests, as the profile carries them.
TONING_TEST_KEYS = ("property", "key", "A", "B", "B_reason", "C", "C_reason", "finding")
SPECIAL_KEYS = ["name", "wb_shift_entries"]
NAME_PROBES = ["MAPPER-A", "MAPPERLENGTHPROBE12345678"]  # synthetic; the 25-character one tests the window
CHECK_NAME = "MAPPERCHECK-B"

# ----------------------------------------------------------------------------------------------
# Bodies: which the map refuses, and each one's DR400 floor
# ----------------------------------------------------------------------------------------------

NOT_SUPPORTED = bp.NOT_SUPPORTED  # 0x200A, DeviceProp Not Supported
MOST_BANKS = 10  # how far the bank count looks

# Bodies whose bank protocol fujifilm-ptp-reference finds no working path for, so a map would only collect
# refusals: the X-T20 answers 0x200A to every bank read, the X-T3 fails every select, the X-T30 fails the first,
# and the X-Pro3's tested path fails at fw 2.00 (docs/07-cameras.md#summary). Fuji Cookbook refuses the same four.
NO_BANK_PATH = ["X-T20", "X-T3", "X-T30", "X-Pro3"]

# The lowest bank ISO at which each body takes DR400, which is also D-Range Priority Strong's: the manuals'
# floors in docs/04-custom-slots.md#iso-gating. Only the X-T50's is measured over USB.
DYNAMIC_RANGE_400 = {
    "X-T20": 800, "X-H1": 800,
    "X-T3": 640, "X-T30": 640, "X-Pro3": 640, "X100V": 640, "X-S10": 640, "X-T30 II": 640, "X-S20": 640,
    "X-M5": 640,
    "X-T5": 500, "X-H2": 500, "X-T50": 500, "X100VI": 500, "X-E5": 500,
    "GFX100S": 400,
    "GFX100 II": 320, "GFX100RF": 320,
}
SURVEY_INSTEAD = "Run `settings_mapper.py survey` instead: it reads the settings file and changes nothing."


def model_key(model):
    """A model as GetDeviceInfo may report it, without a FUJIFILM prefix, spaces, hyphens or case, so that
    "X-T30 II" and "X-T30" stay apart."""
    upper = model.strip().upper()
    if upper.startswith("FUJIFILM"):
        upper = upper[len("FUJIFILM"):]
    return upper.replace(" ", "").replace("-", "")


def has_no_bank_path(model):
    return any(model_key(listed) == model_key(model) for listed in NO_BANK_PATH)


def dynamic_range_400_iso(model):
    """The lowest bank ISO at which the body takes every Dynamic Range value, when the record's table lists it."""
    return next((iso for listed, iso in DYNAMIC_RANGE_400.items() if model_key(listed) == model_key(model)), None)


def iso_floor_text(model):
    iso = dynamic_range_400_iso(model)
    return "four times the camera's base ISO" if iso is None else str(iso)


class NotMappable(bp.PTPError):
    """The map won't write to this body: the record finds no bank path on it, or it failed the new-body walk."""


# ----------------------------------------------------------------------------------------------
# Small helpers
# ----------------------------------------------------------------------------------------------

def hx(n):
    return None if n is None else "0x%X" % n


def rel(n):
    return None if n is None else ("+" if n >= 0 else "-") + "0x%X" % abs(n)


def u16(buf, off):
    return struct.unpack_from("<H", buf, off)[0]


def u32(buf, off):
    return struct.unpack_from("<I", buf, off)[0]


def menu_value(code, wire):
    """The setting as the camera's menu shows it, or None for enumerations."""
    if code == 0xD1A1:
        return NR_MENU.get(wire)
    if code in TENTHS:
        return bp.s16(wire) / 10
    if code in (0xD19A, 0xD19B):
        return bp.s16(wire)
    if code == 0xD19C:
        return wire
    return None


def ranges(offsets):
    """[[start, end), ...] as hex strings, for a sorted list of offsets."""
    out = []
    for o in sorted(offsets):
        if out and o == out[-1][1]:
            out[-1][1] = o + 1
        else:
            out.append([o, o + 1])
    return [[hx(a), hx(b)] for a, b in out]


def changed_offsets(a, b):
    n = min(len(a), len(b))
    out = []
    chunk = 256
    for s in range(0, n, chunk):
        if a[s:s + chunk] != b[s:s + chunk]:
            e = min(s + chunk, n)
            out.extend(i for i in range(s, e) if a[i] != b[i])
    out.extend(range(n, max(len(a), len(b))))
    return out


def parse_header(blob):
    """Header fields that are safe to report. The identity string at 0x34 is never read."""
    h = {"size": len(blob), "magic_ok": blob[:16] == MAGIC}
    if len(blob) >= 0xA4:
        h["version"] = blob[0x10:0x14].decode("ascii", "replace")
        model = blob[0x14:0x34].split(b"\x00", 1)[0]
        h["model_field"] = "".join(chr(c) for c in model if 0x20 <= c < 0x7F)
        start, length = u32(blob, 0x98), u32(blob, 0xA0)
        h["payload_start"], h["payload_length"] = start, length
        h["header_consistent"] = start + length == len(blob)
    return h


# ----------------------------------------------------------------------------------------------
# Transport additions: the settings file and fresh sessions
# ----------------------------------------------------------------------------------------------

def scrub_log(cam):
    """bankprobe logs every data phase in hex; a settings file carries the serial number, so never keep it."""
    for entry in cam.log:
        if entry.get("op") in OBJECT_SCRUBBED_OPS and "data_in" in entry and not str(entry["data_in"]).startswith("("):
            entry["data_in"] = "(%d bytes, settings data not logged)" % (len(entry["data_in"]) // 2)


def fetch_settings_file(cam):
    rc, info, _ = cam.transact(OP_GET_OBJECT_INFO, [0])
    scrub_log(cam)
    if rc != 0x2001 or info is None or len(info) < 12:
        raise bp.PTPError("GetObjectInfo(0) failed: %s. Is the camera in USB RAW CONV./BACKUP RESTORE mode?" % bp.rc_name(rc))
    meta = {"object_format": struct.unpack_from("<H", info, 4)[0], "object_size": u32(info, 8)}
    rc, blob, _ = cam.transact(OP_GET_OBJECT, [0])
    scrub_log(cam)
    if rc != 0x2001 or blob is None:
        raise bp.PTPError("GetObject(0) failed: %s" % bp.rc_name(rc))
    meta["size_matches_object_info"] = len(blob) == meta["object_size"]
    return bytes(blob), meta


def fresh_session(cam, mode):
    """Separate property writes from the next download.

    grawji reports 0x200F when GetObject and SendObject share one session; whether property writes and
    GetObject may share one is untested, so the default closes and reopens the PTP session while keeping
    the USB interface claimed. Releasing the interface ("reconnect") lets macOS's camera daemon claim it.
    """
    if mode == "same":
        return
    prior = ((cam.info or {}).get("model"), (cam.info or {}).get("device_version"))
    if mode == "session":
        try:
            cam.transact(bp.OP_CLOSE_SESSION)
        except bp.PTPError:
            pass
        cam.start_session()
    else:
        cam.close(graceful=True)
        last = None
        for _ in range(20):
            try:
                cam.open()
                cam.start_session()
                break
            except bp.PTPError as e:
                last = e
                time.sleep(0.5)
        else:
            raise bp.PTPError("the camera did not come back after a reconnect: %s" % last)
    if ((cam.info or {}).get("model"), (cam.info or {}).get("device_version")) != prior:
        cam.write_uncertain = True
        raise bp.PTPError("camera identity or firmware changed across a new session; stopping")
    if cam.experiment is not None and cam.selected_bank is not None:
        rc, _ = cam.select_bank(cam.selected_bank)
        if rc != 0x2001:
            raise bp.PTPError("reselecting bank %d after a new session was refused" % cam.selected_bank)


# ----------------------------------------------------------------------------------------------
# The body's banks: the new-body walk
# ----------------------------------------------------------------------------------------------

def walk(cam):
    """Refuse a body the record rules out, then walk its banks as Fuji Cookbook does before writing to a body it
    has no trusted entry for (docs/08-methods.md#minimum-evidence-for-a-new-body). The selector must read; C1, C2
    and so on are selected until one is refused, each must read back as selected, and each must answer every
    bank property with a value or with 0x200A, which means the body lacks it; then the selector goes back.
    Writes nothing but the selector. Returns the number of banks."""
    model = cam.info["model"]
    if has_no_bank_path(model):
        raise NotMappable("this camera reports itself as the %s. The record finds no bank path on it over USB "
                          "(docs/07-cameras.md#summary), so the map won't write to it. %s" % (model, SURVEY_INSTEAD))
    rc, _ = cam.get_u16(bp.BANK_SELECT)
    if rc == NOT_SUPPORTED:
        raise NotMappable("the camera answers %s for the bank selector: it has no custom banks over USB. %s"
                          % (bp.rc_name(rc), SURVEY_INSTEAD))
    banks = 0
    with bp.preserve_selector(cam):
        for k in range(1, MOST_BANKS + 1):
            rc, _ = cam.select_bank(k)  # raises when the selector doesn't read back as k
            if rc != 0x2001:
                break
            banks = k
            for code in bp.BANK_PROPS:
                rc, value = cam.get_u16(code)
                if value is None and rc != NOT_SUPPORTED:
                    raise NotMappable("the camera didn't answer for 0x%04X in C%d (%s), so the map won't write to "
                                      "it. %s" % (code, k, bp.rc_name(rc), SURVEY_INSTEAD))
    if banks == 0:
        raise NotMappable("the camera didn't let the map select any of its custom banks. %s" % SURVEY_INSTEAD)
    return banks


def default_banks(args, bank_count):
    """The bank to map, the camera's last unless --bank names one, and the check bank: --check-bank, or the bank
    below, or C2 when the bank is C1; none with --no-check-bank or on a one-bank body."""
    bank = args.bank if args.bank is not None else bank_count
    if args.no_check_bank:
        return bank, None
    if args.check_bank is not None:
        return bank, args.check_bank
    if bank > 1:
        return bank, bank - 1
    return bank, 2 if bank_count > 1 else None


# ----------------------------------------------------------------------------------------------
# A run: downloads, steps, and the sweeps
# ----------------------------------------------------------------------------------------------

class Run:
    def __init__(self, cam, run_dir, session_mode, out=print):
        self.cam, self.run_dir, self.session_mode, self.out = cam, run_dir, session_mode, out
        self.files, self.file_meta, self.steps = [], [], []
        os.makedirs(os.path.join(run_dir, "raw"), exist_ok=True)

    def download(self, purpose, fresh=True):
        if fresh:
            fresh_session(self.cam, self.session_mode)
        blob, meta = fetch_settings_file(self.cam)
        fid = len(self.files)
        self.files.append(blob)
        with open(os.path.join(self.run_dir, "raw", "%04d.bin" % fid), "wb") as f:
            f.write(blob)
        meta = {"id": fid, "purpose": purpose, "size": len(blob), **meta}
        self.file_meta.append(meta)
        if not blob.startswith(MAGIC):
            self.out("    ! file %d doesn't start with FUJIFILMX-BACKUP" % fid)
        return fid

    def record(self, **kw):
        kw["idx"] = len(self.steps)
        self.steps.append(kw)
        return kw

    def save(self, meta):
        with open(os.path.join(self.run_dir, "steps.json"), "w") as f:
            json.dump({"meta": meta, "files": self.file_meta, "steps": self.steps}, f, indent=1)


def write_row(cam, code, value):
    row = cam.write_verify(code, value & 0xFFFF)
    return {"rc": hx(row["rc"]), "read": row["read"], "outcome": row["outcome"], "ok": row["ok"]}


def restore_or_stop(cam, exp, bank):
    result = bp.restore_bank(cam, copy.deepcopy(exp.banks[bank]))
    if not result["exact"]:
        raise bp.PTPError("bank C%d didn't restore exactly after a sweep; stopping (cleanup will retry)" % bank)


def run_sweep(run, exp, bank, sw, values):
    cam = run.cam
    run.out("\n== %s (0x%04X): %d values" % (sw.key, sw.code, len(values)))
    if sw.code == 0xD195 and exp.banks[bank]["props"][0xD195] in (6, 7):
        run.record(kind="skip", property=hx(sw.code), key=sw.key,
                   reason="the bank's grain is Off with a remembered size, which bankprobe can't restore exactly; "
                          "set the bank's grain to any On value in the camera menu to map grain")
        run.out("   skipped: bank grain is Off with a remembered size")
        return
    pre = {}
    for pc, pv in sw.pre.items():
        row = write_row(cam, pc, pv)
        pre[hx(pc)] = {"wire": pv, **row}
        if not row["ok"]:
            run.record(kind="skip", property=hx(sw.code), key=sw.key, reason="precondition refused", preconditions=pre)
            restore_or_stop(cam, exp, bank)
            return
    rc, original = cam.get_u16(sw.code)
    if original is None:
        run.record(kind="skip", property=hx(sw.code), key=sw.key, reason="value unreadable: %s" % bp.rc_name(rc))
        restore_or_stop(cam, exp, bank)
        return
    last = run.download("reference %s" % sw.key)
    run.record(kind="reference", property=hx(sw.code), key=sw.key, wire=original, file=last, preconditions=pre)
    for v in values:
        row = write_row(cam, sw.code, v)
        fid = None
        if row["rc"] == "0x2001":
            fid = run.download("%s %s" % (sw.key, hx(v)))
        run.record(kind="write", property=hx(sw.code), key=sw.key, wire=v, file=fid,
                   prev_file=last if fid is not None else None, **row)
        if fid is not None:
            last = fid
        if cam.write_uncertain:
            raise bp.PTPError("a write's delivery is unknown; stopping")
    # Put back the value this state held, so dormant values (Kelvin outside Kelvin mode, toning on a
    # colour simulation, another mode's WB shift) survive: bankprobe's restore can't reach them.
    rc, now = cam.get_u16(sw.code)
    if now != original:
        back = write_row(cam, sw.code, original)
        if not back["ok"]:
            raise bp.PTPError("couldn't put 0x%04X back to 0x%04X; stopping" % (sw.code, original))
    restore_or_stop(cam, exp, bank)


def run_wb_entries(run, exp, bank, modes):
    cam = run.cam
    run.out("\n== wb_shift_entries: %d modes" % len(modes))
    for mode in modes:
        row = write_row(cam, 0xD199, mode)
        if not row["ok"]:
            run.record(kind="skip", property="wb_shift_entries", mode=hx(mode), reason="mode refused", **row)
            continue
        for code in (0xD19A, 0xD19B):
            rc, current = cam.get_u16(code)
            if current is None:
                run.record(kind="skip", property=hx(code), mode=hx(mode), reason="shift unreadable")
                continue
            s = bp.s16(current)
            target = (s + 1 if s < 9 else s - 1) & 0xFFFF
            ref = run.download("wb entry ref %s %s" % (hx(mode), hx(code)))
            w = write_row(cam, code, target)
            fid = run.download("wb entry %s %s" % (hx(mode), hx(code))) if w["rc"] == "0x2001" else None
            run.record(kind="wb_entry", property=hx(code), mode=hx(mode), wire=target, file=fid,
                       prev_file=ref if fid is not None else None, ref=ref, **w)
            back = write_row(cam, code, current)
            if not back["ok"]:
                raise bp.PTPError("couldn't put the %s shift back under mode %s; stopping" % (hx(code), hx(mode)))
    restore_or_stop(cam, exp, bank)


def run_names(run, exp, bank):
    cam = run.cam
    run.out("\n== name: %d synthetic names" % len(NAME_PROBES))
    last = run.download("reference name")
    run.record(kind="reference", property="name", key="name", file=last)
    for text in NAME_PROBES:
        rc = cam.set_str(bp.BANK_NAME, text)
        outcome = exp.outcomes[-1]["outcome"] if exp.outcomes else None
        fid = run.download("name %d chars" % len(text)) if rc == 0x2001 else None
        run.record(kind="name", property="name", key="name", text=text, rc=hx(rc), outcome=outcome, file=fid,
                   prev_file=last if fid is not None else None)
        if fid is not None:
            last = fid
    restore_or_stop(cam, exp, bank)


def run_check_bank(run, exp, bank, other):
    cam = run.cam
    run.out("\n== stride check: a synthetic name in C%d" % other)
    rc, _ = cam.select_bank(other)
    if rc != 0x2001:
        run.record(kind="skip", property="check_name", bank=other, reason="selecting the check bank was refused")
        return
    ref = run.download("check bank ref")
    rc = cam.set_str(bp.BANK_NAME, CHECK_NAME)
    fid = run.download("check bank name") if rc == 0x2001 else None
    run.record(kind="check_name", property="name", bank=other, text=CHECK_NAME, rc=hx(rc), file=fid,
               prev_file=ref if fid is not None else None)
    restore_or_stop(cam, exp, other)
    rc, _ = cam.select_bank(bank)
    if rc != 0x2001:
        raise bp.PTPError("reselecting C%d after the stride check was refused" % bank)


# ----------------------------------------------------------------------------------------------
# Analysis (pure: files and steps in, profile out)
# ----------------------------------------------------------------------------------------------

def learn_volatile(files, steps):
    noop = [s for s in steps if s.get("kind") == "noop" and s.get("prev_file") is not None]
    vol, pairs = set(), 0
    for s in noop:
        vol.update(changed_offsets(files[s["prev_file"]], files[s["file"]]))
        pairs += 1
    return vol, pairs


def transitions(steps):
    return [s for s in steps if s.get("kind") in ("write", "wb_entry", "name", "check_name")
            and s.get("file") is not None and s.get("prev_file") is not None]


def group_of(t):
    return t.get("property")


def suspect_volatile(trans, diffs, vol):
    """Offsets that change under three or more different settings: unlearned volatile bytes or the checksum."""
    seen = collections.defaultdict(set)
    for t in trans:
        for i in diffs[t["idx"]]:
            if i not in vol:
                seen[i].add(group_of(t))
    return {i for i, groups in seen.items() if len(groups) >= 3}


def _fit_checksum(files, trans, diffs, excluded, candidates):
    usable = []
    for t in trans:
        d = [i for i in diffs[t["idx"]] if i not in excluded]
        if d:
            usable.append((t, d))
    size = min(len(f) for f in files)
    fits = []
    for c in candidates:
        if c + 2 > size:
            continue
        for width in (2, 4):
            tested, ok = 0, True
            for t, d in usable:
                old, new = files[t["prev_file"]], files[t["file"]]
                body = [i for i in d if not c <= i < c + width]
                if not body:
                    continue
                tested += 1
                if sum(new[i] - old[i] for i in body) & 0xFFFF != (u16(new, c) - u16(old, c)) & 0xFFFF:
                    ok = False
                    break
            if ok and tested:
                fits.append((c, width, tested))
    return usable, fits


def find_checksum(files, trans, diffs, vol):
    """Find a u16 that moves by exactly the byte-sum of every other change: the incremental rule a writer needs.

    Returns (result, extra_volatile): extra_volatile holds bytes that had to be treated as volatile for the fit.
    """
    passes = [("learned volatile bytes excluded", vol, None)]
    suspects = suspect_volatile(trans, diffs, vol)
    passes.append(("learned volatile bytes counted", set(), None))
    for c in sorted(suspects):
        passes.append(("suspected volatile bytes excluded", vol | (suspects - set(range(c, c + 4))), [c]))
    usable = []
    for label, excluded, only in passes:
        usable, _ = _fit_checksum(files, trans, diffs, excluded, [])
        if not usable:
            return {"status": "not determined", "reason": "no write changed the file"}, set()
        candidates = only if only is not None else sorted({i for _, d in usable for i in d})
        usable, fits = _fit_checksum(files, trans, diffs, excluded, candidates)
        if not fits:
            continue
        best = max(t for _, _, t in fits)
        offsets = sorted({c for c, _, t in fits if t == best})
        result = {"status": "found" if len(offsets) == 1 else "ambiguous",
                  "offsets": [hx(o) for o in offsets], "transitions_fitted": best,
                  "transitions_with_changes": len(usable), "fit": label,
                  "rule": "low u16 changes by the sum of (new - old) over every other changed byte, mod 65536"}
        extra = set()
        if len(offsets) == 1:
            c = offsets[0]
            high = sorted({i for t, d in usable for i in d if c + 2 <= i < c + 4})
            result["offset"] = hx(c)
            result["high_u16_changed"] = bool(high)
            result["width_fitted"] = sorted({w for o, w, t in fits if o == c and t == best})
            if only is not None:
                extra = suspects - set(range(c, c + 4))
                result["suspected_volatile"] = ranges(extra)
        return result, extra
    return {"status": "not found", "reason": "no u16 tracks the byte-sum of the other changes",
            "transitions_with_changes": len(usable)}, set()


def full_sum_check(files, c, vol, payload_start):
    """Whether one constant K makes stored = sum(payload outside exclusions) + K for every file."""
    out = {}
    window = set(range(c, c + 4))
    for name, excl in (("field_only", set()), ("field_and_volatile", vol)):
        ks = set()
        for f in files:
            drop = {i for i in (window | excl) if payload_start <= i < len(f)}
            s = sum(f[payload_start:]) - sum(f[i] for i in drop)
            ks.add((u16(f, c) - s) & 0xFFFF)
        out[name] = sorted(ks)
    return out


def fit_linear(points):
    """points: [(menu value, raw)]. Returns (a, b) when raw = a*menu + b holds exactly for all, else None."""
    pts = sorted(set(points))
    distinct = sorted({m for m, _ in pts})
    if len(distinct) < 2 or len({m for m, _ in pts}) != len(pts):
        return None
    (m1, r1), (m2, r2) = pts[0], pts[-1]
    a = (r2 - r1) / (m2 - m1)
    b = r1 - a * m1
    if all(abs(a * m + b - r) < 1e-9 for m, r in pts):
        return a, b
    return None


def describe_fit(fit, signed=False):
    a, b = fit
    fa = ("%g" % a)
    fb = ("%+g" % b)
    return "raw%s = %s * value %s" % (" (signed byte)" if signed else "", fa, fb)


def primary_span(counts):
    maxc = max(counts.values())
    core = {o for o, c in counts.items() if c == maxc}
    grown = set(core)
    changed = True
    while changed:
        changed = False
        for o in list(grown):
            for n in (o - 1, o + 1):
                if n in counts and n not in grown:
                    grown.add(n)
                    changed = True
    # Keep the contiguous run that holds the most changes.
    runs, cur = [], []
    for o in sorted(grown):
        if cur and o != cur[-1] + 1:
            runs.append(cur)
            cur = []
        cur.append(o)
    if cur:
        runs.append(cur)
    best = max(runs, key=lambda r: sum(counts[o] for o in r))
    return best[0], best[-1] + 1


def given_checksum(files, trans, diffs, vol, c):
    """Check a checksum offset learned from an earlier, larger run against this run's changes."""
    usable, fits = _fit_checksum(files, trans, diffs, vol, [c])
    tested = max((t for _, _, t in fits), default=0)
    result = {"status": "given", "offset": hx(c), "transitions_fitted": tested,
              "transitions_with_changes": len(usable),
              "rule": "low u16 changes by the sum of (new - old) over every other changed byte, mod 65536"}
    if usable and not fits:
        result["status"] = "given, but it doesn't fit this run's changes"
    return result


def hand_fields(files, steps, ignore, diffs, record_start, place):
    """Fields for settings another client recorded as set by hand, such as ISO, which has no bank property.

    Its run holds `unchanged` steps, a download pair across a reconnect with nothing set, whose changes are
    the reconnect's own; `by_hand` steps, a download pair around the operator setting `label` and saving it
    into the run's bank; and `not_offered` steps, a value the operator said the camera lacks. The field is
    the bytes the values changed in the bank's record, when the run knows where that is: on the X-T50 a byte
    outside the banks holds the same ISO code after nearly every saved change (docs/12-settings-file.md,
    "Fields"). The profile holds only the values set during the run, never the bank's original.
    """
    reconnect = set()
    for s in steps:
        if s.get("kind") == "unchanged" and s.get("prev_file") is not None:
            reconnect.update(changed_offsets(files[s["prev_file"]], files[s["file"]]))
    ignore = ignore | reconnect
    settings = collections.OrderedDict()
    for s in steps:
        if s.get("kind") in ("by_hand", "not_offered"):
            settings.setdefault(s["setting"], {"set": [], "not_offered": []})
            if s["kind"] == "by_hand":
                settings[s["setting"]]["set"].append(s)
            else:
                settings[s["setting"]]["not_offered"].append(s["label"])
    in_record = (lambda o: record_start <= o < record_start + 0x400) if record_start is not None else (lambda o: True)
    out = {}
    for setting, found in settings.items():
        counts = collections.Counter()
        changed_in = collections.defaultdict(set)
        for s in found["set"]:
            for i in diffs.get(s["idx"]) or changed_offsets(files[s["prev_file"]], files[s["file"]]):
                if i not in ignore:
                    counts[i] += 1
                    changed_in[i].add(s["idx"])
        own = collections.Counter({o: n for o, n in counts.items() if in_record(o)})
        if not own:
            entry = {"status": "no change found in the file"}
        else:
            start, end = primary_span(own)
            field_steps = set().union(*(changed_in[o] for o in range(start, end) if o in changed_in))
            copies = sorted(o for o in counts if not start <= o < end and changed_in[o] == field_steps)
            entry = {"status": "mapped", **place(start), "width": end - start}
            if copies:
                entry["changed_with_field"] = [place(o) for o in copies]
            values = []
            for s in found["set"]:
                blob = files[s["file"]]
                v = {"label": s["label"], "stored": blob[start:end].hex()}
                if copies:
                    v["copies"] = [blob[o:o + 1].hex() for o in copies]
                values.append(v)
            entry["values"] = values
            extra = {o: n for o, n in counts.items() if not start <= o < end and o not in copies}
            if extra:
                entry["also_changed"] = [{**place(o), "times": n} for o, n in sorted(extra.items())]
        if found["not_offered"]:
            entry["not_offered"] = found["not_offered"]
        out[setting] = entry
    return out


def analyze(files, steps, meta, checksum_offset=None):
    size = len(files[0]) if files else 0
    header = parse_header(files[0]) if files else {}
    vol, vol_pairs = learn_volatile(files, steps)
    trans = transitions(steps)
    diffs = {t["idx"]: changed_offsets(files[t["prev_file"]], files[t["file"]]) for t in trans}
    if trans and checksum_offset is not None:
        # A run that changes one byte by one step can't tell the checksum from the field (each moves by the
        # other's delta), so a short run takes the offset its full sweep found.
        checksum, extra_vol = given_checksum(files, trans, diffs, vol, checksum_offset), set()
    elif trans:
        checksum, extra_vol = find_checksum(files, trans, diffs, vol)
    else:
        checksum, extra_vol = {"status": "not determined", "reason": "no transitions"}, set()
    vol = vol | extra_vol
    window = set()
    private = {}
    if checksum.get("status", "").startswith("given"):
        window = set(range(int(checksum["offset"], 16), int(checksum["offset"], 16) + 4))
    if checksum.get("status") in ("found", "given"):
        c = int(checksum["offset"], 16)
        window = set(range(c, c + 4))
        ks = full_sum_check(files, c, vol, header.get("payload_start") or 0)
        consistent = [k for k, v in ks.items() if len(v) == 1]
        checksum["full_sum_constant"] = {"exclusions_tested": {k: len(v) == 1 for k, v in ks.items()},
                                         "note": "the constant's value is kept in analysis-private.json"}
        private["checksum_constants"] = {k: [hx(x) for x in v] for k, v in ks.items() if k in consistent}
    # Bytes that move with any setting (a modified flag or counter, say) belong to no single field.
    global_changes = suspect_volatile(trans, diffs, vol | window) if trans else set()
    ignore = vol | window | global_changes

    bank = meta.get("bank")
    bank_count = meta.get("bank_count")

    # Name and layout.
    layout = {"name_mapped": False}
    name_off = None
    name_steps = [s for s in steps if s.get("kind") == "name" and s.get("file") is not None]
    stored_lengths = []
    for s in name_steps:
        blob = files[s["file"]]
        enc = s["text"].encode("ascii")
        off = blob.find(enc)
        if off >= 0:
            if name_off is None:
                name_off = off
            after = blob[off + len(enc)] if off + len(enc) < len(blob) else None
            stored_lengths.append({"written": len(s["text"]), "found_at": hx(off), "next_byte": hx(after)})
        else:
            stored_lengths.append({"written": len(s["text"]), "found_at": None,
                                   "note": "not found as ASCII; UTF-16 or truncated?"})
    record_start = None
    if name_off is not None:
        layout.update({"name_mapped": True, "name_offset": hx(name_off), "name_probes": stored_lengths,
                       "name_encoding": "ASCII, NUL after the text" if all(p.get("next_byte") == "0x0" for p in stored_lengths if p.get("found_at")) else "ASCII"})
        if bank_count and bank:
            aligned = size & ~0x3FF
            rec = lambda k: aligned - (bank_count - k) * 0x400
            ok = rec(bank) <= name_off < rec(bank) + 0x400
            layout["last_blocks_layout"] = {
                "assumption": "banks are the last %d 0x400-aligned blocks of the file" % bank_count,
                "consistent_with_name": ok}
            if ok:
                record_start = rec(bank)
                layout["record_start_target"] = hx(record_start)
                layout["record_start_c1"] = hx(rec(1))
                layout["name_relative"] = rel(name_off - record_start)
    if name_off is None and bank_count and bank and size:
        # A run that skips the name can't check the layout itself; use the full sweep's layout, and say so.
        aligned = size & ~0x3FF
        record_start = aligned - (bank_count - bank) * 0x400
        layout["record_start_target"] = hx(record_start)
        layout["record_start_c1"] = hx(aligned - (bank_count - 1) * 0x400)
        layout["record_start_source"] = ("assumed: banks are the last %d 0x400-aligned blocks of the file, as a "
                                         "full sweep showed; this run didn't map the name to check it" % bank_count)
    check = [s for s in steps if s.get("kind") == "check_name" and s.get("file") is not None]
    stride = None
    if check and name_off is not None:
        other = files[check[0]["file"]].find(check[0]["text"].encode("ascii"))
        if other >= 0 and check[0]["bank"] != bank:
            stride = (name_off - other) / (bank - check[0]["bank"])
            layout["stride_measured"] = hx(int(stride)) if stride == int(stride) else "%g" % stride
            layout["stride_check_bank"] = check[0]["bank"]

    def place(off):
        p = {"offset": hx(off)}
        if record_start is not None:
            p["relative"] = rel(off - record_start)
            # A byte far enough before the written bank's record, such as the checksum when the run can't tell it
            # from a field, has no counterpart before C1's: that would lie before the file's start.
            c1 = off - record_start + int(layout["record_start_c1"], 16)
            if c1 >= 0:
                p["c1_offset"] = hx(c1)
        elif name_off is not None:
            p["relative_to_name"] = rel(off - name_off)
        return p

    # Fields.
    fields = {}
    by_code = collections.OrderedDict()
    for s in steps:
        if s.get("kind") in ("reference", "write", "skip") and s.get("key") in SWEEP_BY_KEY:
            by_code.setdefault(s["key"], []).append(s)
    for key, group in by_code.items():
        sw = SWEEP_BY_KEY[key]
        skip = [s for s in group if s["kind"] == "skip"]
        writes = [s for s in group if s["kind"] == "write"]
        ref = next((s for s in group if s["kind"] == "reference"), None)
        entry = {"code": hx(sw.code)}
        if skip and not writes:
            entry["status"] = "skipped"
            entry["reason"] = skip[0]["reason"]
            fields[key] = entry
            continue
        if ref and ref.get("preconditions"):
            entry["preconditions"] = {k: hx(v["wire"]) for k, v in ref["preconditions"].items()}
        counts = collections.Counter()
        changed_in = collections.defaultdict(set)  # offset -> the steps that changed it
        for s in writes:
            if s.get("file") is not None and s.get("prev_file") is not None:
                for i in diffs[s["idx"]]:
                    if i not in ignore:
                        counts[i] += 1
                        changed_in[i].add(s["idx"])
        refused = [{"wire": hx(s["wire"]), "rc": s["rc"]} for s in writes if s["rc"] != "0x2001"]
        mismatched = [{"wire": hx(s["wire"]), "read": hx(s["read"]), "outcome": s["outcome"]}
                      for s in writes if s["rc"] == "0x2001" and s["outcome"] not in ("matched",)]
        if refused:
            entry["refused"] = refused
        if mismatched:
            entry["not_matched_on_read_back"] = mismatched
        if not counts:
            entry["status"] = "no change found in the file" if any(s.get("file") is not None for s in writes) else "no accepted write"
            fields[key] = entry
            continue
        start, end = primary_span(counts)
        entry["status"] = "mapped"
        entry.update(place(start))
        entry["width"] = end - start
        # A byte that changed in exactly the steps the field did belongs with it, as a copy or a second encoding
        # of the same setting; an editor has to write it too. With few steps this can be coincidence, so the
        # profile lists its bytes per value rather than calling it a copy.
        field_steps = set().union(*(changed_in[o] for o in range(start, end) if o in changed_in))
        copies = sorted(o for o in counts if not start <= o < end and changed_in[o] == field_steps)
        if copies:
            entry["changed_with_field"] = [place(o) for o in copies]
        values = []
        points = []
        for s in writes:
            if s.get("file") is None:
                continue
            raw = files[s["file"]][start:end]
            v = {"wire": hx(s["wire"])}
            m = menu_value(sw.code, s["wire"])
            if m is not None:
                v["value"] = int(m) if m == int(m) else m
            label = LABELS.get(sw.code, {}).get(s["wire"])
            if label:
                v["label"] = label
            v["stored"] = raw.hex()
            if copies:
                blob = files[s["file"]]
                v["copies"] = [blob[o:o + 1].hex() for o in copies]
            if s.get("read") is not None and s["read"] != s["wire"]:
                v["read_back"] = hx(s["read"])
            values.append(v)
            if m is not None and s["outcome"] in ("matched", "semantic-only"):
                points.append((m, raw[0] if len(raw) == 1 else int.from_bytes(raw, "little")))
        entry["values"] = values
        conflicts = collections.defaultdict(set)
        for v in values:
            conflicts[v["wire"]].add(v["stored"])
        clash = {w: sorted(s) for w, s in conflicts.items() if len(s) > 1}
        if clash:
            entry["same_wire_different_bytes"] = clash
        if points:
            fit = fit_linear(points)
            if fit is None and end - start == 1:
                signed = [(m, r - 256 if r >= 128 else r) for m, r in points]
                fit2 = fit_linear(signed)
                if fit2:
                    entry["transform"] = describe_fit(fit2, signed=True)
            elif fit:
                entry["transform"] = describe_fit(fit)
            if "transform" not in entry:
                entry["transform"] = "no single linear rule; see values"
        extra = {o: n for o, n in counts.items() if not start <= o < end and o not in copies}
        if extra:
            entry["also_changed"] = [{**place(o), "times": n} for o, n in sorted(extra.items())]
        fields[key] = entry

    # Per-mode WB shift entries.
    wb = {}
    for s in steps:
        if s.get("kind") != "wb_entry":
            continue
        mode = s["mode"]
        e = wb.setdefault(mode, {"mode": WB_NAMES.get(int(mode, 16), mode)})
        part = "red" if s["property"] == "0xD19A" else "blue"
        if s.get("file") is None:
            e[part] = {"status": "write refused", "rc": s["rc"]}
            continue
        ch = sorted(i for i in diffs[s["idx"]] if i not in ignore)
        e[part] = {**place(ch[0]), "bytes": len(ch)} if ch else {"status": "no change found in the file"}
    by_hand = hand_fields(files, steps, ignore, diffs, record_start, place)
    # Residue: what the run left different from the first download.
    residue = None
    base = [s for s in steps if s.get("kind") == "baseline"]
    final = [s for s in steps if s.get("kind") == "final"]
    if base and final:
        left = sorted(i for i in changed_offsets(files[base[0]["file"]], files[final[0]["file"]])
                      if i not in vol and i not in window)
        residue = {"changed_offsets": [place(o) for o in left],
                   "note": "bytes that differ between the first and last download, outside the volatile bytes and "
                           "the checksum; a non-empty list means something the bank restore can't reach changed"}
    unknowns = [
        "Restart persistence: the run doesn't power-cycle the camera.",
        "Edited-file acceptance: this tool never uploads a settings file, so whether the camera accepts an "
        "edited file (over USB or Bluetooth) is untested here.",
        "Volatile bytes were learned from %d unchanged-state download pairs and may be incomplete." % vol_pairs,
        "Values outside the swept sets are unmapped.",
    ]
    if checksum.get("status") == "found" and not any(checksum["full_sum_constant"]["exclusions_tested"].values()):
        unknowns.append("Full checksum formula: no constant fits with the exclusions tested; the incremental rule "
                        "still holds for the changes made here.")
    # A run another program collected, such as the desktop mapper's, names that program, its USB stack and
    # whether its camera was simulated; this tool's own runs name none of them, and go through bankprobe.
    collector = meta.get("tool")
    collected = ({"collected_by": {"tool": collector, "tool_version": meta.get("tool_version")},
                  **{k: meta[k] for k in ("transport", "simulated") if k in meta}}
                 if isinstance(collector, str) and collector != "settings_mapper.py" else {})
    # A program that probes each toning setting before it sweeps it, and reads the live film simulation
    # around its bank writes, records both in the run's meta. The profile carries what the tests found and
    # where 0xD001 was left, never the simulation it read, which is the camera's own setting.
    toning = [{k: t[k] for k in TONING_TEST_KEYS if k in t}
              for t in meta.get("toning_tests") or [] if isinstance(t, dict)]
    live = meta.get("live_film_simulation")
    live = ({"state": live["state"], "not_written_because": live.get("not_written_because")}
            if isinstance(live, dict) and "state" in live else None)
    profile = {
        "tool": "settings_mapper.py", "tool_version": TOOL_VERSION,
        **collected,
        "generated": _dt.datetime.now().isoformat(timespec="seconds"),
        "camera": {"model": meta.get("model"), "firmware": meta.get("firmware")},
        "method": "bank C%s written over USB (0xD18C-0xD1A4%s); settings file read with "
                  "GetObjectInfo/GetObject(0) after each accepted write; bank restored after each sweep"
                  % (bank, "" if collected else ", via bankprobe"),
        "run": {k: meta.get(k) for k in ("bank", "bank_count", "sweep", "session_mode", "auto_update", "note",
                                          "downloads", "completed", "stopped_reason")},
        "file": {k: v for k, v in header.items()},
        "volatile": {"ranges": ranges(vol), "learned_from_pairs": vol_pairs},
        "changes_with_any_setting": ranges(global_changes),
        "checksum": checksum,
        "layout": layout,
        "fields": fields,
        "wb_shift_entries": wb,
        **({"by_hand": by_hand} if by_hand else {}),
        **({"toning_tests": toning} if toning else {}),
        **({"live_film_simulation": live} if live else {}),
        "residue": residue,
        "unknowns": unknowns,
    }
    for k in ("payload_start", "payload_length"):
        if k in profile["file"]:
            profile["file"][k] = hx(profile["file"][k])
    return profile, private


def load_expectations(path):
    """A published layout to compare against. It must say which public source and which body it records."""
    if not path:
        return None
    with open(path) as f:
        exp = json.load(f)
    missing = [k for k in ("source", "body") if not isinstance(exp.get(k), str) or not exp[k].strip()]
    if missing or exp.get("public") is not True:
        raise SystemExit("%s: an expectations file needs \"public\": true and non-empty \"source\" and \"body\" "
                         "fields naming the published source and the body it describes" % path)
    return exp


def compare_expectations(profile, exp):
    """Where the measured layout matches a published one. A match is a comparison, not evidence about either body."""
    rows = []

    def row(item, expected, measured):
        if expected is None:
            return
        if measured is None:
            status = "not measured"
        else:
            status = "same" if str(expected).lower() == str(measured).lower() else "different"
        rows.append({"item": item, "expected": expected, "measured": measured, "status": status})

    lay = profile.get("layout", {})
    row("file_size", exp.get("file_size"), profile["file"].get("size"))
    row("bank_count", exp.get("bank_count"), (profile.get("run") or {}).get("bank_count"))
    row("checksum_offset", exp.get("checksum_offset"), (profile.get("checksum") or {}).get("offset"))
    row("stride", exp.get("stride"), lay.get("stride_measured"))
    c1_name = None
    if lay.get("record_start_c1") and lay.get("name_relative"):
        c1_name = hx(int(lay["record_start_c1"], 16) + int(lay["name_relative"].replace("+", ""), 16))
    row("c1_name_offset", exp.get("c1_name_offset"), c1_name)
    for code, off in (exp.get("c1_fields") or {}).items():
        sw = SWEEP_BY_CODE.get(int(code, 16))
        key = sw.key if sw else code
        row("c1 %s" % key, off, (profile.get("fields") or {}).get(key, {}).get("c1_offset"))
    # Only a run another client recorded values set by hand into has a by-hand field; the mapper's own don't, so
    # here they read as not measured.
    for key, off in (exp.get("c1_by_hand") or {}).items():
        row("c1 %s (by hand)" % key, off, ((profile.get("by_hand") or {}).get(key) or {}).get("c1_offset"))
    return {"body": exp["body"], "source": exp["source"], "camera": (profile.get("camera") or {}).get("model"),
            "rows": rows}


def describes_another_body(check):
    """Whether the published layout is another model's than the measured camera's. An expectations file names its
    body as "MODEL fw VERSION"; the value sets the mapper writes are the X-T50's whatever the body."""
    camera = check.get("camera")
    return camera is not None and model_key(check["body"].split(" fw ")[0]) != model_key(camera)


def report_expectations(run_dir, check, out=print):
    write_json(os.path.join(run_dir, "expectation-check.json"), check)
    print_expectations(check, out)


def print_expectations(check, out=print):
    out("\ncompared with %s (%s):" % (check["body"], check["source"][:70] + ("..." if len(check["source"]) > 70 else "")))
    if describes_another_body(check):
        out("  (that layout is another body's than this %s's: a row that matches measures this camera, and is no "
            "reason to assume the rest of that layout)" % check["camera"])
    for r in check["rows"]:
        out("  %-28s expected %-9s measured %-9s %s" % (r["item"], r["expected"], r["measured"], r["status"]))


def summarize(profile, out=print):
    out("\nprofile: %s fw %s, file %s bytes" % (profile["camera"]["model"], profile["camera"]["firmware"],
                                                profile["file"].get("size")))
    ck = profile["checksum"]
    out("  checksum: %s%s" % (ck.get("status"), (" at %s" % ck["offset"]) if ck.get("offset") else ""))
    if ck.get("status") == "ambiguous":
        out("  (too few changes to tell the checksum from the fields; field offsets below may be wrong. Rerun\n"
            "   `analyze` on this run directory with --checksum-offset set to what a full sweep found, e.g. 0x108)")
    lay = profile["layout"]
    if lay.get("name_mapped"):
        out("  name: %s (%s)" % (lay["name_offset"], lay.get("name_relative", "record start unknown")))
    if lay.get("record_start_c1"):
        out("  C1 record starts at %s; stride %s" % (lay["record_start_c1"], lay.get("stride_measured", "not measured (use --check-bank)")))
    elif lay.get("name_mapped"):
        out("  the banks aren't the last 0x400-aligned blocks; offsets are given relative to the name")
    for key, f in profile["fields"].items():
        if f.get("status") == "mapped":
            out("  %-26s %s %-9s width %d  %s%s" % (key, f["offset"], f.get("relative", ""), f["width"], f.get("transform", ""),
                                                   "  (%s changed with it every time)" % ", ".join(c.get("relative", c["offset"]) for c in f["changed_with_field"])
                                                   if f.get("changed_with_field") else ""))
        else:
            out("  %-26s %s" % (key, f.get("status")))
    if profile.get("residue") and profile["residue"]["changed_offsets"]:
        out("  residue: %d byte(s) differ from the first download; see profile.json" % len(profile["residue"]["changed_offsets"]))


# ----------------------------------------------------------------------------------------------
# Commands
# ----------------------------------------------------------------------------------------------

def make_run_dir(out_root, cam, kind):
    model = (cam.info or {}).get("model", "camera").replace(" ", "_").replace("/", "-")
    fw = (cam.info or {}).get("device_version", "fw")
    stamp = _dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    path = os.path.abspath(os.path.join(out_root, "%s-%s-%s-%s" % (kind, model, fw, stamp)))
    os.makedirs(path, exist_ok=True)
    with open(os.path.join(path, "PRIVATE.txt"), "w") as f:
        f.write("This run directory is private: raw/ holds settings files with the camera's serial number, backups/ "
                "holds the bank's original contents and name, and transcript.json holds every write. Share only "
                "profile.json, after reading it.\n")
    return path


def write_json(path, obj):
    with open(path, "w") as f:
        json.dump(obj, f, indent=1)


def cmd_survey(cam, args, out_root, out=print):
    run_dir = make_run_dir(out_root, cam, "survey")
    run = Run(cam, run_dir, args.session_mode, out)
    meta = {"model": cam.info["model"], "firmware": cam.info["device_version"], "session_mode": args.session_mode}
    a = run.download("survey 1", fresh=False)
    b = run.download("survey 2", fresh=False)
    c = run.download("survey 3")
    run.record(kind="baseline", file=a)
    run.record(kind="noop", file=b, prev_file=a)
    run.record(kind="noop", file=c, prev_file=b)
    run.save(meta)
    header = parse_header(run.files[a])
    vol, pairs = learn_volatile(run.files, run.steps)
    survey = {"tool": "settings_mapper.py", "tool_version": TOOL_VERSION, "camera": meta,
              "file": {**header, "payload_start": hx(header.get("payload_start")),
                       "payload_length": hx(header.get("payload_length")),
                       "object_format": hx(run.file_meta[a]["object_format"]),
                       "size_matches_object_info": run.file_meta[a]["size_matches_object_info"]},
              "volatile": {"ranges": ranges(vol), "learned_from_pairs": pairs},
              "sizes_seen": sorted({len(f) for f in run.files})}
    write_json(os.path.join(run_dir, "survey.json"), survey)
    out("\nsurvey: %s fw %s" % (meta["model"], meta["firmware"]))
    out("  file: %d bytes, magic %s, version %s, model field %r, header consistent %s" % (
        header["size"], "ok" if header["magic_ok"] else "MISSING", header.get("version"), header.get("model_field"),
        header.get("header_consistent")))
    out("  bytes that changed on their own across %d pairs: %s" % (pairs, ranges(vol) or "none"))
    exp = load_expectations(args.expect)
    if exp:
        report_expectations(run_dir, compare_expectations(survey, exp), out)
    out("  written to %s" % run_dir)
    return run_dir, survey


def selected_plan(args):
    keys = SPECIAL_KEYS[:1] + [s.key for s in SWEEPS] + SPECIAL_KEYS[1:]
    if args.props:
        wanted = []
        for item in args.props.split(","):
            item = item.strip()
            if item.lower().startswith("0x") or item.upper().startswith("D1"):
                code = int(item, 16)
                if code not in SWEEP_BY_CODE:
                    raise SystemExit("unknown property %s" % item)
                wanted.append(SWEEP_BY_CODE[code].key)
            elif item in SWEEP_BY_KEY or item in SPECIAL_KEYS:
                wanted.append(item)
            else:
                raise SystemExit("unknown property %r; choose from: %s" % (item, ", ".join(keys)))
        keys = [k for k in keys if k in wanted]
    return keys


def sweep_values(sw, level):
    return {"quick": sw.quick, "standard": sw.standard, "full": sw.full}[level]


def plan_writes(plan, level):
    """An upper bound on the setting writes, preconditions and restores aside."""
    n = 0
    for key in plan:
        if key in SWEEP_BY_KEY:
            n += len(sweep_values(SWEEP_BY_KEY[key], level))
        elif key == "wb_shift_entries":
            n += 2 * len(WB_MODES)
        else:
            n += len(NAME_PROBES)
    return n


def cmd_map(cam, args, out_root, out=print, input_fn=input):
    model = cam.info["model"]
    expected = load_expectations(args.expect)
    bank_count = walk(cam)
    out("camera: %s fw %s, %d banks" % (model, cam.info["device_version"], bank_count))
    bank, check_bank = default_banks(args, bank_count)
    if not 1 <= bank <= bank_count:
        raise bp.PTPError("bank %d is outside this body's %d banks" % (bank, bank_count))
    if check_bank is not None and (check_bank == bank or not 1 <= check_bank <= bank_count):
        raise bp.PTPError("--check-bank must be another bank between 1 and %d" % bank_count)
    plan = selected_plan(args)
    out("\nThis writes bank C%d%s %s times over USB and restores it after each setting." % (
        bank, (" (and C%d's name once)" % check_bank) if check_bank else "",
        {"quick": "a few dozen", "standard": "a few hundred"}.get(args.sweep, "up to %d" % plan_writes(plan, args.sweep))))
    out("Settings: %s" % ", ".join(plan))
    # The swept values are the X-T50's; Dynamic Range 400 and D-Range Priority Strong need the bank's ISO at the
    # body's DR400 floor (docs/04-custom-slots.md#iso-gating), and a value the body refuses is recorded as refused.
    out("Before you go on, set C%d's ISO to %s or higher in the camera menu, so that the camera takes every Dynamic "
        "Range value." % (bank, iso_floor_text(model)))
    if not args.yes:
        answer = input_fn("Type the bank number (%d) to continue: " % bank).strip()
        if answer != str(bank):
            raise bp.PTPError("not confirmed")
    run_dir = make_run_dir(out_root, cam, "map")
    run = Run(cam, run_dir, args.session_mode, out)
    meta = {"model": model, "firmware": cam.info["device_version"], "bank": bank, "bank_count": bank_count,
            "check_bank": check_bank, "sweep": args.sweep, "session_mode": args.session_mode,
            "auto_update": args.auto_update, "note": args.note, "plan": plan, "completed": False,
            "stopped_reason": None,
            "started": _dt.datetime.now().isoformat(timespec="seconds")}
    cwd = os.getcwd()
    os.chdir(run_dir)  # bankprobe writes its bank backups to ./backups
    error = None
    try:
        b0 = run.download("baseline 1")
        b1 = run.download("baseline 2", fresh=False)
        b2 = run.download("baseline 3")
        run.record(kind="baseline", file=b0)
        run.record(kind="noop", file=b1, prev_file=b0)
        run.record(kind="noop", file=b2, prev_file=b1)
        banks = [bank] + ([check_bank] if check_bank else [])
        with bp.preserve_selector(cam):
            with bp.BankExperiment(cam, banks, absent_ok=True) as exp:
                for key in plan:
                    if key == "name":
                        run_names(run, exp, bank)
                    elif key == "wb_shift_entries":
                        modes = WB_MODES if args.sweep != "quick" else [0x0002, 0x0004, 0x8007, 0x8020]
                        run_wb_entries(run, exp, bank, modes)
                    else:
                        sw = SWEEP_BY_KEY[key]
                        run_sweep(run, exp, bank, sw, sweep_values(sw, args.sweep))
                    run.save(meta)
                if check_bank:
                    run_check_bank(run, exp, bank, check_bank)
        f1 = run.download("final 1")
        f2 = run.download("final 2", fresh=False)
        run.record(kind="final", file=f1)
        run.record(kind="noop", file=f2, prev_file=f1)
        meta["completed"] = True
    except (bp.PTPError, KeyboardInterrupt) as e:
        error = e
        meta["stopped_reason"] = "interrupted" if isinstance(e, KeyboardInterrupt) else str(e)
        out("\nstopped: %s" % meta["stopped_reason"])
        out("bankprobe attempted the bank restore on the way out; its backups are in %s" % os.path.join(run_dir, "backups"))
    finally:
        os.chdir(cwd)
        meta["downloads"] = len(run.files)
        meta["finished"] = _dt.datetime.now().isoformat(timespec="seconds")
        run.save(meta)
        scrub_log(cam)
        write_json(os.path.join(run_dir, "transcript.json"), {"meta": meta, "transactions": cam.log})
    profile = None
    if run.files:
        profile, private = analyze(run.files, run.steps, meta, args.checksum_offset)
        write_json(os.path.join(run_dir, "profile.json"), profile)
        write_json(os.path.join(run_dir, "analysis-private.json"), private)
        summarize(profile, out)
        if expected:
            report_expectations(run_dir, compare_expectations(profile, expected), out)
    out("\nrun directory: %s" % run_dir)
    if error is not None:
        raise error
    return run_dir, profile


def cmd_analyze(args, out=print):
    run_dir = os.path.abspath(args.run_dir)
    with open(os.path.join(run_dir, "steps.json")) as f:
        saved = json.load(f)
    files = []
    for m in saved["files"]:
        with open(os.path.join(run_dir, "raw", "%04d.bin" % m["id"]), "rb") as f:
            files.append(f.read())
    exp = load_expectations(args.expect)
    profile, private = analyze(files, saved["steps"], saved["meta"], args.checksum_offset)
    write_json(os.path.join(run_dir, "profile.json"), profile)
    write_json(os.path.join(run_dir, "analysis-private.json"), private)
    summarize(profile, out)
    if exp:
        report_expectations(run_dir, compare_expectations(profile, exp), out)
    return profile, private


def profile_schema_errors(profile):
    """Where a profile departs from settings-profile.schema.json, as "path: message" lines; empty when it passes."""
    try:
        import jsonschema  # only compare needs it; the camera commands use the standard library
    except ImportError:
        raise SystemExit("compare checks the profile against settings-profile.schema.json, which needs jsonschema: "
                         "pip install -r requirements-test.txt")
    with open(os.path.join(HERE, "settings-profile.schema.json")) as f:
        schema = json.load(f)
    validator = jsonschema.Draft202012Validator(schema, format_checker=jsonschema.FormatChecker())
    return ["%s: %s" % ("/".join(str(p) for p in error.absolute_path) or "(top level)", error.message)
            for error in validator.iter_errors(profile)]


def cmd_compare(args, out=print):
    """Compare a saved profile with a published layout. A profile that fails the schema is refused, not compared."""
    exp = load_expectations(args.expect)
    if exp is None:
        raise SystemExit("compare needs --expect: the published layout to compare the profile with")
    with open(args.profile) as f:
        profile = json.load(f)
    problems = profile_schema_errors(profile)
    if problems:
        raise SystemExit("%s doesn't match settings-profile.schema.json:\n  %s" % (args.profile, "\n  ".join(problems)))
    camera = profile["camera"]
    collector = profile.get("collected_by")
    out("profile: %s fw %s, written by %s %s%s"
        % (camera["model"], camera["firmware"], profile["tool"], profile["tool_version"],
           " from a run %s %s collected" % (collector["tool"], collector["tool_version"]) if collector else ""))
    if profile.get("simulated") is True:
        out("the profile says its camera was simulated: it describes no body")
    check = compare_expectations(profile, exp)
    print_expectations(check, out)
    counts = collections.Counter(r["status"] for r in check["rows"])
    out("%d same, %d different, %d not measured" % (counts["same"], counts["different"], counts["not measured"]))
    return check


def selftest(out=print):
    import tempfile
    import settings_mapper_fake as fake_camera
    with tempfile.TemporaryDirectory() as tmp:
        cam = fake_camera.FakeXT50()
        cam.open()
        cam.start_session()
        args = argparse.Namespace(bank=7, check_bank=6, no_check_bank=False, sweep="standard", props=None, session_mode="session",
                                  auto_update="unknown", yes=True, expect=None, checksum_offset=None, note=None)
        quiet = lambda *a, **k: None
        _real_stdout = sys.stdout
        sys.stdout = open(os.devnull, "w")
        try:
            run_dir, profile = cmd_map(cam, args, tmp, out=quiet)
        finally:
            sys.stdout.close()
            sys.stdout = _real_stdout
        problems = fake_camera.compare_profile(profile, cam)
    if problems:
        for p in problems:
            out("selftest: %s" % p)
        raise SystemExit(1)
    out("selftest: ok (simulated camera: every field, the checksum, the layout and the stride recovered; bank restored)")


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", default="settings-mapper-runs",
                    help="where run directories go (default ./settings-mapper-runs)")
    ap.add_argument("--timeout", type=int, default=5000, help="USB timeout in ms (default 5000)")
    ap.add_argument("--verbose", "-v", action="store_true", help="print every transaction")
    ap.add_argument("--session-mode", choices=["session", "reconnect", "same"], default="session",
                    help="before each download: close and reopen the PTP session (default), release and reclaim "
                         "the USB interface, or nothing")
    ap.add_argument("--checksum-offset", type=lambda s: int(s, 0),
                    help="the checksum offset a full sweep found (e.g. 0x108); use it to analyze a short run, which "
                         "can't tell the checksum from a one-byte field on its own")
    ap.add_argument("--expect", help="a published layout to compare against, such as "
                                     "tools/expectations/x100vi-fw110.dialin.json; it must record its source")
    sub = ap.add_subparsers(dest="cmd")
    sub.add_parser("selftest")
    sub.add_parser("survey")
    p = sub.add_parser("map")
    p.add_argument("--bank", type=int, help="a bank you can spare (C7 = 7); default: the camera's last bank")
    checking = p.add_mutually_exclusive_group()
    checking.add_argument("--check-bank", type=int, help="another bank whose name is written once, to measure the "
                                                         "stride; default: the bank below --bank (C2 below C1)")
    checking.add_argument("--no-check-bank", action="store_true", help="write no other bank's name")
    p.add_argument("--sweep", choices=["quick", "standard", "full"], default="quick",
                   help="quick and standard write a few values per setting; full writes every Kelvin value from "
                        "2500 to 10000 K in 10 K steps and every Monochromatic Color value from -18 to +18 on both "
                        "axes, and the standard set elsewhere")
    p.add_argument("--props", help="comma-separated settings to map (names or codes, e.g. name,film_simulation,D19F)")
    p.add_argument("--auto-update", choices=["on", "off", "unknown"], default="unknown",
                   help="the camera's AUTO UPDATE CUSTOM SETTING state, recorded with the run")
    p.add_argument("--note", help="context to keep with the run, such as the lens attached; it goes into profile.json")
    p.add_argument("--yes", action="store_true", help="skip the confirmation prompt")
    p = sub.add_parser("analyze")
    p.add_argument("run_dir")
    p = sub.add_parser("compare")
    p.add_argument("profile", help="a profile.json, written by this tool or by another client such as Fuji Cookbook")
    args = ap.parse_args(argv)
    if args.cmd is None:
        ap.print_help()
        return 2
    if args.cmd == "selftest":
        selftest()
        return 0
    if args.cmd == "analyze":
        cmd_analyze(args)
        return 0
    if args.cmd == "compare":
        check = cmd_compare(args)
        return 1 if any(r["status"] == "different" for r in check["rows"]) else 0
    cam = bp.Camera(timeout_ms=args.timeout, log=[], verbose=args.verbose)
    try:
        cam.open()
        cam.start_session()
        print("connected: %s fw %s" % (cam.info["model"], cam.info["device_version"]))
        if args.cmd == "survey":
            cmd_survey(cam, args, args.out)
        elif args.cmd == "map":
            cmd_map(cam, args, args.out)
    except bp.PTPError as e:
        print("error: %s" % e, file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        print("\ninterrupted", file=sys.stderr)
        return 130
    finally:
        cam.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
