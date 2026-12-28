//! The survey's pages: its checklist, its progress, and its result.

use eframe::egui;

use desktop_mapper::camera::CameraError;
use desktop_mapper::survey::{self, Finished, Stage, Stopped, SurveyError};

use super::Action;
use super::layout::{self, Instruction, Tone};
use super::sending::{self, Lead};

pub fn checklist(ui: &mut egui::Ui, present: bool) -> Option<Action> {
    layout::head(ui, None, "Before you survey");
    layout::instructions(
        ui,
        &[
            Instruction::new(
                "Set the USB connection setting to USB RAW CONV./BACKUP RESTORE",
                Some("In the camera's menus. The wording varies slightly between cameras."),
            ),
            Instruction::new("Set AUTO POWER OFF to OFF", Some("So that it stays on during the survey.")),
            Instruction::new(layout::CLOSE_APPS, Some("Any of them can take the camera before this app can.")),
            Instruction::new("Connect the camera with a USB cable that carries data, and turn it on", None),
        ],
    );
    layout::presence(ui, present);
    if !present {
        layout::camera_help(ui);
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let start = layout::primary(ui, present, "Start the survey").then_some(Action::StartSurvey);
        let back = ui.button("Back").clicked().then_some(Action::Welcome);
        start.or(back)
    })
    .inner
}

pub fn running(ui: &mut egui::Ui, stage: Stage) -> Option<Action> {
    layout::head(ui, None, "Surveying");
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(match stage {
            Stage::Connecting => "Connecting to the camera…".to_owned(),
            Stage::Downloading(number) => format!("Reading the settings file ({number} of {})…", survey::DOWNLOADS),
            Stage::RenewingSession => "Starting a new session with the camera…".to_owned(),
        });
    });
    layout::text(ui, "Leave the camera connected until the survey finishes.");
    None
}

pub fn finished(ui: &mut egui::Ui, finished: &Finished) -> Option<Action> {
    let report = &finished.report;
    layout::head(ui, None, "The survey finished");
    let header_ok = report.file.magic_ok && report.file.header_consistent == Some(true);
    let lines = [
        format!("{}, firmware {}", report.camera.model, report.camera.firmware),
        format!("Settings file: {} bytes", report.file.size),
        format!(
            "File header: {}",
            if header_ok { "as expected" } else { "unexpected; the project will want to see this" }
        ),
        match report.volatile.ranges.len() {
            0 => "Nothing changed on its own between downloads".to_owned(),
            1 => "1 place changed on its own between downloads".to_owned(),
            count => format!("{count} places changed on their own between downloads"),
        },
    ];
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    layout::notice(ui, Tone::Good, "Nothing on the camera was changed", &lines);
    layout::text(ui, "You can unplug the camera now.");
    ui.add_space(6.0);
    sending::send_folder(ui, &finished.folder, Lead::Main);
    ui.add_space(8.0);
    ui.button("Back to the start").clicked().then_some(Action::Welcome)
}

pub fn stopped(ui: &mut egui::Ui, stopped: &Stopped) -> Option<Action> {
    layout::head(ui, None, "The survey didn't finish");
    let reason = match &stopped.error {
        SurveyError::Camera(error) => layout::camera_error_text(error),
        other => other.to_string(),
    };
    let advice = match &stopped.error {
        SurveyError::Camera(error) => error.advice(),
        SurveyError::Folder(_) => None,
    };
    let mut lines = vec![reason.as_str()];
    lines.extend(advice);
    lines.push("Nothing on the camera was changed: the survey only reads.");
    layout::notice(ui, Tone::Warning, "It stopped", &lines);
    if matches!(stopped.error, SurveyError::Camera(CameraError::Connect(_))) {
        layout::camera_help(ui);
    }
    if let Some(folder) = &stopped.folder {
        layout::small(ui, "What it read before it stopped is in its folder; the project may still want it.");
        sending::send_folder(ui, folder, Lead::Aside);
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let again = layout::primary(ui, true, "Try again").then_some(Action::StartSurvey);
        let back = ui.button("Back to the start").clicked().then_some(Action::Welcome);
        again.or(back)
    })
    .inner
}
