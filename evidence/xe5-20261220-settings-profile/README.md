# X-E5 settings profile, December 20: an owner's second desktop-mapper run

This package publishes the profile of one X-E5's settings backup file, firmware 1.12, from a run its owner made on 2026-12-20 with the [desktop mapper](../../tools/README.md#desktop-mapper), version 0.1.0, on Windows through WPD. It follows the [December 15 package](../xe5-20261215-settings-profile/README.md), whose run had every Monochromatic Color write refused, and it places both axes. With that package it is the evidence for [the X-E5 section](../../docs/12-settings-file.md#x-e5-from-an-owners-mapping-runs) of the settings-file chapter, and claims resting on it carry `[Owner report: X-E5 fw 1.12, desktop-mapper settings map]`. The [evidence index](../README.md#client-settings-profile-packages) explains packages of this kind.

The owner ran the mapper on their own camera and sent the run folder, and agreed to publication of the anonymized mapping. The desktop mapper writes no profile: the maintainers rebuilt this one from the folder with [`settings_mapper.py analyze`](../../tools/settings_mapper.py). The profile's `tool` is therefore `settings_mapper.py`, and `collected_by` names the desktop mapper.

The maintainers' private archive, at revision `5f0f6377bf3f6d2e5225f7638f3b929845188e3d` in the directory the [source inventory](../xe5-20261220-sources.json) names, holds the run folder as the owner sent it. The mapper that made it withholds identity itself. Each settings file it saves holds the header fields the analysis reads and the bytes that changed during the run, and zero everywhere else, the serial number included; the bank names the run wrote over are filler, and its transcripts carry no owner's bank name. A byte differs between two saved files exactly where it differed between the camera's, so the analysis reads the same layout from them. The inventory lists all 329 files of the directory with their SHA-256; those are hashes of the files as saved, not of the camera's settings files.

## Files and coverage

| File | Contents |
|---|---|
| [`profile.json`](profile.json) | The profile, in the shape of [`settings-profile.schema.json`](../../tools/settings-profile.schema.json), keys sorted and `generated` cut to its date: the file's header fields, the bank layout, the checksum's position and rule, and for each bank setting its offset in C1 and the bytes each written value left there. `by_hand.iso` gives the same for the ISO values the owner set |
| [`manifest.json`](manifest.json) | The archive revision, the inventory's hash and the profile's, the collecting program and transport, coverage counts, conditions, and hashes of the artifact and the exporter modules |
| [`export.py`](export.py) | The package's specification, using the shared [profile exporter](../settings_profile_package.py) |

The sweep was the standard one on C1, with C2's name written once: 285 downloads. It mapped all 23 bank settings and the name. The by-hand part set 29 ISO values and recorded one, L 125, as not offered. `generated` is the date of the analysis, which is also the run's.

## What it shows

- **Monochromatic Color:** `fields.mono_wc` at +`0x58` and `fields.mono_mg` at +`0x5A`, one byte each, with the seven values written to each, −18, −10, −1, 0, 1, 10, and 18, stored as `24`, `1c`, `13`, `12`, `11`, `08`, and `00`: 18 − value.
- **Everything else as on December 15:** the file's size and header, seven banks with C1's record at `0xF800`, every other field's offset and stored bytes, the fourteen white balance modes' shift pairs, and the 29 ISO codes at +`0x82`.
- **The checksum:** the u16 at `0x120`, following the incremental rule in all 216 pairs of downloads that differed. No whole-file constant fitted.
- **A byte left changed:** `residue` lists `0xA23`, which differs between the run's first download and the sweep's last.

It supports offsets, stored values and checksum behavior for one body and firmware, from one owner's run. It doesn't establish that the camera accepts an edited file, persistence across a power cycle, the layout on another firmware, or the stored form of the thirty values of each Monochromatic Color axis the run didn't write. The profile holds no step log. It lists the Monochromatic Color writes the camera accepted and not the one it refused first, nor the mapper's writes of the live film simulation `0xD001` around them; the chapter describes those from the archived run folder. Which write moved which byte, and the bytes outside the banks, aren't inspectable here. **AUTO UPDATE CUSTOM SETTING** is recorded as off, the owner's answer; lens, USB mode, image format and the shooting bank aren't recorded. The ISO labels are the values the owner said they set. The package carries no time of day.

## Reproduce and verify

Keep the archive outside the checkout. From the reference repository root, with `jsonschema` installed from `requirements-test.txt`:

```bash
python3 -B evidence/xe5-20261220-settings-profile/export.py \
  ARCHIVE_DIR/hardware-runs/settings-mapper-x-e5-2026-12-20 --check
```

To regenerate the artifacts, omit `--check`. The exporter reads the profile only after matching its SHA-256 against the inventory, rejects an archive inside the checkout, and never modifies or copies it. Without the archive:

```bash
python3 -B -m unittest discover -s tests -p 'test_settings_profile_package.py' -v
python3 -B tools/settings_mapper.py --expect tools/expectations/x-e5-fw112.json compare evidence/xe5-20261220-settings-profile/profile.json
python3 -B tools/settings_mapper.py --expect tools/expectations/x-t50-fw132.json compare evidence/xe5-20261220-settings-profile/profile.json
```

The second command compares the profile with the X-E5 layout this record states: 27 rows the same. The third compares it with the X-T50's: 3 rows the same, 24 different.
