//! What a map writes: `settings_mapper.py`'s sweep table, whose values are the X-T50 fw 1.32 sets
//! in the record's chapter 3 (`docs/03-encodings.md`). Nothing here talks to a camera.

use std::ops::RangeInclusive;

/// How many values each sweep writes, as `settings_mapper.py map --sweep` names the levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Quick,
    Standard,
    /// The standard set, with every Kelvin value from 2500 to 10000 K in 10 K steps and every
    /// Monochromatic Color value from −18 to +18 on both axes.
    Full,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Quick => "quick",
            Level::Standard => "standard",
            Level::Full => "full",
        }
    }

    pub fn parse(text: &str) -> Option<Level> {
        [Level::Quick, Level::Standard, Level::Full].into_iter().find(|level| level.name() == text)
    }
}

/// One bank property swept through a set of wire values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sweep {
    pub code: u16,
    /// `settings_mapper.py`'s name for the setting, which `analyze` reads.
    pub key: &'static str,
    /// Settings written first, so that the camera takes the sweep's values: Dynamic Range and the
    /// tones need D-Range Priority Off, Color a colour simulation, Kelvin the Kelvin mode, a shift
    /// a mode to belong to, and toning a monochrome simulation that offers it.
    pub preconditions: &'static [(u16, u16)],
    /// The live film simulation (`0xD001`) the sweep's second test sets beside the bank's own in
    /// `preconditions`, when the camera refuses the first test's probe ([`crate::toning`]).
    pub live_override: Option<u16>,
    standard: Vec<u16>,
    quick: Option<Vec<u16>>,
    full: Option<Vec<u16>>,
}

impl Sweep {
    pub fn values(&self, level: Level) -> &[u16] {
        match level {
            Level::Quick => self.quick.as_deref().unwrap_or(&self.standard),
            Level::Standard => &self.standard,
            Level::Full => self.full.as_deref().unwrap_or(&self.standard),
        }
    }
}

pub const D_RANGE_PRIORITY: u16 = 0xD191;
pub const FILM_SIMULATION: u16 = 0xD192;
pub const GRAIN: u16 = 0xD195;
pub const WHITE_BALANCE: u16 = 0xD199;
pub const SHIFT_RED: u16 = 0xD19A;
pub const SHIFT_BLUE: u16 = 0xD19B;

const PROVIA: u16 = 0x01;
pub const ACROS: u16 = 0x0C;
const AUTO_WHITE_BALANCE: u16 = 0x0002;
const KELVIN_MODE: u16 = 0x8007;
const PRIORITY_OFF: &[(u16, u16)] = &[(D_RANGE_PRIORITY, 0)];
const MONOCHROME: &[(u16, u16)] = &[(FILM_SIMULATION, ACROS)];

/// Written into the run's bank. The second is longer than any name the camera keeps, to find
/// where the name's field ends.
pub const NAME_PROBES: [&str; 2] = ["MAPPER-A", "MAPPERLENGTHPROBE12345678"];
/// Written into the check bank, to measure the distance between banks.
pub const CHECK_NAME: &str = "MAPPERCHECK-B";
/// Every text the map writes to a camera, which a run's files never withhold.
pub const TOOL_TEXT: [&[u8]; 3] = [NAME_PROBES[0].as_bytes(), NAME_PROBES[1].as_bytes(), CHECK_NAME.as_bytes()];

/// The record's white balance modes, each a mode whose two shift entries the map steps.
pub const WB_MODES: [u16; 14] =
    [0x0002, 0x0004, 0x0006, 0x0008, 0x8001, 0x8002, 0x8003, 0x8006, 0x8007, 0x8008, 0x8009, 0x800A, 0x8020, 0x8021];
const QUICK_SHIFT_MODES: [u16; 4] = [0x0002, 0x0004, 0x8007, 0x8020];

/// High ISO NR's wire values, from −4 to +4 on the menu.
const NR_VALUES: [u16; 9] = [0x8000, 0x7000, 0x4000, 0x3000, 0x2000, 0x1000, 0x0000, 0x6000, 0x5000];

/// The white balance modes whose shifts a map steps at `level`.
pub fn shift_modes(level: Level) -> &'static [u16] {
    match level {
        Level::Quick => &QUICK_SHIFT_MODES,
        Level::Standard | Level::Full => &WB_MODES,
    }
}

/// The parts of a map in the order it runs them, by `settings_mapper.py`'s names.
pub fn keys() -> Vec<&'static str> {
    let mut keys = vec!["name"];
    keys.extend(sweeps().iter().map(|sweep| sweep.key));
    keys.push("wb_shift_entries");
    keys
}

/// The setting writes a map makes at most; preconditions, restores and toning's probes aside.
pub fn planned_writes(level: Level, check_bank: bool) -> usize {
    let sweeps: usize = sweeps().iter().map(|sweep| sweep.values(level).len()).sum();
    sweeps + 2 * shift_modes(level).len() + NAME_PROBES.len() + usize::from(check_bank)
}

