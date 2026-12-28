//! The first page: what the app does, the flows it offers, and anything an earlier run left to do.

use std::path::PathBuf;

use eframe::egui::{self, RichText};

use desktop_mapper::hand;
use desktop_mapper::restore::{self, RunToRestore};
use desktop_mapper::run_folder::Storage;

use super::layout::{self, Tone};
use super::map_screens::{self, MapChoices};
use super::{Action, Screen};

/// What earlier runs left to do.
#[derive(Default)]
pub struct Waiting {
    /// Maps whose banks may not be put back. A new map waits for these.
    pub restore: Vec<RunToRestore>,
    /// The latest completed map without ISO.
    pub iso: Option<PathBuf>,
}

impl Waiting {
    pub fn find(storage: &Storage) -> Waiting {
        Waiting { restore: restore::runs_to_restore(storage), iso: hand::maps_without_iso(&storage.runs).pop() }
    }
}

pub fn page(ui: &mut egui::Ui, waiting: &Waiting) -> Option<Action> {
    let mut action = None;
    layout::head(ui, None, "Settings file mapper");
    layout::text(
        ui,
        "This app reads your camera's settings backup file over USB and saves what it finds in a folder on this \
         computer, for you to email to the fujifilm-ptp-reference project, which records how Fujifilm cameras \
         work over USB.",
    );
    if let Some(run) = waiting.restore.first() {
        action = action.or(restore_notice(ui, run));
    }
    ui.add_space(4.0);
    let map = card(ui, "Map the settings file", Some("cameras with custom banks over USB"), |ui| {
        layout::text(
            ui,
            format!(
                "Changes one custom settings bank's settings, one at a time, and reads the file after each change: \
                 about {} changes, which take about a minute. The app saves a copy of the bank first and puts every \
                 setting back. After that, you set ISO on the camera by hand: {} values, each with an unplug and a \
                 replug.",
                map_screens::planned_changes(),
                hand::ISO_VALUES.len()
            ),
        );
        let blocked = !waiting.restore.is_empty();
        if blocked {
            layout::small(ui, "Put the earlier map's banks back first, or leave them as they are.");
        }
        layout::primary(ui, !blocked, "Start the map").then(|| Action::Show(Screen::MapSetup(MapChoices::default())))
    });
    action = action.or(map);
    if let Some(folder) = &waiting.iso {
        let iso = card(ui, "Add ISO to your last map", None, |ui| {
            layout::text(ui, "Your last map finished, but ISO wasn't set by hand for it yet. You can do that now.");
            ui.button("Set ISO").clicked().then(|| Action::StartHand(folder.clone()))
        });
        action = action.or(iso);
    }
    let survey = card(ui, "Survey", Some("any Fujifilm camera"), |ui| {
        layout::text(
            ui,
            "Reads the settings file three times and notes its size, its header and which bytes change on their \
             own. It changes nothing on the camera and takes under a minute.",
        );
        ui.button("Start the survey").clicked().then_some(Action::Show(Screen::SurveyChecklist))
    });
    layout::footer(ui);
    let licenses = ui.small_button("Open-source licenses").clicked().then_some(Action::Show(Screen::Licenses));
    action.or(survey).or(licenses)
}

fn restore_notice(ui: &mut egui::Ui, run: &RunToRestore) -> Option<Action> {
    let banks = names(&run.banks());
    let verb = if run.banks().len() == 1 { "holds" } else { "hold" };
    let changes = format!(
        "{banks} may still {verb} the map's changes. Put them back from the copy the map saved, or leave them as \
         they are if you've already set them back yourself."
    );
    let mut lines = vec![changes.as_str()];
    if run.live.is_some() {
        lines.push(super::map_screens::LIVE_NOT_KNOWN_BACK);
    }
    layout::notice(ui, Tone::Warning, "An earlier map didn't finish", &lines);
    ui.horizontal(|ui| {
        let put_back = layout::primary(ui, true, &format!("Put {banks} back"))
            .then(|| Action::Show(Screen::RestoreReady(Box::new(run.clone()))));
        let leave =
            ui.button("Leave them as they are").clicked().then(|| Action::LeaveAsTheyAre(Box::new(run.clone())));
        put_back.or(leave)
    })
    .inner
}

fn card(
    ui: &mut egui::Ui,
    title: &str,
    tag: Option<&str>,
    body: impl FnOnce(&mut egui::Ui) -> Option<Action>,
) -> Option<Action> {
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).strong().size(18.0));
                if let Some(tag) = tag {
                    ui.label(RichText::new(tag).small().weak());
                }
            });
            body(ui)
        })
        .inner
}

pub fn names(banks: &[u16]) -> String {
    banks.iter().map(|bank| format!("C{bank}")).collect::<Vec<_>>().join(" and ")
}
