//! What the record says about particular bodies that decides how the map treats one: whether it
//! has a bank path to map at all, whether its settings file has been mapped, the lowest bank ISO at
//! which it takes every Dynamic Range, and whether it has a Film Simulation dial.
//!
//! Bodies are named by the model `GetDeviceInfo` reports. Only the X-T50's is measured
//! (`X-T50`); the others are matched after dropping a `FUJIFILM` prefix, spaces and hyphens, and
//! ignoring case, so that `X-T30 II` and `X-T30` stay apart.

use crate::transport::TransportKind;

/// Bodies whose bank protocol the record finds no working path for, so a map would only collect
/// refusals: the X-T20 answers `0x200A` to every bank read, the X-T3 fails every select, the
/// X-T30 fails the first, and the X-Pro3's tested path fails at fw 2.00 (record
/// `docs/07-cameras.md#summary`). Fuji Cookbook refuses to write to the same four.
const NO_BANK_PATH: [&str; 4] = ["X-T20", "X-T3", "X-T30", "X-Pro3"];

/// The lowest bank ISO at which each body takes DR400, which is also D-Range Priority Strong's:
/// the manuals' floors in the record's table (`docs/04-custom-slots.md#iso-gating`). Only the
/// X-T50's is measured over USB.
const DYNAMIC_RANGE_400: [(&str, u16); 18] = [
    ("X-T20", 800),
    ("X-H1", 800),
    ("X-T3", 640),
    ("X-T30", 640),
    ("X-Pro3", 640),
    ("X100V", 640),
    ("X-S10", 640),
    ("X-T30 II", 640),
    ("X-S20", 640),
    ("X-M5", 640),
    ("X-T5", 500),
    ("X-H2", 500),
    ("X-T50", 500),
    ("X100VI", 500),
    ("X-E5", 500),
    ("GFX100S", 400),
    ("GFX100 II", 320),
    ("GFX100RF", 320),
];

/// Bodies with a Film Simulation dial, which overrides a bank's film simulation unless it is at
/// **C** (record `docs/04-custom-slots.md#bodies-with-a-film-simulation-dial`). The override is
/// measured on the X-T50; the others are from their manuals.
const FILM_SIMULATION_DIAL: [&str; 4] = ["X-T50", "X-E5", "X-T30 III", "X-M5"];

/// Bodies whose settings file the record maps (`docs/12-settings-file.md`): the X-T50 at fw 1.32,
/// and the X-E5 at fw 1.12, from an owner's two runs of this program.
const MAPPED: [&str; 2] = ["X-T50", "X-E5"];

/// The body the simulated camera follows: `settings_mapper_fake.py` applies the X-T50's rules.
const SIMULATED_AS: &str = "X-T50";

/// Whether the record finds no bank path on `model` that a map could use.
pub fn has_no_bank_path(model: &str) -> bool {
    NO_BANK_PATH.iter().any(|listed| same_model(listed, model))
}

/// The lowest bank ISO at which `model` takes every Dynamic Range value, when the record's table
/// lists the body.
pub fn dynamic_range_400_iso(model: &str, transport: TransportKind) -> Option<u16> {
    let model = if transport == TransportKind::Simulated { SIMULATED_AS } else { model };
    DYNAMIC_RANGE_400.iter().find(|(listed, _)| same_model(listed, model)).map(|&(_, iso)| iso)
}

/// Whether the record maps `model`'s settings file, so a map of it has run before.
pub fn mapped_before(model: &str, transport: TransportKind) -> bool {
    let model = if transport == TransportKind::Simulated { SIMULATED_AS } else { model };
    MAPPED.iter().any(|listed| same_model(listed, model))
}

/// Whether the record lists `model` as having a Film Simulation dial.
pub fn has_film_simulation_dial(model: &str, transport: TransportKind) -> bool {
    let model = if transport == TransportKind::Simulated { SIMULATED_AS } else { model };
    FILM_SIMULATION_DIAL.iter().any(|listed| same_model(listed, model))
}

fn same_model(listed: &str, reported: &str) -> bool {
    key(listed) == key(reported)
}

fn key(model: &str) -> String {
    let upper = model.trim().to_uppercase();
    let bare = upper.strip_prefix("FUJIFILM").unwrap_or(&upper);
    bare.chars().filter(|character| !matches!(character, ' ' | '-')).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_body_from_its_successor() {
        assert!(has_no_bank_path("X-T30"));
        assert!(has_no_bank_path("FUJIFILM X-Pro3"));
        assert!(!has_no_bank_path("X-T30 II"));
        assert!(!has_no_bank_path("X-T50"));
    }

    #[test]
    fn gives_the_record_floor_for_a_listed_body() {
        assert_eq!(dynamic_range_400_iso("X-T50", TransportKind::IoKit), Some(500));
        assert_eq!(dynamic_range_400_iso("X-T30 II", TransportKind::Wpd), Some(640));
        assert_eq!(dynamic_range_400_iso("GFX100 II", TransportKind::IoKit), Some(320));
        assert_eq!(dynamic_range_400_iso("GFX100S", TransportKind::IoKit), Some(400));
        assert_eq!(dynamic_range_400_iso("X-E4", TransportKind::IoKit), None);
        assert_eq!(dynamic_range_400_iso("SIMULATED", TransportKind::Simulated), Some(500));
    }

    #[test]
    fn knows_the_bodies_the_record_maps() {
        assert!(mapped_before("FUJIFILM X-T50", TransportKind::Wpd));
        assert!(mapped_before("X-E5", TransportKind::Wpd));
        assert!(mapped_before("SIMULATED", TransportKind::Simulated));
        assert!(!mapped_before("X-T5", TransportKind::IoKit));
        assert!(!mapped_before("X-S20", TransportKind::IoKit));
    }

    #[test]
    fn knows_the_bodies_with_a_film_simulation_dial() {
        assert!(has_film_simulation_dial("X-E5", TransportKind::Wpd));
        assert!(has_film_simulation_dial("FUJIFILM X-T30 III", TransportKind::IoKit));
        assert!(has_film_simulation_dial("SIMULATED", TransportKind::Simulated));
        assert!(!has_film_simulation_dial("X-T30 II", TransportKind::IoKit));
        assert!(!has_film_simulation_dial("X-T5", TransportKind::IoKit));
    }
}