/// Every sweep, in the order `settings_mapper.py` runs them.
pub fn sweeps() -> Vec<Sweep> {
    let sweep = |code, key, standard: Vec<i32>, quick: Option<Vec<i32>>| Sweep {
        code,
        key,
        preconditions: &[],
        live_override: None,
        standard: wire(standard),
        quick: quick.map(wire),
        full: None,
    };
    let toning = |code, key| Sweep {
        preconditions: MONOCHROME,
        live_override: Some(ACROS),
        full: Some(wire(steps(-180..=180, 10))),
        ..sweep(code, key, vec![-180, -100, -10, 0, 10, 100, 180], Some(vec![-180, 0, 180]))
    };
    vec![
        sweep(FILM_SIMULATION, "film_simulation", steps(1..=20, 1), Some(vec![1, 2, 11, 12, 20])),
        sweep(0xD18E, "image_size", vec![1, 4, 7, 8, 9], Some(vec![1, 7])),
        sweep(0xD18F, "image_quality", vec![1, 2, 3, 4, 5], Some(vec![2, 4])),
        sweep(D_RANGE_PRIORITY, "d_range_priority", vec![0, 1, 2, 0x8000], Some(vec![0, 2])),
        Sweep {
            preconditions: PRIORITY_OFF,
            ..sweep(0xD190, "dynamic_range", vec![100, 200, 400, 0xFFFF], Some(vec![100, 0xFFFF]))
        },
        Sweep { preconditions: PRIORITY_OFF, ..sweep(0xD19D, "highlight", steps(-20..=40, 5), Some(vec![-20, 0, 40])) },
        Sweep { preconditions: PRIORITY_OFF, ..sweep(0xD19E, "shadow", steps(-20..=40, 5), Some(vec![-20, 0, 40])) },
        Sweep {
            preconditions: &[(FILM_SIMULATION, PROVIA)],
            ..sweep(0xD19F, "color", steps(-40..=40, 10), Some(vec![-40, -10, 0, 10, 40]))
        },
        sweep(0xD1A0, "sharpness", steps(-40..=40, 10), Some(vec![-40, 0, 40])),
        sweep(0xD1A2, "clarity", steps(-50..=50, 10), Some(vec![-50, 0, 50])),
        sweep(0xD1A1, "high_iso_nr", NR_VALUES.map(i32::from).to_vec(), Some(vec![0x8000, 0x2000, 0x5000])),
        sweep(0xD196, "color_chrome", vec![1, 2, 3], None),
        sweep(0xD197, "color_chrome_fx_blue", vec![1, 2, 3], None),
        sweep(0xD198, "smooth_skin", vec![1, 2, 3], None),
        sweep(GRAIN, "grain", vec![2, 3, 4, 5, 1], Some(vec![2, 5, 1])),
        sweep(
            WHITE_BALANCE,
            "white_balance",
            WB_MODES.map(i32::from).to_vec(),
            Some(vec![0x0002, 0x0004, 0x8007, 0x8020]),
        ),
        // Full: the X-T50 manual's 2500–10000 K in 10 K steps.
        Sweep {
            preconditions: &[(WHITE_BALANCE, KELVIN_MODE)],
            full: Some(wire(steps(2500..=10000, 10))),
            ..sweep(0xD19C, "kelvin", vec![2500, 3000, 5300, 6500, 10000], Some(vec![2500, 10000]))
        },
        Sweep {
            preconditions: &[(WHITE_BALANCE, AUTO_WHITE_BALANCE)],
            ..sweep(SHIFT_RED, "wb_shift_red", steps(-9..=9, 1), Some(vec![-9, 0, 9]))
        },
        Sweep {
            preconditions: &[(WHITE_BALANCE, AUTO_WHITE_BALANCE)],
            ..sweep(SHIFT_BLUE, "wb_shift_blue", steps(-9..=9, 1), Some(vec![-9, 0, 9]))
        },
        // Full: the X-T50's measured toning grid, every 10 from −180 to +180.
        toning(0xD193, "mono_wc"),
        toning(0xD194, "mono_mg"),
        sweep(0xD1A3, "lens_modulation_optimizer", vec![1, 2], None),
        sweep(0xD1A4, "color_space", vec![1, 2], None),
    ]
}

fn steps(range: RangeInclusive<i32>, step: usize) -> Vec<i32> {
    range.step_by(step).collect()
}

/// Signed menu-scale values as the camera's 16-bit wire values.
fn wire(values: Vec<i32>) -> Vec<u16> {
    values.into_iter().map(|value| value as u16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_settings_mapper_order_and_values() {
        let keys = keys();
        assert_eq!(keys.len(), 25);
        assert_eq!((keys[0], keys[1], keys[24]), ("name", "film_simulation", "wb_shift_entries"));
        let sweeps = sweeps();
        let kelvin = sweeps.iter().find(|sweep| sweep.key == "kelvin").unwrap();
        assert_eq!(kelvin.values(Level::Quick), [2500, 10000]);
        assert_eq!(kelvin.values(Level::Full).len(), 751);
        let highlight = sweeps.iter().find(|sweep| sweep.key == "highlight").unwrap();
        assert_eq!(highlight.values(Level::Standard)[0], 0xFFEC);
        assert_eq!(highlight.preconditions, [(D_RANGE_PRIORITY, 0)]);
    }

    #[test]
    fn counts_planned_writes() {
        // settings_mapper.py counts 191 sweep values at standard and 67 at quick. A quick map steps
        // the shifts under four modes, not all fourteen.
        assert_eq!(planned_writes(Level::Standard, false), 191 + 2 * 14 + 2);
        assert_eq!(planned_writes(Level::Quick, true), 67 + 2 * 4 + 2 + 1);
    }
}
