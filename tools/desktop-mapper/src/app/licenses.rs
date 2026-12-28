//! The program's own license and the licenses of the crates built into it, which their terms ask
//! every copy of the program to carry.

use eframe::egui::{self, RichText};

use super::Action;
use super::layout;

const OWN: &str = include_str!("../../../LICENSE");
/// Written by `cargo about generate` (see `release.sh`, which refuses a stale copy).
const CRATES: &str = include_str!("../../assets/third-party-licenses.txt");

pub fn page(ui: &mut egui::Ui) -> Option<Action> {
    layout::head(ui, None, "Open-source licenses");
    let back = ui.button("Back").clicked().then_some(Action::Welcome);
    layout::text(ui, "Settings Mapper is under the MIT License:");
    license_text(ui, OWN);
    ui.add_space(8.0);
    layout::text(ui, "It's built from these Rust crates, under their own licenses:");
    license_text(ui, CRATES);
    back
}

fn license_text(ui: &mut egui::Ui, text: &str) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(text).monospace().small()).wrap());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carries_the_licenses_of_the_main_crates() {
        assert!(OWN.starts_with("MIT License"));
        for name in ["eframe ", "egui ", "zip ", "serde_json ", "wgpu "] {
            assert!(CRATES.contains(name), "{name}is missing from the crate licenses");
        }
    }
}
