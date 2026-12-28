//! Putting an interrupted map's banks back: connect, then the restore and its result.

use eframe::egui;

use desktop_mapper::camera::CameraError;
use desktop_mapper::map::MapStop;
use desktop_mapper::restore::{RestoreStop, Restored, RunToRestore};

use super::layout::{self, Instruction, Tone};
use super::map_screens::{live_restored_text, restored_text};
use super::sending::{self, Lead};
use super::welcome::names;
use super::{Action, Screen};

pub fn ready(ui: &mut egui::Ui, run: &RunToRestore, present: bool) -> Option<Action> {
    let banks = names(&run.banks());
    layout::head(ui, None, &format!("Put {banks} back"));
    layout::text(
        ui,
        "The app first checks that this is the camera the map ran on. Then it writes each bank back from the copy \
         the map saved before it changed anything, and reads every setting to check it.",
    );
    layout::instructions(
        ui,
        &[
            Instruction::new(
                "Connect the camera the map ran on",
                Some("With the USB setting at USB RAW CONV./BACKUP RESTORE, as for the map."),
            ),
            Instruction::new("Turn it on", None),
            Instruction::new(layout::CLOSE_APPS, Some("Any of them can take the camera before this app can.")),
        ],
    );
    layout::presence(ui, present);
    if !present {
        layout::camera_help(ui);
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let start =
            layout::primary(ui, present, &format!("Put {banks} back")).then(|| Action::Restore(Box::new(run.clone())));
        let back = ui.button("Back").clicked().then_some(Action::Welcome);
        start.or(back)
    })
    .inner
}

pub fn restoring(ui: &mut egui::Ui, run: &RunToRestore) -> Option<Action> {
    layout::head(ui, None, &format!("Putting {} back", names(&run.banks())));
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label("Writing each setting back and checking it…");
    });
    layout::text(ui, "Leave the cable in. It takes a few seconds.");
    None
}

pub fn restored(ui: &mut egui::Ui, run: &RunToRestore, restored: &Restored) -> Option<Action> {
    let banks = names(&run.banks());
    let title =
        if restored.all_back() { format!("{banks} put back") } else { format!("{banks}: not everything is back") };
    layout::head(ui, None, &title);
    let mut lines: Vec<String> = restored.banks.iter().map(restored_text).collect();
    if let Some(live) = restored.live {
        lines.push(live_restored_text(live).into());
    }
    if let Some(selector) = restored.selector {
        lines.push(format!("The camera is back on C{selector}, the bank it was on before the map."));
    }
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    if restored.all_back() {
        layout::notice(ui, Tone::Good, "Everything is back as it was", &lines);
        layout::text(ui, "You can map again, or unplug the camera.");
    } else {
        layout::notice(ui, Tone::Warning, "Not everything went back", &lines);
        layout::text(
            ui,
            "You can try again, now or later: the app keeps offering this until everything reads as it did before \
             the map. If it keeps failing, send the map to the project: it holds what was read.",
        );
        sending::send_folder(ui, &run.folder, Lead::Aside);
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let again = (!restored.all_back() && layout::primary(ui, true, "Try again"))
            .then(|| Action::Show(Screen::RestoreReady(Box::new(run.clone()))));
        let back = ui.button("Back to the start").clicked().then_some(Action::Welcome);
        again.or(back)
    })
    .inner
}

pub fn stopped(ui: &mut egui::Ui, run: &RunToRestore, stop: &RestoreStop) -> Option<Action> {
    layout::head(ui, None, &format!("{} weren't put back", names(&run.banks())));
    let reason = match stop {
        RestoreStop::Camera(stop) => layout::map_stop_text(stop),
        other => other.to_string(),
    };
    let advice = stop.advice();
    let mut lines = vec![reason.as_str()];
    lines.extend(advice.as_deref());
    layout::notice(ui, Tone::Warning, "The restore stopped", &lines);
    if matches!(stop, RestoreStop::Camera(MapStop::Camera(CameraError::Connect(_)))) {
        layout::camera_help(ui);
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let again =
            layout::primary(ui, true, "Try again").then(|| Action::Show(Screen::RestoreReady(Box::new(run.clone()))));
        let back = ui.button("Back to the start").clicked().then_some(Action::Welcome);
        again.or(back)
    })
    .inner
}
