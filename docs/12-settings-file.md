# 12. The settings backup file

In **USB RAW CONV./BACKUP RESTORE** mode the camera exposes its settings as one object, the file `GetObject(0)` returns; [backup and restore](01-transport.md#settings-backup-and-restore) gives the operations and what other projects report about them. The file holds every custom-setting bank, so editing a bank's record and restoring the file is a second way to write a recipe. On the X100F and X-T3, which grawji reports lack the [bank properties](04-custom-slots.md#how-many-banks), that project writes banks this way. [Published: grawji]

This chapter describes the file of one X-T50 on firmware 1.32: its header, where each bank's record sits, where each bank setting is stored and how, and the checksum. It comes from mapping the file over USB. No file was uploaded to the camera in that mapping, so the layout alone doesn't establish that the camera accepts an edited file; the edited files an X-T50 has taken over Bluetooth are in [what the X-T50 did](13-bluetooth-backup.md#what-the-x-t50-did). Another body or firmware can lay the file out differently: [published layouts](#compared-with-published-layouts) for the X100VI and X-T5 do, and so does the file of an [X-E5 its owner mapped](#x-e5-from-an-owners-mapping-runs).

## How it was measured

[`settings_mapper.py`](../tools/settings_mapper.py) wrote one bank setting at a time to C7 through the bank properties, downloaded the file after each write, and attributed the bytes that changed to the setting written. It restored C7 after each setting and checked the restore field by field. Five runs on 2026-11-16, all in one sitting: two read-only surveys of three downloads each, a quick and a standard sweep of C7 that also wrote C6's name once, and a Lens Modulation Optimizer run after a lens change. 406 downloads in all. [Measured: X-T50 fw 1.32, 2026-11-16]

The operator reported **AUTO UPDATE CUSTOM SETTING** Off for the three map runs and the lens attached for each: a Sigma 18-50mm f/2.8 DC DN Contemporary, then a Fujifilm XF 23mm f/2.8 R WR for the Lens Modulation Optimizer run. Image format and the shooting bank weren't recorded, and neither was ISO, but every download holds C7's: `15` at C7 + `0xA2`, ISO 800 in the [ISO codes](#fields) measured later. The [evidence package](../evidence/xt50-20261116-settings-mapper/README.md) holds every step, response and byte change of the three map runs, without the files themselves.

ISO has no bank property, so its byte was found another way. On 2026-11-24, 40 read-only surveys of three downloads each, 120 downloads in all, had only C7's ISO changed between them, except where this paragraph says otherwise. The first 29 step through every value the item offers: L 64, 80, and 100, ISO 125 to 12800 in third stops, H 25600 and 51200, and AUTO1 to AUTO3. Seven more add a survey with nothing changed, repeats of four values, and ISO 800 straight after AUTO1 and after AUTO2. Four more follow a change of the live ISO that wasn't saved, a switch of the shooting bank to C6, a switch back to C7, and a last saved change. [Measured: X-T50 fw 1.32, 2026-11-24] The operator reported setting each ISO on the shooting screen, with C7 the shooting bank except for the C6 survey and **AUTO UPDATE CUSTOM SETTING** Off, then saving it into C7 with **EDIT/SAVE CUSTOM SETTING** › C7 › **SAVE THE CHANGES**, with the XF 23mm attached.

The originals of the 2026-11-24 surveys and the 2026-11-25 sweep are identified, by archive revision and SHA-256, in a [source inventory](../evidence/xt50-20261124-settings-mapper-sources.json); no sanitized package is published for them.

## The file

Every download was 70,524 bytes, and `GetObjectInfo(0)` reported object format `0x5000` and the same size. [Measured: X-T50 fw 1.32, 2026-11-16]

| Offset | Size | Contents |
|--|--|--|
| `0x00` | 16 | ASCII `FUJIFILMX-BACKUP` |
| `0x10` | 4 | ASCII `0100` |
| `0x14` | 32 | The model, `X-T50`, NUL-padded |
| `0x34` | 32 | The body's serial number in cleartext [Published: grawji] |
| `0x98` | 4 | u32 payload start, `0xA8` |
| `0xA0` | 4 | u32 payload length, `0x112D4`; start plus length is the file size |
| `0x108` | 4 | The [checksum](#checksum) |

Multi-byte values in the file are little-endian. The serial number makes every settings file personal data. The file holds more identifying data outside the banks: with the Sigma lens attached, `0xF6C6`–`0xF6D5` held a 16-byte ASCII string that was all zeros after the change to the XF 23mm. [Measured: X-T50 fw 1.32, 2026-11-16] Its meaning isn't established. Treat a settings file as private, and publish derived offsets and values rather than the file.

### Bytes that change on their own

Within each run, consecutive downloads with nothing written between them were byte-identical, and each map run's last download equaled its first. Between runs, with the tool writing nothing, bytes outside the bank records changed: `0xF6BC` between the two surveys; `0xF6BC`, `0xF6BD`, `0xF724`, and `0xF725` between the quick and the standard sweep; and across the lens change, the checksum and 25 other bytes between `0x10C` and `0xF725`, including the ASCII string above. [Measured: X-T50 fw 1.32, 2026-11-16] Between two Bluetooth backups 1 h 40 min apart, with two unchanged restores and a power cycle between them, the u16 at `0xF0` went from 301 to 144, and the checksum followed it ([checksum](#checksum)). [Measured: X-T50 fw 1.32, 2026-11-17] Two Bluetooth backups 53 s apart over one connection, with nothing done between them, differed only at `0xF724`, and the checksum stayed the same. [Measured: X-T50 fw 1.32, 2026-11-17] `0x910` read `06` in all 406 downloads of 2026-11-16 and in every Bluetooth backup kept from 2026-11-17. On 2026-11-21 it read `00` after two power cycles, each following a Bluetooth restore of a file holding `06`, and the checksum's low 16 bits were 6 lower; nothing else had changed apart from bytes the checksum doesn't follow. After a third restore and power cycle it stayed `06`, and over a power cycle with nothing written it stayed `00`. [Measured: X-T50 fw 1.32, 2026-11-21] On 2026-11-22 `0x910` read `06` in every kept backup. After a power cycle that followed a Bluetooth restore of an edited file, `0x90F` changed and the checksum followed it; after a second such restore and power cycle that day it didn't change. `0xF727`, inside a span the checksum leaves out, read `40` in some backups that day and `60` in others, and changed with the checksum unchanged in downloads straight after two restores. [Measured: X-T50 fw 1.32, 2026-11-22] Across the 2026-11-24 ISO surveys, `0xF724` changed in 36 of the 39 pairs of consecutive surveys, `0x90F` in 4, and `0xEC` and `0xF0` together once; the checksum followed `0x90F`, `0xEC`, and `0xF0`, not `0xF724`. Two surveys 14 min apart with nothing changed between them differed at `0x90F`, `0xF6BC`–`0xF6BD`, and `0xF724`. Within each survey the three downloads were byte-identical. `0x910` read `06` while C7 was the shooting bank, `05` after the operator switched the shooting bank to C6, and `06` again after the switch back, with no bank byte changing. [Measured: X-T50 fw 1.32, 2026-11-24] That fits `0x910` holding the shooting bank, counted from 0. [Inferred] The shooting bank wasn't recorded on 2026-11-21, so whether that day's `00` meant C1 isn't known. In ten Bluetooth backups from 2026-12-20 to 2026-12-25 it read `02`, `03`, `04`, `06`, and once `07`, and the checksum followed each change. The `07` came in a backup 38 s after one that read `03`, with a restore of a file holding `03` between them; the only other bytes outside the banks that changed besides the checksum lie in the spans it leaves out. [Measured: X-T50 fw 1.32, 2026-12-20, 2026-12-21, 2026-12-23, 2026-12-24, 2026-12-25] Counted from 0, C1–C7 end at `06`, so `07` names no bank: either the byte also takes a value for some other state, or it holds something else. [Inferred] The shooting bank wasn't recorded for any of the ten. On 2026-11-25, after a power cycle that followed a Bluetooth restore of an edited file, `0x90F` changed again with the checksum following it, and `0xF6BE`, inside a span the checksum leaves out, changed as well. [Measured: X-T50 fw 1.32, 2026-11-25] On 2026-12-07, `0xF6C2`–`0xF6C5`, `0xF71E`, and `0xF728` changed between a download straight after a Bluetooth restore and one after a power cycle, in the two runs with photos taken between those downloads: two photos in the earlier run, one in the later. All three places lie in the spans the checksum leaves out, and in the later run the checksum still read as in the file sent. In a run minutes before the later one, with no photo, the download after the power cycle differed from the file sent only at `0xF6BC`–`0xF6BE` and `0xF724`, and the three places differed in none of the comparisons kept from earlier Bluetooth restores. In that run and the later one, a restore of the backup taken before the edit, which held other values at the places that had changed, didn't put them back: `0xF6BC`–`0xF6BE`, `0xF6C2`–`0xF6C5`, `0xF71E`, and `0xF728` read the same just before that restore and straight after it. [Measured: X-T50 fw 1.32, 2026-12-07] That fits the camera writing the three places when it takes a photo, but no run changed only that. [Inferred] Compare two downloads expecting these to differ. Their meaning isn't established beyond that, and neither is what made the camera write `0x910` or `0x90F` after restores and power cycles.

## Bank records

C1–C7 are the last seven `0x400`-aligned blocks of the file: C7's record starts at `0x11000`, and C*n*'s at `0xF800 + (n − 1) × 0x400`. Writing C6's name moved bytes exactly `0x400` before C7's name. [Measured: X-T50 fw 1.32, 2026-11-16] Only C6 and C7 were written. A USB read of every bank's 23 properties and name, and a Bluetooth backup 88 s later with nothing written between, agree at those positions: each of C1–C7 decodes from its record, by the offsets and stored forms below, to the values and name the USB read gave, and no two banks held the same name or more than 18 of the same values. [Measured: X-T50 fw 1.32, 2026-11-22] A USB read agreed with a Bluetooth backup in every bank again after a client had edited C1, C3, C4, C5, and C7 at these positions over Bluetooth ([what the X-T50 did](13-bluetooth-backup.md#what-the-x-t50-did)). [Measured: X-T50 fw 1.32, 2026-12-07] One agreed in every bank with a file a client had sent the day before, which edited C2–C7 in one upload. [Measured: X-T50 fw 1.32, 2026-12-26] Some bank settings are stored before the record's start; their offsets below are negative.

### Fields

Offsets are from the start of the bank's record. "Written" is the bank property's value as [value encodings](03-encodings.md) gives it, and "stored" the byte the file held afterward. Every row but ISO is [Measured: X-T50 fw 1.32, 2026-11-16], from C7's writes; C6's name confirms the spacing, and the same offsets and forms decode C1–C6 for the values those banks held ([bank records](#bank-records)). The Kelvin and toning rows add a 2026-11-25 sweep of every value, tagged in the row. ISO has no bank property; its row comes from the 2026-11-24 ISO surveys and carries its own tag.

| Property | Setting | Offset | Size | Written → stored |
|--|--|--|--|--|
| `0xD18D` | Name | +`0x1EA` | | ASCII, then a NUL. 8- and 25-character names were stored in full, each followed by `00`; an 8-character name written over a 17-character one left `00` through the old name's last character |
| `0xD18E` | Image Size | +`0x2C`, +`0x2E` | 1 + 1 | Size at +`0x2C`, aspect ratio at +`0x2E`. `1` (S 3:2) → `02`, `01`; `4` (M 3:2) → `01`, `01`; `7` (L 3:2) → `00`, `01`; `8` (L 16:9) → `00`, `02`; `9` (L 1:1) → `00`, `03` |
| `0xD18F` | Image Quality | +`0x2F`, −`0x4C` | 1 + 1 | Quality at +`0x2F`, file type at −`0x4C`. `1` (RAW) → `04`, `01`; `2` (FINE) → `00`, `00`; `3` (NORMAL) → `01`, `00`; `4` (FINE+RAW) → `02`, `02`; `5` (NORMAL+RAW) → `03`, `02` |
| `0xD190` | Dynamic Range | +`0x71` | 1 | `100` → `01`, `200` → `02`, `400` → `03`, `0xFFFF` (Auto) → `00` |
| `0xD191` | D-Range Priority | +`0x73` | 1 | `0` (Off) → `04`, `1` (Weak) → `03`, `2` (Strong) → `02`, `0x8000` (Auto) → `00` |
| `0xD192` | Film Simulation | +`0x61` | 1 | See [film simulation codes](#film-simulation-codes) |
| `0xD193` | Monochromatic Color, warm–cool | +`0x6D` | 1 | 18 − menu value, for every value from −18 to +18 (`24`–`00`); −18, −10, −1, 0, 1, 10, and 18 are `24`, `1C`, `13`, `12`, `11`, `08`, `00`. Every value [Measured: X-T50 fw 1.32, 2026-11-25] |
| `0xD194` | Monochromatic Color, magenta–green | +`0x6F` | 1 | 18 − menu value, for every value from −18 to +18. Every value [Measured: X-T50 fw 1.32, 2026-11-25] |
| `0xD195` | Grain Effect | +`0x7E`, +`0x7F` | 1 + 1 | Strength at +`0x7E` (Strong `00`, Weak `01`, Off `02`), size at +`0x7F` (Small `00`, Large `01`). `2`–`5` → Weak Small `01 00`, Strong Small `00 00`, Weak Large `01 01`, Strong Large `00 01`. `1` (Off) over Strong Large → `02 01`: the size byte kept Large, and the property read back `7` |
| `0xD196` | Color Chrome Effect | +`0x7C` | 1 | `1` (Off) → `00`, `2` (Weak) → `01`, `3` (Strong) → `02` |
| `0xD197` | Color Chrome FX Blue | +`0x7D` | 1 | `1` (Off) → `00`, `2` (Weak) → `01`, `3` (Strong) → `02` |
| `0xD198` | Smooth Skin Effect | +`0x80` | 1 | `1` (Off) → `00`, `2` (Weak) → `01`, `3` (Strong) → `02` |
| `0xD199` | White Balance | −`0x12` | 1 | `0x2` Auto → `00`, `0x8020` Auto White Priority → `01`, `0x8021` Auto Ambience Priority → `02`, `0x4` Daylight → `03`, `0x8006` Shade → `04`, `0x8001`–`0x8003` Fluorescent 1–3 → `05`–`07`, `0x6` Incandescent → `08`, `0x8` Underwater → `09`, `0x8007` Color temperature → `0A`, `0x8008`–`0x800A` Custom 1–3 → `0B`–`0D` |
| `0xD19A`, `0xD19B` | White balance shift, red and blue | See [white balance shifts](#white-balance-shifts) | 1 each | 9 − shift, for every shift from −9 to +9 |
| `0xD19C` | Color temperature | −`0x74` | 2 | The Kelvin value as a little-endian u16, for every value from 2500 to 10000 in steps of 10 (2500 `C4 09`, 10000 `10 27`). Every value [Measured: X-T50 fw 1.32, 2026-11-25] |
| `0xD19D` | Highlight Tone | +`0x78` | 1 | 2 × menu value + 4, for −2 to +4 in half steps (`00`–`0C`) |
| `0xD19E` | Shadow Tone | +`0x7A` | 1 | 2 × menu value + 4, for −2 to +4 in half steps |
| `0xD19F` | Color | +`0x74` | 1 | −4 → `0A`, −3 → `09`, −2 → `07`, −1 → `08`, 0 → `00`, +1 → `06`, +2 → `05`, +3 → `04`, +4 → `03` |
| `0xD1A0` | Sharpness | +`0x76` | 1 | 4 − menu value, for −4 to +4 |
| `0xD1A1` | High ISO NR | +`0x28` | 1 | Menu value + 4, for −4 to +4 |
| `0xD1A2` | Clarity | +`0x2B` | 1 | Menu value + 6, for −5 to +5 |
| `0xD1A3` | Lens Modulation Optimizer | −`0x47` | 1 | `1` (On) → `00`, `2` (Off) → `01`; mapped with the XF 23mm attached |
| `0xD1A4` | Color Space | −`0x49` | 1 | `1` (sRGB) → `00`, `2` (Adobe RGB) → `01` |
| none | ISO | +`0xA2`, +`0xA5` | 1 + 1 | Set on the camera for these codes; no bank property writes it. Code at +`0xA2`: L 64 `0C`, L 80 `0D`, L 100 `0E`, 125 `26`, 160 `27`, 200 `0F`, 250 `10`, 320 `11`, 400 `12`, 500 `13`, 640 `14`, 800 `15`, 1000 `16`, 1250 `17`, 1600 `18`, 2000 `19`, 2500 `1A`, 3200 `1B`, 4000 `1C`, 5000 `1D`, 6400 `1E`, 8000 `1F`, 10000 `20`, 12800 `21`, H 25600 `22`, H 51200 `23`, AUTO1 `01`, AUTO2 `02`, AUTO3 `03`. +`0xA5` read `01`, `02`, and `03` at AUTO1–AUTO3, and `03` at every fixed value, including one set straight after AUTO1 or AUTO2. [Measured: X-T50 fw 1.32, 2026-11-24] |

Image Size and Image Quality each occupy two bytes, so an editor writes both. Other values a property takes, such as the 4:3 and 5:4 image sizes, weren't written; their stored form is unmeasured. The Kelvin and toning rows rest on a 2026-11-25 sweep that wrote all 751 Kelvin values and all 37 values per toning axis to C7; every write was accepted and read back as written, and the checksum rule held on all 832 pairs of consecutive downloads. [Measured: X-T50 fw 1.32, 2026-11-25] The camera also took toning written into the file: with C1's film simulation changed to Monochrome in the same restore, +`0x6D` changed to `10` and +`0x6F` to `13`, warm–cool +2 and magenta–green −1, the next backup held both, and a USB read gave `20` and −10 ([what the X-T50 did](13-bluetooth-backup.md#what-the-x-t50-did)). [Measured: X-T50 fw 1.32, 2026-12-07] It took toning beside a color simulation too: C5, put back to PROVIA with `0C` and `19`, +6 and −7, held both in the next backup, and a USB read the next day, after another edit of C5 that left them alone, gave `60` and −70. [Measured: X-T50 fw 1.32, 2026-12-24, 2026-12-25] Kelvin values off the 10 K grid or outside 2500–10000 weren't written.

The ISO codes don't follow ISO order: 125 and 160 come after H 51200, and `24` and `25` weren't seen, so compare codes through the table, not by size. Repeats of L 100, L 64, AUTO1, AUTO2, and ISO 800 gave the same codes. Outside the banks, `0x92C` held the same code as C7 + `0xA2` after every saved change but two: the first survey (L 64), where it held `01`, and the repeat of L 100, where it held L 64's `0C`. With the live ISO changed to 3200 on the shooting screen and not saved, it took `1B` and C7 kept `15`; switching the shooting bank to C6, also at `15`, and back to C7 left it at `1B`. [Measured: X-T50 fw 1.32, 2026-11-24] So it isn't the shooting bank's stored ISO, and it isn't a copy of C7's: in every download of 2026-11-16 it held `14` and C7 held `15`, and in a Bluetooth backup of 2026-11-22 it held `18`, a code no bank held. [Measured: X-T50 fw 1.32, 2026-11-16, 2026-11-22] What it holds isn't established.

The camera took an ISO code a client wrote into the file. With C7 saved at ISO 125 in the camera, a file with C7 + `0xA2` changed from `26` to `13`, the code for ISO 500, and the checksum changed by the [incremental rule](#checksum) was restored over Bluetooth; nothing else was changed, and C7 + `0xA5` stayed as it was. The operator then read ISO 500 for C7 in the camera's menu, and a backup after the camera was switched off and on returned C7 as written. A second restore made the same change together with eight of C7's other settings and its name, and a photo taken on C7 afterward recorded ISO 500. [Measured: X-T50 fw 1.32, 2026-12-07] [What the X-T50 did](13-bluetooth-backup.md#what-the-x-t50-did) gives both runs. Those two runs wrote only that change, on that bank. `0x92C` read the same before each edit, straight after each restore, and after each power cycle. [Measured: X-T50 fw 1.32, 2026-12-07] C3 took `26` changed to `13`, `13` put back to `26`, and `27`, ISO 160, changed to `10`, ISO 250, in later restores. [Measured: X-T50 fw 1.32, 2026-12-13, 2026-12-15] C1 took `27` changed to `13`, `13` put back to `27`, and `27` changed to `13` again. [Measured: X-T50 fw 1.32, 2026-12-07] No AUTO, L, or H code was written in any of these restores, no other standard value, and no bank but C1, C3, and C7. `0x92C` read `26` in every backup kept from before C1's first change to after its last. [Measured: X-T50 fw 1.32, 2026-12-07]

A bank's Dynamic Range byte stayed at DR200 when its ISO was set below 250 in the camera. C3 + `0x71` kept `02` when C3's ISO was changed from AUTO1 to 125, from 125 to 160, and from 250 to 160; over USB a bank takes DR200 at ISO 250 and refuses it at 125 ([ISO gating](04-custom-slots.md#iso-gating)). With `02` stored at ISO 160, the camera showed C3 at DR100, by the notes kept of the run, and after C3 was set to AUTO1 in the camera the byte held `01` ([what the X-T50 did](13-bluetooth-backup.md#what-the-x-t50-did)). [Measured: X-T50 fw 1.32, 2026-12-13, 2026-12-14, 2026-12-15] C1 kept `03`, DR400, at +`0x71` and `03`, Weak, at +`0x73` when its ISO went from AUTO2 to 160 between two restores, a change no kept restore had written, and took a restore that put the same two values back beside ISO 160. [Measured: X-T50 fw 1.32, 2026-12-07]

### Film simulation codes

The byte at +`0x61`, for each `0xD192` value written [Measured: X-T50 fw 1.32, 2026-11-16]:

| Written | Simulation | Stored | Written | Simulation | Stored |
|--|--|--|--|--|--|
| `1` | PROVIA | `01` | `11` | Classic Chrome | `0F` |
| `2` | Velvia | `04` | `12` | ACROS | `16` |
| `3` | ASTIA | `02` | `13` | ACROS + Ye | `18` |
| `4` | PRO Neg. Hi | `0E` | `14` | ACROS + R | `17` |
| `5` | PRO Neg. Std | `0D` | `15` | ACROS + G | `19` |
| `6` | Monochrome | `09` | `16` | ETERNA | `13` |
| `7` | Monochrome + Ye | `0B` | `17` | Classic Neg. | `10` |
| `8` | Monochrome + R | `0A` | `18` | ETERNA Bleach Bypass | `14` |
| `9` | Monochrome + G | `0C` | `19` | Nostalgic Neg. | `11` |
| `10` | Sepia | `06` | `20` | REALA ACE | `12` |

Two more bytes follow the simulation family. Writing an ACROS simulation (`12`–`15`) set +`0x64` to the same stored code, and writing Monochrome or a Monochrome filter (`6`–`9`) set +`0x67` to the same stored code; Sepia and the color simulations changed neither. [Measured: X-T50 fw 1.32, 2026-11-16] They behave like the variant the menu last used in each family. [Inferred] In the sweeps no bank property other than Film Simulation moved them, and the standard sweep's last download equaled its first. [Measured: X-T50 fw 1.32, 2026-11-16] A restore made through the bank properties may still leave them changed, because writing back a simulation of another family doesn't reset them. [Inferred]

### White balance shifts

Each white balance mode keeps its own shift pair. Mode entry *n*'s red shift is at −`0x10` + 4*n* and its blue shift two bytes later, each stored as 9 − shift. The fourteen entries, *n* = 0–13, are Auto, Auto White Priority, Auto Ambience Priority, Custom 1, Custom 2, Custom 3, Color temperature, Daylight, Shade, Fluorescent 1, Fluorescent 2, Fluorescent 3, Incandescent, and Underwater. The shift written through `0xD19A` and `0xD19B` lands in the entry of the bank's current mode. [Measured: X-T50 fw 1.32, 2026-11-16]

Writing a Kelvin value cleared the Color temperature entry's shift. C7 held Color temperature at 4500 K with a shift of R −1, B −3; after a `0xD19C` write of 2500 the file held 2500 K and that entry's shift as 0, 0, in both the quick and the standard sweep. [Measured: X-T50 fw 1.32, 2026-11-16] Again on 2026-11-25: C7 held 6500 K under Shade with the Color temperature entry at R −1, B −4, and the first Kelvin write, 2500, left that entry 0, 0; the bank restore, which writes the current mode's shift, didn't put it back. [Measured: X-T50 fw 1.32, 2026-11-25] Neither run read `0xD19A` or `0xD19B` between the Kelvin write and the next write, so what the properties reported isn't recorded. A writer that sets both should write the Kelvin value before the shift.

A file restored over Bluetooth can carry both. One that changed C3's Kelvin value from 5500 to 4500 and its Color temperature entry from 0, 0 to R −1, B −3 was taken, the next backup held both as written, and a USB read gave both ([what the X-T50 did](13-bluetooth-backup.md#what-the-x-t50-did)). [Measured: X-T50 fw 1.32, 2026-12-07] Files that changed both in C5 and in C7 were taken and the next backup held them as written, and a USB read gave both after one that changed them in C2. [Measured: X-T50 fw 1.32, 2026-12-21, 2026-12-23, 2026-12-26]

## Checksum

The u32 at `0x108` is a checksum. Its high 16 bits read 0 in every download. Within a run, whenever a download differed from the one before it, its low 16 bits had changed by the sum of (new − old) over every other changed byte, mod 65536: in all 366 such pairs, 99 in the quick sweep, 265 in the standard sweep, and 2 in the Lens Modulation Optimizer run. [Measured: X-T50 fw 1.32, 2026-11-16] An editor can therefore update it from the bytes it changes, without the rest of the file:

```
low16(0x108) += Σ (new byte − old byte) over the edited bytes, mod 65536
```

A rename in the camera's own menu followed the rule too. Between two Bluetooth backups, one character of C7's name rose by 3, the u16 at `0xF0` went from 301 to 144 (+98 over its two bytes), and the checksum's low 16 bits rose by 101; its high half stayed 0. `0xF6BC`–`0xF6BD` and `0xF724` changed as well, inside the spans below that the checksum doesn't follow. Two unchanged restores and at least one power cycle fell between the backups. [Measured: X-T50 fw 1.32, 2026-11-17]

So did 35 ISO changes saved into C7 from the shooting screen, a live ISO change, two switches of the shooting bank, and a pair of surveys with nothing changed: in every pair of consecutive surveys the low 16 bits moved by the sum over the changed bytes outside the spans below, `0x92C`, `0xEC`, `0xF0`, `0x90F`, and `0x910` included, and the high half stayed 0. [Measured: X-T50 fw 1.32, 2026-11-24]

So did a Sharpness change in the camera's menu, with no restore or power cycle between the backups, about 5 min apart. C7's Sharpness went from −1 to −2: the byte at C7 + `0x76` rose from 5 to 6, as 4 − menu value gives, and the checksum's low 16 bits rose by 1. `0xF0` didn't change, and the only other byte that did was `0xF724`. [Measured: X-T50 fw 1.32, 2026-11-17]

The whole-file form, the low 16 bits equal to a byte sum over `0xA8` to the end, leaving out `0x108`–`0x10B`, plus a constant, held within each run with one constant per run. Across runs the constant differed, because the bytes that changed on their own at `0xF6BC`–`0xF6D5`, `0xF724`, and `0xF725` changed without the checksum following them. With `0xF6BC`–`0xF6D5` and `0xF71E`–`0xF729` also left out, one constant fits all 406 downloads, and the incremental rule, with those spans left out, also holds for the three changes between runs. The lens change's other bytes, from `0x10C` to `0x8D5`, were covered. [Measured: X-T50 fw 1.32, 2026-11-16] Those spans are the bytes seen to change on their own, widened to dialin-tools' excluded spans for the X100VI, so their exact boundaries are unproven. [Inferred] Three more places inside them, `0xF6C2`–`0xF6C5`, `0xF71E`, and `0xF728`, have since changed with the checksum unchanged ([bytes that change on their own](#bytes-that-change-on-their-own)). [Measured: X-T50 fw 1.32, 2026-12-07] `0xF71F` rose by one between a file sent on 2026-12-24 and a backup the next day, and the checksum's change between the two is the sum over the other bytes that changed, without it. [Measured: X-T50 fw 1.32, 2026-12-25] The constant isn't published here; it may depend on the body, and the incremental rule doesn't need it.

The rule covers a file with several banks edited at once: the checksum moves by the sum over every bank's changes. In seven files that edited five, six, or seven banks it did, and the X-T50 took each. One edited all seven, whose changes summed to −1079, 750, −776, −254, −344, 344, and −182, and its low 16 bits went from `0xD008` to `0xCA03`, down 1541. [Measured: X-T50 fw 1.32, 2026-12-21, 2026-12-24, 2026-12-25] With the spans above left out, the rule also held between each file sent from 2026-12-20 to 2026-12-24 and the next Bluetooth backup, nine pairs from 38 s to 46 h apart, four of them with other bytes changed both in and outside the banks. [Measured: X-T50 fw 1.32, 2026-12-21, 2026-12-23, 2026-12-24, 2026-12-25]

Every edited file the X-T50 is recorded as taking over Bluetooth had its checksum updated by this rule ([edited restores](13-bluetooth-backup.md#what-the-x-t50-did)). An upload of its own file with the checksum's low byte one too high ended with transaction state `00 00 FF FF` where those ended `05 00 FF FF`, and a download afterwards held the original checksum. [Measured: X-T50 fw 1.32, 2026-11-21] That is consistent with the camera checking the checksum on restore and refusing the file, but doesn't establish it: it was tried once, and the download can't tell a refused file from an ignored one or from one taken with the checksum recomputed. grawji reports `0x200F` for a stale checksum on an X-T3. [Published: grawji]

## Camera behavior seen while mapping

- **Lens Modulation Optimizer depends on the lens.** With the Sigma 18-50mm attached, writes of `1` and `2` to `0xD1A3` answered `0x201C`, including `2`, the value C7 already held, in both sweeps. With the XF 23mm attached, both were accepted and read back. [Measured: X-T50 fw 1.32, 2026-11-16]
- **Grain Off keeps the size.** `1` written over Strong Large read back `7`, and the file kept size Large. [Measured: X-T50 fw 1.32, 2026-11-16] That matches the grain read and write sets in [value encodings](03-encodings.md#0xd195-grain-effect).
- **DR400 was accepted** on C7 in the standard sweep, the only one that wrote it. C7 + `0xA2` held `15`, ISO 800 in the [ISO codes](#fields), in every download of the day. [Measured: X-T50 fw 1.32, 2026-11-16] That's above the 4× base that [ISO gating](04-custom-slots.md#iso-gating) gives for DR400.

## Compared with published layouts

dialin-tools publishes an X100VI fw 1.10 map of the same file ([`FUJIFILM-PROTOCOL.md` §4](https://github.com/maam00/dialin-tools/blob/848a651c926a44c6f7b5bc1d1f44b27e8a50b959/docs/FUJIFILM-PROTOCOL.md?plain=1#L533-L695)), and cites helios for an X-T5 one. [Published: dialin-tools] The X-T50 file agrees with the X100VI's on the file size, the header layout, the record positions of C1–C7, the checksum's position and its incremental behavior, Kelvin at −`0x74`, and the stored codes dialin-tools marks as hardware-verified. The record fields differ: most X-T50 settings sit 3 bytes before the X100VI's (film simulation at +`0x61` against +`0x64`, white balance at −`0x12` against −`0x0F`), the name sits at +`0x1EA` against +`0x1E5`, and the X100VI map has no second image-quality byte.

Where dialin-tools marks a code a hypothesis, the X-T50 sometimes stores another one: Color −2, −3, and −4 are `07`, `09`, and `0A` here against the guessed `09`, `0A`, and `0B`, and Monochromatic Color is stored as 18 − value here against the guessed value + 18. These are measurements of a different body, so they don't show the X100VI guesses wrong. The comparison is reproducible with the mapper's `--expect` option and [the X100VI expectations file](../tools/expectations/x100vi-fw110.dialin.json).

For the X-T5, dialin-tools cites helios: a checksum at `0xE8` with a constant of `0xF936`, and a name at +`0x1CF`. [Published: dialin-tools, citing helios] The X-T50's checksum position and name offset differ from those.

### X100VI, as fujikit publishes it

fujikit publishes a map of the X100VI's file from one body on firmware 1.10 and 1.31, observed from 2026-10-09 to 2026-12-04 ([`FUJIFILM-PROTOCOL.md` §4](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md?plain=1#L561-L757), [`SETTINGS-FILE-MAP.md` §1–3](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/SETTINGS-FILE-MAP.md?plain=1#L48-L316)). Its fw 1.10 rows give the same offsets, codes, and dates as the dialin-tools map above, published from the same account: they are one source, not two. fujikit labels every row. It calls a row hardware-verified when a controlled change on its X100VI moved that byte or a USB read-back matched it; consistent when the byte decodes to legal values and agrees with other evidence but was never changed alone; and a hypothesis when it comes from helios's X-T5 layout, moved by the nearest shift fujikit pins, or from a pattern in its downloads. Below, a hardware-verified row carries fujikit's body, firmware, and date, and a consistent row or a hypothesis is [Published: fujikit, inferred]. None of it is measured by this project, and fujikit's rule is never to apply its fw 1.10 offsets, codes, or checksum model to another model or firmware. [Published: fujikit]

On firmware 1.31 the file keeps its 70,524 bytes, the header layout, and C1–C7's record positions, and two characters of the identity string at `0x34` differ between the one body's fw 1.10 and fw 1.31 files. [Published: fujikit, X100VI fw 1.10 and 1.31 hardware report] fujikit reads each record as starting at −`0x84`, where four equal u32 values sit, and ending at +`0x37C`, where C7's ends the file. [Published: fujikit, inferred]

The X100VI took its own file restored over USB unchanged, and after a power cycle all seven banks read back the same; 13 bytes outside the banks differed: 2 of the checksum's low half, 5 that change on their own, 5 at `0x15BE`, empty until that first restore, and 1 at `0x6E8`. It took edited files with the checksum's low 16 bits moved by the [incremental rule](#checksum), from 5 to 304 changed bytes inside C1–C7's records, and every edited byte read back as written across power cycles. After an upload, switching to another bank and back put the edited bank's settings in use. [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03 to 2026-12-04] Leaving out `0x108`–`0x10B`, `0xF6BC`–`0xF6C5`, and `0xF71E`–`0xF729`, one checksum constant fit all ten fw 1.31 downloads over two days, across bank edits, changes outside the banks, and three uploads, and differed from fw 1.10's. [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03 to 2026-12-04] fujikit calls those spans' exact boundaries unproven, tried no edit outside the records, and provoked no refusal, so what the X100VI answers to a bad checksum isn't reported. [Published: fujikit]

Most per-bank settings outside the recipe were verified on firmware 1.31 by restoring files over USB with each candidate byte changed on a different set of banks, then reading the camera's menus from a video; a few by changing one setting in the menu and comparing downloads. [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03 to 2026-12-04]

The bank settings with a property, with offsets from the start of the bank's record as in [fields](#fields):

| Property | Setting | Offset | Menu value → stored | Evidence |
|--|--|--|--|--|
| `0xD18D` | Name | +`0x1E5` | ASCII, NUL-padded, in a 26-byte field: at most 25 characters | [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09, 2026-10-13] |
| `0xD18E` | Image Size | +`0x2F`, +`0x31` | Size at +`0x2F`: L `00`, M `01`, S `02`. Aspect ratio at +`0x31`: 3:2 `01`, 16:9 `02`, 1:1 `03`; 4:3 and 5:4 unknown | [Published: fujikit, inferred]: agrees with `0xD18E` read over USB |
| `0xD18F` | Image Quality | +`0x32`, −`0x4B` | Quality at +`0x32`: FINE `00`, NORMAL `01`, FINE+RAW `02`, NORMAL+RAW `03`, RAW `04`. File type at −`0x4B`: JPEG `00`, RAW `01`, RAW+JPEG `02` | `02` and `03` at +`0x32` [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-13], and restored over USB and read back through `0xD18F` [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; the rest [Published: fujikit, inferred] |
| `0xD190` | Dynamic Range | +`0x74` | DR100 `01`, DR200 `02`, DR400 `03`, Auto `00` | DR100–DR400 [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09]; Auto [Published: fujikit, inferred] |
| `0xD191` | D-Range Priority | +`0x76` | Off `04`, Weak `03`, Strong `02`, Auto `00` | Off [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09]; the rest [Published: fujikit, inferred] |
| `0xD192` | Film Simulation | +`0x64` | For all twenty, the code the X-T50 stores ([film simulation codes](#film-simulation-codes)) | Velvia, PRO Neg. Std, Classic Chrome, ACROS + Ye, ACROS + R, Nostalgic Neg., and REALA ACE [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09]; ETERNA and Classic Neg. agreed with a USB read-back [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; the other eleven [Published: fujikit, inferred] |
| `0xD193`, `0xD194` | Monochromatic Color | +`0x70`, +`0x72` | Magenta–green at +`0x70`, warm–cool at +`0x72`, each menu value + 18 | [Published: fujikit, inferred]; every bank held the neutral value [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| `0xD195` | Grain Effect | +`0x81`, +`0x82` | Strength at +`0x81`: Strong `00`, Weak `01`, Off `02`. Size at +`0x82`: Small `00`, Large `01` | [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09] |
| `0xD196` | Color Chrome Effect | +`0x7F` | Off `00`, Weak `01`, Strong `02` | [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09] |
| `0xD197` | Color Chrome FX Blue | +`0x80` | Off `00`, Weak `01`, Strong `02` | [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09] |
| `0xD198` | Smooth Skin Effect | +`0x83` | Off `00`, Weak `01`, Strong `02` | Off and Weak [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-04]; Strong [Published: fujikit, inferred] |
| `0xD199` | White Balance | −`0x0F` | Auto `00`, Auto White Priority `01`, Auto Ambience Priority `02`, Daylight `03`, Shade `04`, Fluorescent 1–3 `05`–`07`, Incandescent `08`, Underwater `09`, Color temperature `0A`, Custom `0B` | Auto, Daylight, and Color temperature [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09]; Auto Ambience Priority and Fluorescent 3 agreed with a USB read-back [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; the rest [Published: fujikit, inferred]. fujikit gives one Custom code; the X-T50 stores Custom 1–3 as `0B`–`0D` |
| `0xD19A`, `0xD19B` | White balance shift | −`0x0D` + 4*n*, −`0x0B` + 4*n* | 9 − shift, red then blue, one entry *n* per mode in the X-T50's order ([white balance shifts](#white-balance-shifts)) | Entries 0 (Auto), 6 (Color temperature), and 7 (Daylight) [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09]; 2 and 11 agreed with a USB read-back [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; the rest [Published: fujikit, inferred] |
| `0xD19C` | Color temperature | −`0x74` | The Kelvin value as a u16 | [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09], with 4350, 5200, and 6300 |
| `0xD19D` | Highlight Tone | +`0x7B` | 2 × menu value + 4 | [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09] |
| `0xD19E` | Shadow Tone | +`0x7D` | 2 × menu value + 4 | [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09] |
| `0xD19F` | Color | +`0x77` | −4 `0B`, −3 `0A`, −2 `09`, −1 `08`, 0 `00`, +1 `06`, +2 `05`, +3 `04`, +4 `03` | −1 to +3 [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09]; +4 agreed with a USB read-back [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; −2 to −4 [Published: fujikit, inferred] |
| `0xD1A0` | Sharpness | +`0x79` | 4 − menu value | [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09, 2026-10-13] |
| `0xD1A1` | High ISO NR | +`0x2B` | Menu value + 4 | −4 [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09]; the rest [Published: fujikit, inferred] |
| `0xD1A2` | Clarity | +`0x2E` | Menu value + 6 | [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-09] |
| `0xD1A3` | Lens Modulation Optimizer | Not placed | | fujikit lists several offsets where the X-T5's byte could fall and chooses none [Published: fujikit] |
| `0xD1A4` | Color Space | −`0x48` | sRGB `00`, Adobe RGB `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03, 2026-12-04] |
| none | ISO | Not placed | | See below |

Where both bodies' stored forms are recorded here, they agree, apart from Color −2 to −4 and Monochromatic Color, compared above; fujikit also gives Monochromatic Color's two axes in the other order. A match with the X-T50 doesn't confirm a code fujikit labels a hypothesis. fujikit places a second image-quality byte, at −`0x4B`, which the dialin-tools map lacks. It reports that a USB sweep on 2026-10-13, writing 15 simulations, logged bytes matching 13 of its inferred film simulation codes, and that it hasn't reviewed that log. [Published: fujikit] +`0x6A` changed from `09` to `0C` after a bank went through Monochrome + G and back to ACROS + Ye. [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-13] fujikit reads +`0x6A` as the Monochrome simulation the bank last used and +`0x67` as the ACROS one, like the X-T50's +`0x67` and +`0x64`. [Published: fujikit, inferred]

fujikit places no bank ISO. It counts the ISO dial's position among the controls on the body that a bank doesn't store, and places only the AUTO ISO presets below. [Published: fujikit, inferred] Whether an X100VI bank stores an ISO, and where, isn't established ([open questions](open-questions.md#settings-backup-file)).

The other per-bank settings fujikit places, which have no bank property:

| Offset | Setting | Stored | Evidence |
|--|--|--|--|
| −`0x52` | IS mode | Continuous `00`, Shooting only `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03, 2026-12-04] |
| −`0x4E` | Wrap focus point | Enable `00`, Disable `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-04] |
| −`0x4D` | AF illuminator | On `00`, Off `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| −`0x4A` | Focus check | On `00`, Off `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| −`0x47` | Long exposure NR | On `00`, Off `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-04] |
| −`0x45` | Corrected AF frame | On `00`, Off `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| −`0x44` | MF assist | Off `00`, Split `01`; the other modes untried | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-04] |
| −`0x3E` | Interlock MF assist and focus ring | Off `00`, On `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-04] |
| −`0x3A` | AF+MF | Off `00`, On `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03, 2026-12-04] |
| −`0x27` | ND filter | On `00`, Off `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| −`0x25` | Conversion lens | Off `00`, Wide `01`; Tele untried | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-04] |
| −`0x24` | Touch screen mode | Touch shooting `01`, AF `03`; Area and Off untried | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03, 2026-12-04] |
| −`0x22` | Operation sound | On `01`, Off `02` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x84` | Focus area mode | Wide/Tracking `00`, Single point `02`, Zone `03` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x88` | Focus area mode's ALL | Off `00`, On `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x9C` | Sports finder mode | On `00`, Off `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x9D` | Pre-shot ES | Unknown: `00` to `01` showed no change with the mechanical shutter | [Published: fujikit, inferred] |
| +`0x9E` | Self-timer | Off `00`, 2 s `01`, 10 s `02` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0xA0` | Save self-timer setting | Off `00`, On `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0xA1` | Self-timer lamp | Off `00`, On `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0xA2` | Pre-AF | On `00`, Off `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0xA3` | Release or focus priority, AF-S | Release `00`, Focus `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0xA4` | Release or focus priority, AF-C | Release `00`, Focus `01` | [Published: fujikit, inferred]: agrees with 14 photos |
| +`0xAA`–+`0xAC` | AUTO1–AUTO3 default sensitivity | One byte each, counting third stops down from 12800 `00` to 125 `14` | 125 [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; the rest [Published: fujikit, inferred] |
| +`0xAD`–+`0xAF` | AUTO1–AUTO3 maximum sensitivity | One byte each, counting whole stops down from 12800 `00`: 6400 `01`, and on | 12800 and 6400 [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; the rest [Published: fujikit, inferred] |
| +`0xB0`–+`0xB2` | AUTO1–AUTO3 minimum shutter speed | One byte each: 1/125 `0A`, 1/60 `0D`, AUTO `1A` | 1/125 and 1/60 [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; AUTO [Published: fujikit, inferred] |
| +`0xB7` | Interlock spot AE and focus area | Off `00`, On `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x100` | Interval priority mode | Off `00`, On `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x101` | RAW recording | Uncompressed `00`, Lossless `01`, Compressed `02` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x103` | JPEG or HEIF | JPEG `00`, HEIF `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-04] |
| +`0x104` | Flicker reduction | Off `00`, All frames `01`; First frame untried | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x11D` | Face/eye detection | Off `00`, On `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x123` | Subject detection, with face/eye detection off | On `00`, Off `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-04] |
| +`0x125` | AF point display | Off `00`, On `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x126` | Number of focus points | 117 `00`, 425 `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x127` | AF-C custom settings | Set 1–5 `00`–`04`, Set 6 (custom) `05` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; the sets' parameters at +`0x128`–+`0x13A` [Published: fujikit, inferred] |
| +`0x141` | Instant AF setting | AF-S `00`, AF-C `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| +`0x143` | Depth-of-field scale | Pixel `00`, Film format `01` | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-04] |
| +`0x144` | Shutter type | Mechanical `00`, also seen as `03`; Electronic `01`; mechanical plus electronic untried | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-04] |
| +`0x1FF` | 4 bytes of ASCII after the name, empty in every bank, where the X-T5 keeps a preset tag | | [Published: fujikit, inferred] |

The AUTO ISO bytes run three default sensitivities, then three maxima, then three minimum shutter speeds ([`SettingsMap.swift`](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/Sources/FujiKit/SettingsFile/SettingsMap.swift?plain=1#L365-L378)), confirmed on the shooting screens and in the photos' Exif data for the values tagged. [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] Across the video sweeps, which changed every byte from −`0x52` to +`0x15C` outside the tables, seven menu items never changed on any bank: **PHOTOMETRY**, **DIGITAL TELE-CONV.**, which **ISO AUTO SETTING** is active, **STORE AF MODE BY ORIENTATION**, the interval timer's exposure smoothing, **AF RANGE LIMITER**, and the **FLASH SETTING** rows. [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03 to 2026-12-04] fujikit leaves open whether they're stored outside the records, in tables those changes didn't reach, or set by the body's controls ([§2.2](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/SETTINGS-FILE-MAP.md?plain=1#L153-L164)). [Published: fujikit]

Outside the bank records:

| Offset | Contents | Evidence |
|--|--|--|
| `0x47` | The end of the identity string: it's one character shorter in a Bluetooth backup than in a USB download of the same state | [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-13] |
| `0xEC`, `0xF0`, `0xF1` | Changed when a bank was edited in the camera's menu, and didn't change back when the edit was undone. fujikit reads the checksum as covering them; their meaning isn't known | The changes [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-13]; the coverage [Published: fujikit, inferred] |
| `0x104` | `0x0243` on fw 1.10, one less on fw 1.31, which fujikit reads as tied to the firmware | [Published: fujikit, inferred] |
| `0x428`–`0x9A7` | The record's bytes in their order, with other bytes between. fujikit reads the block as the live shooting state, or as the settings in use with no custom setting selected plus what isn't per bank, hasn't settled which, and reads a restore as replacing it. After the uploads of 2026-12-03 its AUTO ISO bytes kept their old values while all seven banks' changed | The alignment and the readings [Published: fujikit, inferred]; the AUTO ISO bytes [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03] |
| `0x5B0`–`0x5FF` | 80 function codes in lists of 16, 12, 8, and 4, twice, which fujikit reads as quick-menu layouts | [Published: fujikit, inferred] |
| `0x6E8` | Changed across a power cycle after an identical file was uploaded | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; a control's position is fujikit's first explanation [Published: fujikit, inferred] |
| `0x8D9` | The selected custom setting, counted from 0: it held only 0 to 6, and read 1 after an outing whose last eight photos carry C2's settings | [Published: fujikit, inferred] |
| `0xC3D` | 8 bytes of ASCII, which fujikit reads as file-name prefixes | [Published: fujikit, inferred] |
| `0x15BE` | 5 bytes, empty until the first USB restore and the default folder-name suffix after it | [Published: fujikit, X100VI fw 1.31 hardware report, 2026-12-03]; that it's the folder-name suffix [Published: fujikit, inferred] |
| `0xF694` | A 20-character Base64 string, absent on fw 1.10 | [Published: fujikit, inferred] |
| `0xF6BC` | A u32 fujikit reads as the camera clock at power-on, in seconds since 2000-01-01: on nine downloads it tracked the download time to within minutes, stayed constant within a power-on, and moved after every power cycle | [Published: fujikit, inferred] |
| `0xF71E` | A u16 frame counter: it rose by the number of photos taken between downloads, and `0xF728` moved by the same amount | [Published: fujikit, inferred] |

`0xF6BC`–`0xF6C5` and `0xF71E`–`0xF729` changed between downloads with no setting changed, and after one photo only `0xF71E`, `0xF724`, `0xF725`, and `0xF728` did. [Published: fujikit, X100VI fw 1.10 hardware report, 2026-10-13] The X-T50's `0xF6BC`, `0xF71E`, and `0xF728` change on their own too ([bytes that change on their own](#bytes-that-change-on-their-own)); whether they hold what fujikit reads on the X100VI isn't established.

## X-E5, from an owner's mapping runs

The owner of an X-E5 on firmware 1.12 ran the [desktop mapper](../tools/README.md#desktop-mapper), version 0.1.0, on Windows through WPD on 2026-12-15 and again on 2026-12-20, and sent each run folder. Each time the mapper swept C1 with the standard value sets, wrote C2's name once, and put both banks back; the owner then set C1's ISO by hand through 29 values, with a download after each. The maintainers rebuilt a profile from each run with `settings_mapper.py analyze`, and an evidence package publishes each: [December 15](../evidence/xe5-20261215-settings-profile/README.md) and [December 20](../evidence/xe5-20261220-settings-profile/README.md). The second run's mapper tried one Monochromatic Color write before sweeping an axis, and that run places both axes, which the first could not. The two profiles agree on everything else below: every other offset, every stored code, and the checksum's position. Everything in this section is [Owner report: X-E5 fw 1.12, desktop-mapper settings map]: the owner's runs on the owner's camera, not a measurement by the maintainers. The ISO labels are the values the owner said they set. The first run records **AUTO UPDATE CUSTOM SETTING** as unknown for the sweep and the second as off; neither records a lens, image format, or shooting bank.

The file has the X-T50's size and header form: 70,524 bytes, version `0100`, the payload from `0xA8`, and the model field reading `X-E5`. The name written to C1 was found at `0xF9AD` and C2's `0x400` later, which fits seven records in the last seven `0x400`-aligned blocks, C1's at `0xF800`, as on the X-T50; only C1 and C2 were written. [Owner report: X-E5 fw 1.12, desktop-mapper settings map]

Nearly every field sits somewhere else. Offsets are from the start of the bank's record, as in [fields](#fields):

| Property | Setting | X-E5 | X-T50 |
|--|--|--|--|
| `0xD18D` | Name | +`0x1AD` | +`0x1EA` |
| `0xD18E` | Image Size | +`0x16`, and +`0x18` in two of the five writes | +`0x2C`, +`0x2E` |
| `0xD18F` | Image Quality | +`0x19`, and −`0x5E` in three of the five writes | +`0x2F`, −`0x4C` |
| `0xD190` | Dynamic Range | +`0x5C` | +`0x71` |
| `0xD191` | D-Range Priority | +`0x5E` | +`0x73` |
| `0xD192` | Film Simulation | +`0x4B` | +`0x61` |
| `0xD193` | Monochromatic Color, warm–cool | +`0x58`, in the second run | +`0x6D` |
| `0xD194` | Monochromatic Color, magenta–green | +`0x5A`, in the second run | +`0x6F` |
| `0xD195` | Grain Effect | +`0x69`, +`0x6A` | +`0x7E`, +`0x7F` |
| `0xD196` | Color Chrome Effect | +`0x67` | +`0x7C` |
| `0xD197` | Color Chrome FX Blue | +`0x68` | +`0x7D` |
| `0xD198` | Smooth Skin Effect | +`0x6B` | +`0x80` |
| `0xD199` | White Balance | −`0x2A` | −`0x12` |
| `0xD19A`, `0xD19B` | White balance shift, Auto entry | −`0x28`, −`0x26` | −`0x10`, −`0x0E` |
| `0xD19C` | Color temperature | −`0x7C` | −`0x74` |
| `0xD19D` | Highlight | +`0x63` | +`0x78` |
| `0xD19E` | Shadow | +`0x65` | +`0x7A` |
| `0xD19F` | Color | +`0x5F` | +`0x74` |
| `0xD1A0` | Sharpness | +`0x61` | +`0x76` |
| `0xD1A1` | High ISO NR | +`0x10` | +`0x28` |
| `0xD1A2` | Clarity | +`0x15` | +`0x2B` |
| `0xD1A3` | Lens Modulation Optimizer | −`0x59` | −`0x47` |
| `0xD1A4` | Color Space | −`0x5B` | −`0x49` |
| none | ISO | +`0x82` | +`0xA2` |

The stored forms are the X-T50's. For every value the sweeps wrote to the 20 settings above, Monochromatic Color aside, that the X-T50's standard sweep also mapped, 175 in all, the X-E5 stored the byte the X-T50 stored, the film simulation codes among them, and the linear forms are the same: Highlight and Shadow as 2 × value + 4, Sharpness as 4 − value, Clarity as value + 6, High ISO NR as value + 4, each white balance shift as 9 − shift, and Kelvin as the value in a little-endian u16, for 2500, 3000, 5300, 6500, and 10000 K. Lens Modulation Optimizer stored `00` for On and `01` for Off, as the X-T50 did in its own run. The fourteen white balance modes keep a shift pair each, in the X-T50's order, entry *n*'s red shift at −`0x28` + 4*n* and its blue shift two bytes later. A Grain write of `1` (Off) read back as `7`, as on the X-T50. [Owner report: X-E5 fw 1.12, desktop-mapper settings map]

Monochromatic Color is stored as 18 − value on both axes, the X-T50's form. The second run wrote −18, −10, −1, 0, 1, 10, and 18 to each, stored as `24`, `1C`, `13`, `12`, `11`, `08`, and `00`, the X-T50's bytes for those values, and each write moved one byte and the checksum. The other thirty values of each axis weren't written. [Owner report: X-E5 fw 1.12, desktop-mapper settings map]

Two more bytes moved with Film Simulation writes, +`0x4E` in three of them and +`0x51` in four in each run: 3 and 6 bytes after the simulation's byte, where the X-T50 keeps the ACROS and Monochrome family bytes. The second run's downloads name the writes. +`0x51` took `09`, `0B`, `0A`, and `0C` as Monochrome and its Ye, R, and G filters were written. +`0x4E` already held `16` when ACROS was written, took `18`, `17`, and `19` as ACROS + Ye, + R, and + G were written, and took `16` when ACROS was next written. Each is the simulation's own stored code, and no other simulation moved either byte. The profiles count the writes without naming them, so this comes from the archived downloads and isn't in a package. [Owner report: X-E5 fw 1.12, desktop-mapper settings map]

All 29 ISO values the owner set stored the X-T50's code for that value, from L 64 (`0C`) to H 51200 (`23`) and AUTO1–AUTO3 (`01`–`03`), at +`0x82`. The owner reported that the camera doesn't offer L 125. A byte at +`0x85` changed in three of those steps, 3 bytes after the code as the X-T50's +`0xA5` is. The profiles don't say which three; in the second run's downloads it read `03` at every fixed ISO and took `01`, `02`, and `03` at AUTO1, AUTO2, and AUTO3. [Owner report: X-E5 fw 1.12, desktop-mapper settings map]

The checksum is the u16 at `0x120`, not `0x108`. It followed the X-T50's incremental rule, moving by the byte sum of every other change, mod 65536, in all 202 pairs of downloads that differed in the first run and all 216 in the second, and its high half didn't change. No whole-file constant fitted with the exclusions the analysis tests. [Owner report: X-E5 fw 1.12, desktop-mapper settings map]

In the first run the camera refused every Monochromatic Color write: seven values to `0xD193` and seven to `0xD194`, each answered `0x201C`, after C1's film simulation was written as `12` (ACROS) and read back. So that run places neither axis. The owner reported that the Film Simulation dial was in the C position. [Owner report: X-E5 fw 1.12, desktop-mapper settings map]

In the second run, with C1 again written as ACROS and the live film simulation `0xD001` reading `1` (PROVIA), a first write of `0xD193` was refused `0x201C`. The mapper then wrote `0xD001` to `12`, which read back, and the same write was accepted, as were the seven values after it. It wrote `0xD001` back to `1`, and `0xD194` then took its first write and its seven values with `0xD001` reading `1`. So the run doesn't isolate what a refusal turns on: the second axis was accepted with `0xD001` where it stood when the first was refused. An X-T50 took the same writes on an ACROS bank ([fields](#fields)). The profile lists the accepted writes; the refused one and the `0xD001` steps are in the archived run folder. [Owner report: X-E5 fw 1.12, desktop-mapper settings map]

What the packages don't carry comes from the archived downloads and can't be inspected from the record. The first run's are a copy with its identifying fields replaced; the second run's are as its mapper saved them, with every byte the run didn't change written as zero. In the first run, between the sweep's last download and the first of the by-hand part, with nothing written by the tool, bytes at `0x104`, `0x108`, `0x114`, `0x118`–`0x119`, and `0xA48` changed and held their new values to the run's end; the run turned **AUTO UPDATE CUSTOM SETTING** on for the by-hand part, and whether those bytes are that setting isn't established. Across the same pair C1's ISO byte went from 640's code to 500's before the owner set any value, and the run doesn't say what changed it. [Owner report: X-E5 fw 1.12, desktop-mapper settings map]

The second run records **AUTO UPDATE CUSTOM SETTING** as off throughout, and of those bytes only `0xA48` changed, from `00` to `02` at the first ISO set by hand; C1's ISO byte held across the boundary. Three other bytes outside the banks moved during its sweep. `0x7B4` followed the live film simulation in the banks' stored codes: `01` to `16` when `0xD001` was written to `12`, and back to `01` when it was written back. `0xA23` went from `00` to `0B` across the first of those writes and held `0B` to the run's end, so the sweep's last download differs from its first at that byte and the checksum. `0x815` went from `00` to `02` when PROVIA was written to C1 and back when Velvia was. [Owner report: X-E5 fw 1.12, desktop-mapper settings map]

[`tools/expectations/x-e5-fw112.json`](../tools/expectations/x-e5-fw112.json) restates the offsets for the mapper's `--expect` option. Two runs on one body support them. They don't establish that an X-E5 accepts an edited file, that these offsets hold on another firmware, or the stored form of any value the runs didn't write.

## Not established

- Whether the camera accepts a file over USB, and how it refuses an edited file over any transport. Over Bluetooth an X-T50 took edited files ([what the X-T50 did](13-bluetooth-backup.md#what-the-x-t50-did)). fujikit reports an X100VI on firmware 1.31 taking them over USB ([X100VI](#x100vi-as-fujikit-publishes-it)).
- Whether a file written over USB survives a power cycle. Over Bluetooth, an X-T50's edits of C1 and C7 did; no kept backup covers edits of C2–C6, or a restore that edited several banks, through a power cycle ([what isn't established](13-bluetooth-backup.md#not-established)). fujikit reports an X100VI's banks restored over USB doing so.
- The layout on any other body or firmware, beyond what one [X-E5 owner's runs](#x-e5-from-an-owners-mapping-runs) report.
- What that X-E5's refusal of a Monochromatic Color write on an ACROS bank turns on. One run had every write refused; the next had the first refused and the rest accepted.
- The stored form of values that weren't written, and of anything outside the 23 bank settings, the name, and ISO.
- Whether the camera takes an ISO code written into a bank other than C1, C3, and C7, an AUTO, L, or H code, or a standard value other than 125, 160, 250, and 500 ([fields](#fields)).
- What `0x92C` holds.
- The meaning of the bytes that change on their own, and the exact spans the checksum leaves out.

[Open questions](open-questions.md#settings-backup-file) lists what would settle each.
