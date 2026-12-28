# SPDX-License-Identifier: MIT
"""
A simulated body for testing settings_mapper.py without a camera.

It answers bankprobe's PTP transactions in memory: GetDeviceInfo, sessions, the 25 bank properties,
GetObjectInfo/GetObject(0). It reports itself as an X-T50 with seven banks and all 23 bank properties unless a
test names another model, fewer banks, properties it lacks (answered 0x200A), or one whose reads it refuses.

Where its settings file comes from: the published X100VI fw 1.10 map in maam00/dialin-tools,
docs/FUJIFILM-PROTOCOL.md at 848a651 (§4.1-4.6: file size, header, C1 at 0xF800 with 0x400 records,
per-slot offsets and codes, the two volatile spans, the u32 checksum at 0x108). Where dialin-tools
gives no offset or code, the value here is invented and marked "invented": Lens Modulation
Optimizer, Color Space, the Custom 2/3 white-balance codes, and the checksum constant. The gating
rules follow fujifilm-ptp-reference's X-T50 observations. This is test data, not a description of
an X-T50's file: the X-T50's layout is what the mapper is for.
"""

import copy
import random
import struct

from settings_mapper import bp, NR_MENU, SWEEPS

SWEEP_KEYS = {s.code: s.key for s in SWEEPS}

SIZE = 70524
REC_C1 = 0xF800
STRIDE = 0x400
BANKS = 7
CHECKSUM = 0x108
PAYLOAD = 0xA8
VOLATILE = list(range(0xF6BC, 0xF6C6)) + list(range(0xF71E, 0xF72A))
K = 0x3A5C  # invented
FAKE_SERIAL = "FAKESERIAL0123456789"
ORIGINAL_NAME = "OWNERS RECIPE"

NAME_REL = 0x1E5
SIM_CODE = {1: 1, 2: 4, 3: 2, 4: 14, 5: 13, 6: 9, 7: 11, 8: 10, 9: 12, 10: 6, 11: 15, 12: 22, 13: 24, 14: 23,
            15: 25, 16: 19, 17: 16, 18: 20, 19: 17, 20: 18}
IQ_CODE = {1: 4, 2: 0, 3: 1, 4: 2, 5: 3}
DR_CODE = {100: 1, 200: 2, 400: 3, 0xFFFF: 0}
DRP_CODE = {0: 4, 1: 3, 2: 2, 0x8000: 0}
COLOR_CODE = {-4: 11, -3: 10, -2: 9, -1: 8, 0: 0, 1: 6, 2: 5, 3: 4, 4: 3}
WB_CODE = {0x0002: 0, 0x8020: 1, 0x8021: 2, 0x0004: 3, 0x8006: 4, 0x8001: 5, 0x8002: 6, 0x8003: 7, 0x0006: 8,
           0x0008: 9, 0x8007: 10, 0x8008: 11, 0x8009: 12, 0x800A: 13}  # 0x8009, 0x800A invented
WB_ENTRY = {0x0002: 0, 0x8020: 1, 0x8021: 2, 0x8008: 3, 0x8009: 4, 0x800A: 5, 0x8007: 6, 0x0004: 7, 0x8006: 8,
            0x8001: 9, 0x8002: 10, 0x8003: 11, 0x0006: 12, 0x0008: 13}
SHIFT_RED_REL = -0x0D  # entry i: red at -0x0D + 4i, blue two bytes later; stored as 9 - shift
GRAIN_BYTES = {2: (1, 0), 3: (0, 0), 4: (1, 1), 5: (0, 1), 6: (2, 0), 7: (2, 1)}  # (strength, size)
MONO_MEMORY_REL = 0x6A
SIZE_REL, RATIO_REL = 0x2F, 0x31  # Image Size is two bytes in the file: size, then aspect ratio
IMAGE_SIZE_BYTES = {1: (2, 1), 4: (1, 1), 7: (0, 1), 8: (0, 2), 9: (0, 3)}  # S/M/L 3:2, L 16:9, L 1:1

s16 = bp.s16


def menu10(w):
    return s16(w) // 10


