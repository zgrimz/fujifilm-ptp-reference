# X-T50 settings-file mapping, November 16: sanitized evidence

This package is a deterministic, allowlisted derivative of five [`settings_mapper.py`](../../tools/settings_mapper.py) runs on one X-T50, firmware 1.32, on 2026-11-16: two read-only surveys, a quick and a standard sweep of bank C7, and a Lens Modulation Optimizer run after a lens change. It is the evidence for [the settings backup file](../../docs/12-settings-file.md). The [evidence index](../README.md) explains the record's packages.

The originals stay in the maintainers' private archive at revision `c14f5280fb5d99c3b892423d13043cd989ea6a78`, in the directory the [source inventory](../xt50-20261116-sources.json) names; the inventory lists 437 of its 442 files with their SHA-256, every file but the runs' five bank backups, naming each run directory by its number here. They can't be published: every settings file carries the body's serial number and other identifying data, and the step logs and bank backups hold bank names.

## Files and coverage

| File | Contents |
|---|---|
| [`runs.json`](runs.json) | The five runs in start order: kind, sweep, banks, the operator's AUTO UPDATE answer, the plan, download count, and the lens the operator reported |
| [`steps.jsonl`](steps.jsonl) | Every step of the three map runs (366): kind, property, value written, response, readback, outcome, the downloads before and after it, the original value for a reference step, and precondition writes. A name step keeps its length only |
| [`downloads.jsonl`](downloads.jsonl) | All 406 downloads: purpose, size, the ObjectInfo format and size, the header's magic, version, model, payload start and length, and the checksum's high 16 bits |
| [`changes.jsonl`](changes.jsonl) | Every pair of consecutive downloads, within and between runs (405): the changed bytes, the checksum arithmetic for the pair, and the step between them |
| [`checksum.json`](checksum.json) | How many whole-file checksum constants fit each run and all runs, with and without the spans the checksum leaves out. The constant itself is withheld |
| [`manifest.json`](manifest.json) | The archive revision, the inventory's hash, the number of files read, coverage counts, conditions, omissions, and hashes of the artifacts and both exporter modules |
| [`export.py`](export.py) | The run list and lens account, using the shared [package exporter](../settings_mapper_package.py) |

In `changes.jsonl`, byte values survive only for offsets from `0x80` before C6's and C7's records up to their names, where the bank settings are stored. A changed name byte is counted per bank, never copied. Any other changed offset is listed without its value. The checksum's low 16 bits appear only as a difference (`lowDelta`), beside the sum of every other byte's change and that sum with `0xF6BC`–`0xF6D5` and `0xF71E`–`0xF729` left out. The transcripts, bank backups, profiles and the private analysis file aren't read.

## What it shows

- **The file:** every download is 70,524 bytes with the header the chapter describes, and the checksum's high 16 bits are 0 in all of them.
- **The fields:** each `write` step sits between two downloads, and the `changes.jsonl` row for that pair gives the bytes that moved and their old and new values. The chapter's field table is these rows read together.
- **The checksum:** within a run, all 366 pairs that differ have `incrementalRuleHolds` true. The three changes between runs that touched bytes don't, and all three hold once the two spans are left out. `checksum.json` records one constant within each run, four across all runs, and one across all runs with the spans left out.
- **Changes between runs:** the four between-run rows have `step` null; the tool wrote nothing between those downloads.

This supports offsets, stored values, and checksum behavior for one body and firmware, from writes made through the bank properties. It doesn't establish that the camera accepts a file it didn't write, persistence across a power cycle, the meaning of the bytes outside the banks, or the layout on any other body. USB mode, ISO, image format and the shooting bank aren't recorded; the lens and AUTO UPDATE answers are the operator's, and `runs.json` labels them so. Runs are numbered in the order they started that day; the package carries no time of day.

## Reproduce and verify

Keep the archive outside the checkout. From the reference repository root:

```bash
python3 -B evidence/xt50-20261116-settings-mapper/export.py \
  ARCHIVE_DIR/hardware-runs/settings-mapper-x-t50-2026-11-16 --check
```

To regenerate the artifacts, omit `--check`. The exporter reads each file only after matching its SHA-256 against the inventory, rejects an archive inside the checkout, and never modifies or copies an original. Public regression tests need no original:

```bash
python3 -B -m unittest discover -s tests -p 'test_settings_mapper_package.py' -v
```

Evidence text and data follow the documentation license; the Python exporters and tests are MIT-licensed. The derivative is not a lossless backup, and no settings file can be rebuilt from it.
