# X-E5 settings profile, December 15: an owner's desktop-mapper run

This package publishes the profile of one X-E5's settings backup file, firmware 1.12, from a run its owner made on 2026-12-15 with the [desktop mapper](../../tools/README.md#desktop-mapper), version 0.1.0, on Windows through WPD. It is the evidence for [the X-E5 section](../../docs/12-settings-file.md#x-e5-from-an-owners-mapping-runs) of the settings-file chapter, and claims resting on it carry `[Owner report: X-E5 fw 1.12, desktop-mapper settings map]`. The [evidence index](../README.md#client-settings-profile-packages) explains packages of this kind.

The owner ran the mapper on their own camera and sent the run folder, and agreed to publication of the anonymized mapping. The desktop mapper writes no profile: the maintainers rebuilt this one from the folder with [`settings_mapper.py analyze`](../../tools/settings_mapper.py). The profile's `tool` is therefore `settings_mapper.py`, and `collected_by` names the desktop mapper.

The maintainers' private archive, at revision `c13b01bab58c9bf4074fe873345f84b5cbee7d97` in the directory the [source inventory](../xe5-20261215-sources.json) names, holds a scrubbed copy of the run and not the files as received. Before archiving, the body's serial number, the owner's name, a photo's path, lens identity strings, a Bluetooth bond record, one string of unknown meaning and the seven bank names were replaced in every settings file by filler of the same length and the same byte sum, and the bank names in the logs likewise. A byte differs between two scrubbed files exactly where it differed between the originals, and every byte-sum relation of the checksum is kept, so the analysis reads the same layout from the copy. The inventory lists 309 of the directory's 311 files with their SHA-256, every file but the run's two bank backups; those are hashes of the scrubbed files. The run as received isn't archived.

## Files and coverage

| File | Contents |
|---|---|
| [`profile.json`](profile.json) | The profile, in the shape of [`settings-profile.schema.json`](../../tools/settings-profile.schema.json), keys sorted and `generated` cut to its date: the file's header fields, the bank layout, the checksum's position and rule, and for each bank setting its offset in C1 and the bytes each written value left there. `by_hand.iso` gives the same for the ISO values the owner set |
| [`manifest.json`](manifest.json) | The archive revision, the inventory's hash and the profile's, the collecting program and transport, coverage counts, conditions, and hashes of the artifact and the exporter modules |
| [`export.py`](export.py) | The package's specification, using the shared [profile exporter](../settings_profile_package.py) |

The sweep was the standard one on C1, with C2's name written once: 266 downloads. It mapped 21 of the 23 bank settings and the name. The other two, Monochromatic Color's axes, had every write refused. The by-hand part set 29 ISO values and recorded one, L 125, as not offered. `generated` is the date of the analysis, 2026-12-16; `manifest.json` gives the run's date.

## What it shows

- **The file:** 70,524 bytes, version `0100`, payload from `0xA8`, model field `X-E5`; seven banks, C1's record at `0xF800`, and C2's name `0x400` after C1's.
- **The fields:** `fields` gives each setting's offset from C1's record and its stored bytes; `wb_shift_entries` the fourteen white balance modes' shift pairs.
- **The checksum:** the u16 at `0x120`, following the incremental rule in all 202 pairs of downloads that differed. No whole-file constant fitted.
- **The refusals:** `fields.mono_wc.refused` and `fields.mono_mg.refused` list seven values each, all `0x201C`, with the film simulation written as `0xC` first.
- **ISO:** `by_hand.iso` at +`0x82`, with the 29 stored codes.

It supports offsets, stored values and checksum behavior for one body and firmware, from one owner's run. It doesn't establish that the camera accepts an edited file, persistence across a power cycle, or the layout on another firmware. The profile holds no step log: which write moved which byte, and the bytes outside the banks, aren't inspectable here. **AUTO UPDATE CUSTOM SETTING** is recorded as unknown; lens, USB mode, image format and the shooting bank aren't recorded. The ISO labels are the values the owner said they set. The package carries no time of day.

## Reproduce and verify

Keep the archive outside the checkout. From the reference repository root, with `jsonschema` installed from `requirements-test.txt`:

```bash
python3 -B evidence/xe5-20261215-settings-profile/export.py \
  ARCHIVE_DIR/hardware-runs/settings-mapper-x-e5-2026-12-15 --check
```

To regenerate the artifacts, omit `--check`. The exporter reads the profile only after matching its SHA-256 against the inventory, rejects an archive inside the checkout, and never modifies or copies it. Without the archive:

```bash
python3 -B -m unittest discover -s tests -p 'test_settings_profile_package.py' -v
python3 -B tools/settings_mapper.py --expect tools/expectations/x-t50-fw132.json compare evidence/xe5-20261215-settings-profile/profile.json
```

The second command compares the profile with the X-T50's layout: 3 rows the same, 22 different, 2 not measured.