# rel offset, width, encoder(wire) for each bank property the fake stores in one field
FIELDS = {
    0xD192: (0x64, 1, lambda w: SIM_CODE[w]),
    0xD18F: (0x32, 1, lambda w: IQ_CODE[w]),
    0xD190: (0x74, 1, lambda w: DR_CODE[w]),
    0xD191: (0x76, 1, lambda w: DRP_CODE[w]),
    0xD19D: (0x7B, 1, lambda w: s16(w) * 2 // 10 + 4),
    0xD19E: (0x7D, 1, lambda w: s16(w) * 2 // 10 + 4),
    0xD19F: (0x77, 1, lambda w: COLOR_CODE[menu10(w)]),
    0xD1A0: (0x79, 1, lambda w: 4 - menu10(w)),
    0xD1A2: (0x2E, 1, lambda w: menu10(w) + 6),
    0xD1A1: (0x2B, 1, lambda w: NR_MENU[w] + 4),
    0xD196: (0x7F, 1, lambda w: w - 1),
    0xD197: (0x80, 1, lambda w: w - 1),
    0xD198: (0x83, 1, lambda w: w - 1),
    0xD199: (-0x0F, 1, lambda w: WB_CODE[w]),
    0xD19C: (-0x74, 2, lambda w: w),
    0xD193: (0x70, 1, lambda w: menu10(w) + 18),
    0xD194: (0x72, 1, lambda w: menu10(w) + 18),
    0xD1A3: (0x140, 1, lambda w: w),  # invented
    0xD1A4: (0x142, 1, lambda w: w - 1),  # invented
}
GRAIN_REL = 0x81

MONO_WITH_TONING = bp.MONO_WITH_TONING
MONO_ALL = bp.MONO_ALL


def default_bank(k):
    props = {c: 0 for c in bp.BANK_PROPS}
    props.update({0xD18E: 7, 0xD18F: 4, 0xD190: 100, 0xD191: 0, 0xD192: 11, 0xD193: 0, 0xD194: 0, 0xD195: 2,
                  0xD196: 1, 0xD197: 1, 0xD198: 1, 0xD199: 0x0002, 0xD19C: 5300, 0xD19D: 0, 0xD19E: 0,
                  0xD19F: 0, 0xD1A0: 0, 0xD1A1: 0x2000, 0xD1A2: 0, 0xD1A3: 1, 0xD1A4: 1})
    shifts = {m: (0, 0) for m in WB_CODE}
    shifts[0x0004] = (2, -3)
    return {"name": ORIGINAL_NAME if k == 7 else "C%d LOOK" % k, "props": props, "shifts": shifts,
            "mono_memory": 9}


def ptp_info(model, version):
    def arr(vals):
        return struct.pack("<I", len(vals)) + b"".join(struct.pack("<H", v) for v in vals)
    return (struct.pack("<HIH", 100, 6, 0) + bp.ptp_string("fujifilm.co.jp: 1.0; ") + struct.pack("<H", 0)
            + arr([0x1001, 0x1002, 0x1003, 0x1008, 0x1009, 0x1015, 0x1016]) + arr([])
            + arr([0xD18C, 0xD18D] + bp.BANK_PROPS) + arr([]) + arr([0x5000])
            + bp.ptp_string("FUJIFILM") + bp.ptp_string(model) + bp.ptp_string(version) + bp.ptp_string(FAKE_SERIAL))


class FakeXT50(bp.Camera):
    def __init__(self, seed=7, model="X-T50", version="1.32", banks=BANKS, absent=(), refuse_reads_of=None, **kw):
        """banks: how many the body has, the last of them in the file's last record. absent: properties, the
        selector 0xD18C included, the body lacks and answers 0x200A for. refuse_reads_of: a property whose reads
        it answers 0x2002 General Error."""
        kw.setdefault("log", [])
        super().__init__(**kw)
        self.rng = random.Random(seed)
        self.model, self.version = model, version
        self.bank_total = banks
        self.absent = set(absent)
        self.refuse_reads_of = refuse_reads_of
        self.banks = {k: default_bank(k) for k in range(1, banks + 1)}
        self.selector = min(3, banks)
        self.session_open = False
        self.initial_banks = copy.deepcopy(self.banks)
        self.initial_selector = self.selector
        filler = random.Random(seed + 1)
        self.base = bytearray(filler.randrange(0, 4) if filler.random() < 0.3 else 0 for _ in range(SIZE))
        self.downloads = 0

    # -- transport -----------------------------------------------------------------------------

    def open(self):
        self.dev = object()
        self.intf = None
        self.tid = 0
        self.pending = b""

    def close(self, graceful=True):
        if self.dev is None:
            return
        if graceful:
            try:
                self.transact(bp.OP_CLOSE_SESSION)
            except Exception:
                pass
        self.session_open = False
        self.dev = None

    def _transact_once(self, code, params=(), data=None):
        tid = self.tid
        self.tid += 1
        entry = {"tid": tid, "op": "0x%04X" % code, "params": ["0x%X" % p for p in params]}
        if data is not None:
            entry["data_out"] = bytes(data).hex()
        rc, data_in = self._handle(code, list(params), data)
        entry["response"] = "0x%04X" % rc
        if data_in is not None:
            entry["data_in"] = data_in.hex() if code != bp.OP_GET_DEVICE_INFO else "(DeviceInfo, not logged: contains the serial number)"
        self.log.append(entry)
        return rc, data_in, []

    # -- camera --------------------------------------------------------------------------------

    def _handle(self, code, params, data):
        if code == bp.OP_GET_DEVICE_INFO:
            return 0x2001, ptp_info(self.model, self.version)
        if code == bp.OP_OPEN_SESSION:
            if self.session_open:
                return 0x201E, None
            self.session_open = True
            return 0x2001, None
        if code == bp.OP_CLOSE_SESSION:
            if not self.session_open:
                return 0x2003, None
            self.session_open = False
            return 0x2001, None
        if not self.session_open:
            return 0x2003, None
        if code == bp.OP_GET_PROP:
            return self._get(params[0])
        if code == bp.OP_SET_PROP:
            return self._set(params[0], data), None
        if code == 0x1008:
            if params[0] != 0:
                return 0x2009, None
            info = bytearray(52)
            struct.pack_into("<IHHI", info, 0, 0x10001, 0x5000, 0, SIZE)
            return 0x2001, bytes(info)
        if code == 0x1009:
            if params[0] != 0:
                return 0x2009, None
            return 0x2001, self.settings_file()
        return 0x2005, None

    def _get(self, prop):
        if prop in self.absent:
            return 0x200A, None
        if prop == self.refuse_reads_of:
            return 0x2002, None
        if prop == bp.BANK_SELECT:
            return 0x2001, struct.pack("<H", self.selector)
        bank = self.banks[self.selector]
        if prop == bp.BANK_NAME:
            return 0x2001, bp.ptp_string(bank["name"]) if bank["name"] else b"\x01\x00\x00"
        if prop in (0xD19A, 0xD19B):
            r, b = bank["shifts"][bank["props"][0xD199]]
            return 0x2001, struct.pack("<H", (r if prop == 0xD19A else b) & 0xFFFF)
        if prop in bp.BANK_PROPS:
            return 0x2001, struct.pack("<H", bank["props"][prop])
        if prop == bp.LIVE_IMAGE_SIZE:
            return 0x2001, struct.pack("<H", 7)
        return 0x200A, None

    def _set(self, prop, data):
        if prop in self.absent:
            return 0x200A
        if prop == bp.BANK_SELECT:
            v = struct.unpack("<H", data)[0]
            if not 1 <= v <= self.bank_total:
                return 0x201C
            self.selector = v
            return 0x2001
        bank = self.banks[self.selector]
        if prop == bp.BANK_NAME:
            text, _ = bp.parse_ptp_string(bytes(data))
            bank["name"] = text[:25]
            return 0x2001
        if prop not in bp.BANK_PROPS:
            return 0x200A
        v = struct.unpack("<H", data)[0]
        p = bank["props"]
        sim = p[0xD192]
        if prop == 0xD192 and v not in SIM_CODE:
            return 0x201C
        if prop in (0xD193, 0xD194) and (sim not in MONO_WITH_TONING or s16(v) % 10 or abs(s16(v)) > 180):
            return 0x201C
        if prop == 0xD19F and sim in MONO_ALL:
            return 0x201C
        if prop == 0xD19C and (p[0xD199] != 0x8007 or not 2500 <= v <= 10000):
            return 0x201C
        if prop in (0xD19D, 0xD19E) and p[0xD191] != 0:
            return 0x201C
        if prop == 0xD190 and v not in (100, 200, 0xFFFF):  # 400 stands in for an ISO-gated refusal
            return 0x201C
        if prop == 0xD191 and v not in DRP_CODE:
            return 0x201C
        if prop == 0xD195:
            if v not in (1, 2, 3, 4, 5):
                return 0x201C
            if v == 1:
                v = 7 if p[0xD195] in (4, 5, 7) else 6
            p[0xD195] = v
            return 0x2001
        if prop == 0xD199:
            if v not in WB_CODE or v in (0x8009, 0x800A):  # empty custom white balances refuse
                return 0x201C
        if prop in (0xD19A, 0xD19B):
            if not -9 <= s16(v) <= 9:
                return 0x201C
            r, b = bank["shifts"][p[0xD199]]
            bank["shifts"][p[0xD199]] = (s16(v), b) if prop == 0xD19A else (r, s16(v))
            return 0x2001
        if prop == 0xD1A1 and v not in NR_MENU:
            return 0x201C
        if prop == 0xD18E and v not in IMAGE_SIZE_BYTES:
            return 0x201C
        if prop == 0xD192 and v in MONO_ALL:
            bank["mono_memory"] = SIM_CODE[v]  # a byte the camera keeps that no bank property reads back
        p[prop] = v
        return 0x2001

    # -- settings file -------------------------------------------------------------------------

    def record_start(self, k):
        """Bank k's record: the banks are the file's last records, so a body with fewer than seven starts later."""
        return REC_C1 + (BANKS - self.bank_total + k - 1) * STRIDE

    def settings_file(self):
        self.downloads += 1
        buf = bytearray(self.base)
        buf[0:16] = b"FUJIFILMX-BACKUP"
        buf[0x10:0x14] = b"0100"
        buf[0x14:0x34] = self.model.encode().ljust(32, b"\x00")
        buf[0x34:0x54] = FAKE_SERIAL.encode().ljust(32, b"\x00")
        struct.pack_into("<I", buf, 0x98, PAYLOAD)
        struct.pack_into("<I", buf, 0xA0, SIZE - PAYLOAD)
        for k, bank in self.banks.items():
            base = self.record_start(k)
            name = bank["name"].encode("ascii")[:25]
            buf[base + NAME_REL:base + NAME_REL + 26] = name.ljust(26, b"\x00")
            for code, (off, width, enc) in FIELDS.items():
                if code in self.absent:
                    continue
                value = enc(bank["props"][code])
                buf[base + off:base + off + width] = value.to_bytes(width, "little")
            strength, size = GRAIN_BYTES[bank["props"][0xD195]]
            buf[base + GRAIN_REL] = strength
            buf[base + GRAIN_REL + 1] = size
            if 0xD18E not in self.absent:
                size, ratio = IMAGE_SIZE_BYTES[bank["props"][0xD18E]]
                buf[base + SIZE_REL] = size
                buf[base + RATIO_REL] = ratio
            for mode, (r, b) in bank["shifts"].items():
                at = base + SHIFT_RED_REL + 4 * WB_ENTRY[mode]
                buf[at] = (9 - r) & 0xFF
                buf[at + 2] = (9 - b) & 0xFF
            buf[base + MONO_MEMORY_REL] = bank["mono_memory"]
        for i in VOLATILE:
            buf[i] = self.rng.randrange(256)
        struct.pack_into("<I", buf, CHECKSUM, 0)
        s = sum(buf[PAYLOAD:]) - sum(buf[i] for i in VOLATILE)
        struct.pack_into("<H", buf, CHECKSUM, (s + K) & 0xFFFF)
        return bytes(buf)


# ----------------------------------------------------------------------------------------------
# What a correct analysis of this fake must report
# ----------------------------------------------------------------------------------------------

EXPECTED_REL = {
    "film_simulation": 0x64, "image_size": SIZE_REL, "image_quality": 0x32, "dynamic_range": 0x74,
    "d_range_priority": 0x76, "highlight": 0x7B, "shadow": 0x7D, "color": 0x77, "sharpness": 0x79,
    "clarity": 0x2E, "high_iso_nr": 0x2B, "color_chrome": 0x7F, "color_chrome_fx_blue": 0x80, "smooth_skin": 0x83,
    "grain": GRAIN_REL, "white_balance": -0x0F, "kelvin": -0x74, "wb_shift_red": SHIFT_RED_REL,
    "wb_shift_blue": SHIFT_RED_REL + 2, "mono_wc": 0x70, "mono_mg": 0x72, "lens_modulation_optimizer": 0x140,
    "color_space": 0x142,
}
EXPECTED_WIDTH = {"kelvin": 2, "grain": 2}
EXPECTED_TRANSFORM = {
    "highlight": "raw = 2 * value +4", "shadow": "raw = 2 * value +4", "sharpness": "raw = -1 * value +4",
    "clarity": "raw = 1 * value +6", "high_iso_nr": "raw = 1 * value +4", "kelvin": "raw = 1 * value +0",
    "wb_shift_red": "raw = -1 * value +9", "wb_shift_blue": "raw = -1 * value +9",
    "mono_wc": "raw = 1 * value +18", "mono_mg": "raw = 1 * value +18",
}


def _rel(n):
    return ("+" if n >= 0 else "-") + "0x%X" % abs(n)


def compare_profile(profile, cam, bank=7, check_bank=6):
    """Return a list of problems; empty means the analysis recovered the fake's layout. A setting the body lacks
    must be skipped, as the sweep skips a value it can't read."""
    problems = []

    def want(cond, msg):
        if not cond:
            problems.append(msg)

    lay = profile["layout"]
    want(profile["file"].get("size") == SIZE, "file size %r" % profile["file"].get("size"))
    want(profile["checksum"].get("offset") == "0x%X" % CHECKSUM, "checksum %r" % profile["checksum"])
    want(lay.get("name_relative") == _rel(NAME_REL), "name relative %r" % lay.get("name_relative"))
    want(lay.get("record_start_c1") == "0x%X" % cam.record_start(1), "C1 record %r" % lay.get("record_start_c1"))
    if check_bank is not None:
        want(lay.get("stride_measured") == "0x%X" % STRIDE, "stride %r" % lay.get("stride_measured"))
    lacks = {SWEEP_KEYS[code] for code in cam.absent if code in SWEEP_KEYS}
    for key, off in EXPECTED_REL.items():
        f = profile["fields"].get(key, {})
        if key in lacks:
            want(f.get("status") == "skipped" and f.get("reason") == "value unreadable: 0x200A DeviceProp Not Supported",
                 "%s, which the body lacks: %r" % (key, f))
            continue
        if f.get("status") != "mapped":
            problems.append("%s not mapped: %r" % (key, f.get("status")))
            continue
        want(f.get("relative") == _rel(off), "%s at %r, expected %s" % (key, f.get("relative"), _rel(off)))
        want(f.get("width") == EXPECTED_WIDTH.get(key, 1), "%s width %r" % (key, f.get("width")))
        if key in EXPECTED_TRANSFORM:
            want(f.get("transform") == EXPECTED_TRANSFORM[key], "%s transform %r" % (key, f.get("transform")))
    if "image_size" not in lacks:
        ratio = [x.get("relative") for x in profile["fields"].get("image_size", {}).get("also_changed", [])]
        want(_rel(RATIO_REL) in ratio, "image size's second byte not reported: %r" % ratio)
    sims = {int(v["wire"], 16): int(v["stored"], 16) for v in profile["fields"].get("film_simulation", {}).get("values", [])}
    want(sims == SIM_CODE, "film simulation codes %r" % sims)
    refused = {r["wire"] for r in profile["fields"].get("dynamic_range", {}).get("refused", [])}
    want(refused == {"0x190"}, "DR refusals %r" % refused)
    wb_refused = {r["wire"] for r in profile["fields"].get("white_balance", {}).get("refused", [])}
    want(wb_refused == {"0x8009", "0x800A"}, "WB refusals %r" % wb_refused)
    day = profile["wb_shift_entries"].get("0x4", {})
    want(day.get("red", {}).get("relative") == _rel(SHIFT_RED_REL + 4 * WB_ENTRY[0x0004]),
         "Daylight red entry %r" % day.get("red"))
    residue = {r.get("relative") for r in (profile.get("residue") or {}).get("changed_offsets", [])}
    want(residue == {_rel(MONO_MEMORY_REL)}, "residue %r (expected only the mono memory byte)" % residue)
    for k in [bank] + ([check_bank] if check_bank is not None else []):
        a, b = copy.deepcopy(cam.banks[k]), copy.deepcopy(cam.initial_banks[k])
        a.pop("mono_memory"), b.pop("mono_memory")
        want(a == b, "bank C%d not restored" % k)
    want(cam.selector == cam.initial_selector, "selector %d, expected %d" % (cam.selector, cam.initial_selector))
    return problems
