//! The ISO-by-hand pages, one for each phase of the flow.
//!
//! The operator reads them from arm's length between steps on the camera, so a value page leads
//! with the value in large type, and its steps tick themselves off as the cable comes out and goes
//! back in.

use eframe::egui::{self, Color32, RichText};

use desktop_mapper::hand::{self, Lookalike, Original, PutBack, StartingIso, ValueStatus};
use desktop_mapper::map::AutoUpdate;

use super::super::Action;
use super::super::layout::{self, Tone};
use super::super::map_screens::save_path;
use super::super::sending::{self, Lead};
use super::{HandAction, HandFlow, Held, Phase, Wait};

/// After this many values, a value page shows its steps without their details.
const VALUES_BEFORE_SHORT_STEPS: usize = 2;
const VALUE_SIZE: f32 = 56.0;

pub fn page(ui: &mut egui::Ui, flow: &mut HandFlow, simulated: bool) -> Option<Action> {
    if matches!(flow.phase, Phase::Intro) {
        return intro(ui, flow);
    }
    match &flow.phase {
        Phase::Intro => None,
        Phase::Control => practice(ui, flow, simulated),
        Phase::Value(label) => value(ui, flow, label, simulated),
        Phase::Held(held) => held_page(ui, flow, held),
        Phase::PutBack(original) => put_back(ui, flow, original, simulated),
        Phase::PutBackDiffers => put_back_differs(ui, flow),
        Phase::Done(put_back) => done(ui, flow, *put_back),
        Phase::Failed(text) => failed(ui, flow, text),
    }
}

fn hand(action: HandAction) -> Option<Action> {
    Some(Action::Hand(action))
}

fn intro(ui: &mut egui::Ui, flow: &mut HandFlow) -> Option<Action> {
    let bank = flow.bank;
    layout::head(ui, None, "Set ISO by hand");
    layout::text(
        ui,
        format!(
            "ISO can't be changed over USB, so you set each value on the camera and save it into C{bank}, and the \
             app reads the settings file each time. There are {} values. Skip any your camera doesn't have, and \
             stop whenever you like: what's recorded is kept.",
            hand::ISO_VALUES.len()
        ),
    );
    ui.add_space(4.0);
    ui.label(RichText::new(format!("What is C{bank}'s ISO now?")).strong());
    let chosen = match flow.intro.starting {
        Some(StartingIso::Known(label)) => format!("ISO {label}"),
        Some(StartingIso::NotSure) => "Not sure".to_owned(),
        None => "Choose…".to_owned(),
    };
    egui::ComboBox::from_id_salt("starting iso").selected_text(chosen).height(320.0).show_ui(ui, |ui| {
        for label in hand::ISO_VALUES {
            ui.selectable_value(&mut flow.intro.starting, Some(StartingIso::Known(label)), format!("ISO {label}"));
        }
        ui.selectable_value(&mut flow.intro.starting, Some(StartingIso::NotSure), "Not sure");
    });
    layout::small(
        ui,
        format!(
            "It's the ISO you set for C{bank} before the map. The app asks for it last, so setting it puts C{bank} \
             back as it was."
        ),
    );
    if flow.auto_update != Some(AutoUpdate::On) {
        ui.add_space(4.0);
        ui.label(RichText::new("How will you save each value into the bank?").strong());
        let turn_on = &mut flow.intro.turn_auto_update_on;
        ui.radio_value(turn_on, false, "With EDIT/SAVE CUSTOM SETTING each time");
        ui.radio_value(turn_on, true, "I'll turn AUTO UPDATE CUSTOM SETTING on for this");
        layout::small(
            ui,
            format!(
                "With AUTO UPDATE CUSTOM SETTING on, the camera saves each change into C{bank} by itself, so each \
                 value takes fewer steps. It's on the IMAGE QUALITY SETTING menu on cameras that have it. Change \
                 only ISO while C{bank} is selected, and turn it back off at the end: the app reminds you."
            ),
        );
    }
    ui.add_space(4.0);
    layout::notice(ui, Tone::Neutral, "Before you start", &[BEFORE_YOU_START]);
    layout::text(
        ui,
        format!(
            "For each value you'll unplug the camera, set the ISO, save it into C{bank}, and plug it back in. The \
             app notices the cable by itself."
        ),
    );
    ui.add_space(8.0);
    let mut action = None;
    ui.horizontal(|ui| {
        if layout::primary(ui, flow.intro.starting.is_some(), "Start") {
            action = hand(HandAction::Begin);
        }
        if ui.button("Not now").clicked() {
            action = Some(Action::Welcome);
        }
    });
    if flow.intro.starting.is_none() {
        layout::to_go_on(ui, &format!("Choose C{bank}'s ISO, or Not sure, to start."));
    }
    action
}

#[cfg(target_os = "macos")]
const BEFORE_YOU_START: &str = "Each value needs the camera unplugged and plugged back in, so stop other apps taking \
                                it each time: quit Photos and X RAW Studio, and in Image Capture, select the camera \
                                and set Connecting this camera opens to No application.";
#[cfg(not(target_os = "macos"))]
const BEFORE_YOU_START: &str = "Each value needs the camera unplugged and plugged back in, so stop other apps taking \
                                it each time: close X RAW Studio and the Photos app, and if Windows asks what to do \
                                with the camera, choose Take no action, or turn AutoPlay off (search Settings for \
                                AutoPlay).";

fn practice(ui: &mut egui::Ui, flow: &HandFlow, simulated: bool) -> Option<Action> {
    let bank = flow.bank;
    layout::head(ui, None, "First, a practice unplug");
    layout::text(
        ui,
        "The app learns what changes in the file when the camera simply reconnects, so that isn't taken for ISO.",
    );
    let now = progress(&flow.wait);
    live_steps(
        ui,
        &[
            Step::new(now.unplug(), "Unplug the camera", Some("Leave it on.")),
            Step::new(
                now.while_unplugged(),
                "Wait a few seconds",
                Some(&format!("Don't touch the camera, and don't change C{bank}.")),
            ),
            Step::new(now.while_unplugged(), "Plug it back in", Some("The app reads the file by itself.")),
        ],
        true,
    );
    let mut action = status(ui, &flow.wait);
    if simulated && ui.button("Do it on the simulated camera").clicked() {
        action = hand(HandAction::Simulate);
    }
    ui.add_space(10.0);
    action = action.or(menus_open(ui));
    action.or(stop_for_now(ui))
}

/// Leaves before any ISO value is set: nothing needs putting back, and the first page offers ISO again.
fn stop_for_now(ui: &mut egui::Ui) -> Option<Action> {
    let stop = ui.button("Stop for now").clicked().then_some(Action::Welcome);
    layout::small(ui, "Nothing has been set yet. The app offers ISO on its first page next time.");
    stop
}

fn value(ui: &mut egui::Ui, flow: &HandFlow, label: &'static str, simulated: bool) -> Option<Action> {
    let (order, done, last_done) = {
        let run = flow.run();
        (run.values_in_order(), run.done().len(), run.last_done())
    };
    value_head(ui, done, order.len());
    last(ui, flow, label);
    let next = order.iter().skip_while(|value| **value != label).nth(1).copied();
    big_value(ui, "Set ISO", label, next);
    let full = done < VALUES_BEFORE_SHORT_STEPS;
    let set = format!("Set ISO {label}");
    value_steps(ui, flow, &set, full);
    if !full {
        egui::CollapsingHeader::new("How to set and save it").id_salt("how").show(ui, |ui| {
            value_steps(ui, flow, &set, true);
        });
    }
    if let Some(lookalike) = hand::lookalike(label) {
        layout::small(ui, lookalike_text(label, lookalike));
    }
    let mut action = status(ui, &flow.wait);
    let reading = matches!(flow.wait, Wait::Reading);
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(!reading, egui::Button::new(format!("My camera doesn't have {label}"))).clicked() {
            action = hand(HandAction::NotOffered(label));
        }
        if simulated && ui.add_enabled(!reading, egui::Button::new("Set it on the simulated camera")).clicked() {
            action = hand(HandAction::Simulate);
        }
    });
    ui.add_space(10.0);
    action = action.or(menus_open(ui));
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if let Some(last_done) = last_done
            && ui.add_enabled(!reading, egui::Button::new(format!("Undo ISO {last_done}"))).clicked()
        {
            action = hand(HandAction::Undo);
        }
        if ui.add_enabled(!reading, egui::Button::new(stop_label(flow))).clicked() {
            action = hand(HandAction::StopValues);
        }
    });
    ui.add_space(6.0);
    action.or(value_strip(ui, flow, &order, label, reading))
}

fn stop_label(flow: &HandFlow) -> String {
    match flow.run().starting() {
        Some(StartingIso::Known(starting)) => format!("Stop here and put C{} back to ISO {starting}", flow.bank),
        _ => format!("Stop here and put C{}'s ISO back", flow.bank),
    }
}

/// The header of a value page: how far through the values the operator is.
fn value_head(ui: &mut egui::Ui, done: usize, total: usize) {
    ui.add_space(6.0);
    ui.label(RichText::new(format!("ISO · value {} of {total}", (done + 1).min(total))).small().weak());
    ui.add(egui::ProgressBar::new(done as f32 / total as f32).desired_height(6.0));
}

/// The value to set, large enough to read from the camera, and the one after it.
fn big_value(ui: &mut egui::Ui, verb: &str, label: &str, next: Option<&str>) {
    ui.label(RichText::new(verb).weak());
    ui.label(RichText::new(label).size(VALUE_SIZE).strong());
    if let Some(next) = next {
        ui.label(RichText::new(format!("Next: {next}")).weak());
    }
}

/// The steps of one value, ticked off as the thread sees them. `set` is the step that sets it. With
/// AUTO UPDATE CUSTOM SETTING on, setting it saves it, so there's no save step.
fn value_steps(ui: &mut egui::Ui, flow: &HandFlow, set: &str, details: bool) {
    let bank = flow.bank;
    let now = progress(&flow.wait);
    let saving = flow.saving();
    let mut steps = vec![Step::new(now.unplug(), "Unplug the camera", Some("Leave it on."))];
    if saving == Some(AutoUpdate::On) {
        steps.push(Step::new(now.while_unplugged(), set, Some(&save_path(bank, saving))));
    } else {
        steps.push(Step::new(now.while_unplugged(), set, Some(&format!("With C{bank} selected."))));
        steps.push(Step::new(now.while_unplugged(), &format!("Save it into C{bank}"), Some(&save_path(bank, saving))));
    }
    steps.push(Step::new(now.while_unplugged(), "Plug the camera back in", Some("The app reads the file by itself.")));
    live_steps(ui, &steps, details);
}

/// Where the operator is in a page's unplug, set and plug-in cycle.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Progress {
    Unplugging,
    Unplugged,
    Reading,
}

impl Progress {
    /// The state of the unplug step.
    fn unplug(self) -> StepState {
        match self {
            Progress::Unplugging => StepState::Now,
            Progress::Unplugged | Progress::Reading => StepState::Done,
        }
    }

    /// The state of a step done with the camera unplugged, up to plugging it back in.
    fn while_unplugged(self) -> StepState {
        match self {
            Progress::Unplugging => StepState::Later,
            Progress::Unplugged => StepState::Now,
            Progress::Reading => StepState::Done,
        }
    }
}

fn progress(wait: &Wait) -> Progress {
    match wait {
        Wait::Camera => Progress::Unplugged,
        Wait::Reading => Progress::Reading,
        Wait::Idle | Wait::Unplug | Wait::Problem { .. } => Progress::Unplugging,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StepState {
    Done,
    Now,
    Later,
}

struct Step {
    state: StepState,
    text: String,
    detail: Option<String>,
}

impl Step {
    fn new(state: StepState, text: &str, detail: Option<&str>) -> Step {
        Step { state, text: text.to_owned(), detail: detail.map(str::to_owned) }
    }
}

/// Numbered steps whose marker shows whether each is done, to do now, or still to come.
fn live_steps(ui: &mut egui::Ui, steps: &[Step], details: bool) {
    let accent = ui.visuals().selection.bg_fill;
    for (number, step) in steps.iter().enumerate() {
        ui.horizontal_top(|ui| {
            let size = 22.0;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
            let painter = ui.painter();
            match step.state {
                StepState::Done => {
                    painter.circle_filled(rect.center(), size / 2.0, layout::GOOD);
                    let stroke = egui::Stroke::new(2.5, Color32::WHITE);
                    let (left, mid, right) = (
                        rect.center() + egui::vec2(-5.0, 0.0),
                        rect.center() + egui::vec2(-1.5, 4.0),
                        rect.center() + egui::vec2(5.5, -4.5),
                    );
                    painter.line_segment([left, mid], stroke);
                    painter.line_segment([mid, right], stroke);
                }
                StepState::Now | StepState::Later => {
                    let colour = if step.state == StepState::Now { accent } else { ui.visuals().weak_text_color() };
                    painter.circle_stroke(rect.center(), size / 2.0 - 1.0, egui::Stroke::new(2.0, colour));
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("{}", number + 1),
                        egui::FontId::proportional(13.0),
                        colour,
                    );
                }
            }
            ui.add_space(6.0);
            ui.vertical(|ui| {
                let text = RichText::new(&step.text);
                let text = match step.state {
                    StepState::Now => text.strong(),
                    StepState::Done | StepState::Later => text.weak(),
                };
                ui.add(egui::Label::new(text).wrap());
                if details && let Some(detail) = &step.detail {
                    layout::small(ui, detail);
                }
            });
        });
    }
}

/// What the thread is doing, in a line, and the way out of a download that didn't happen.
fn status(ui: &mut egui::Ui, wait: &Wait) -> Option<Action> {
    let text = match wait {
        Wait::Idle => return None,
        Wait::Unplug => "Waiting for you to unplug the camera…",
        Wait::Camera => "Waiting for you to plug the camera back in. Take your time.",
        Wait::Reading => "Reading the settings file…",
        Wait::Problem { text, advice } => {
            let mut lines = vec![text.as_str()];
            lines.extend(*advice);
            layout::notice(ui, Tone::Warning, "The file wasn't read", &lines);
            return layout::primary(ui, true, "Try again").then(|| Action::Hand(HandAction::ReadNow));
        }
    };
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(RichText::new(text).strong());
    });
    None
}

/// For a camera whose menus open while it's plugged in: the cable can stay in.
fn menus_open(ui: &mut egui::Ui) -> Option<Action> {
    egui::CollapsingHeader::new("My camera's menus open while it's plugged in")
        .id_salt("menus open")
        .show(ui, |ui| {
            layout::small(
                ui,
                "Then you don't need to unplug it: set and save the value with the cable in, and read the file \
                 here.",
            );
            ui.button("Read the file now").clicked().then(|| Action::Hand(HandAction::ReadNow))
        })
        .body_returned
        .flatten()
}

/// Every value, coloured by where it stands. A recorded or skipped one can be redone.
fn value_strip(
    ui: &mut egui::Ui,
    flow: &HandFlow,
    order: &[&'static str],
    current: &str,
    reading: bool,
) -> Option<Action> {
    ui.label(RichText::new("All values: click a done one to redo it").small().weak());
    let statuses: Vec<ValueStatus> = {
        let run = flow.run();
        order.iter().map(|label| run.status(label)).collect()
    };
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        for (label, status) in order.iter().zip(statuses) {
            let (text, fill) = match status {
                ValueStatus::Recorded => (RichText::new(*label).small().color(Color32::WHITE), layout::GOOD),
                ValueStatus::NotOffered => (RichText::new(*label).small().strikethrough().weak(), Color32::TRANSPARENT),
                ValueStatus::ToDo if *label == current => {
                    (RichText::new(*label).small().strong(), ui.visuals().selection.bg_fill)
                }
                ValueStatus::ToDo => (RichText::new(*label).small().weak(), Color32::TRANSPARENT),
            };
            let can_redo = status != ValueStatus::ToDo && !reading;
            let chip = ui.add_enabled(can_redo || *label == current, egui::Button::new(text).fill(fill));
            let chip = match status {
                ValueStatus::Recorded => chip.on_hover_text(format!("Recorded. Click to set ISO {label} again.")),
                ValueStatus::NotOffered => chip.on_hover_text("Not on your camera. Click to ask again."),
                ValueStatus::ToDo => chip,
            };
            if can_redo && chip.clicked() {
                action = hand(HandAction::Redo(label));
            }
        }
    });
    action
}

fn lookalike_text(label: &str, lookalike: Lookalike) -> String {
    match lookalike {
        Lookalike::Extended { standard } => format!(
            "ISO {label} is the extended value, not the standard {standard}. If your camera has only the standard \
             one, choose My camera doesn't have {label}."
        ),
        Lookalike::Standard { extended } => format!(
            "ISO {label} is in the standard range. It isn't {extended}, the extended ISO some cameras have instead. If \
             your camera's standard range doesn't include {label}, choose My camera doesn't have {label}."
        ),
    }
}

fn held_page(ui: &mut egui::Ui, flow: &HandFlow, held: &Held) -> Option<Action> {
    let bank = flow.bank;
    let save = save_path(bank, flow.saving());
    let mut action = None;
    match held {
        Held::BankChanged(_) => {
            layout::head(ui, None, &format!("Something in C{bank} changed during the practice unplug"));
            layout::notice(
                ui,
                Tone::Warning,
                "Not recorded yet",
                &["Unplug the camera and plug it back in again, without touching it."],
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if layout::primary(ui, true, "Try again") {
                    action = hand(HandAction::Again);
                }
                if ui.button("I changed nothing: record it").clicked() {
                    action = hand(HandAction::Keep);
                }
            });
            ui.add_space(10.0);
            action = action.or(stop_for_now(ui));
        }
        Held::Unchanged { label, stored_like, .. } => {
            let (title, cause, still) = match stored_like {
                None => (
                    format!("C{bank} didn't change"),
                    format!("Most often ISO {label} was set but not saved into C{bank}."),
                    format!("Saved it and still no change? C{bank} may already have been at ISO {label}."),
                ),
                Some(earlier) => (
                    format!("C{bank} still reads as ISO {earlier}"),
                    format!(
                        "Most often ISO {label} was set but not saved into C{bank}, so C{bank} kept ISO {earlier}."
                    ),
                    format!("Saved ISO {label} and still the same? Some cameras store two values the same way."),
                ),
            };
            layout::head(ui, None, &title);
            big_value(ui, "Not recorded yet", &format!("ISO {label}"), None);
            let set =
                format!("Unplug the camera, check ISO {label} is set, save it into C{bank}, and plug it back in.");
            layout::notice(ui, Tone::Warning, &cause, &[&set, &save]);
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if layout::primary(ui, true, "Try again") {
                    action = hand(HandAction::Again);
                }
                if ui.button(format!("My camera doesn't have {label}")).clicked() {
                    action = hand(HandAction::NotOffered(label));
                }
            });
            ui.add_space(10.0);
            layout::small(ui, still);
            if ui.button(format!("It's saved: record ISO {label}")).clicked() {
                action = hand(HandAction::Keep);
            }
        }
    }
    action
}

fn put_back(ui: &mut egui::Ui, flow: &HandFlow, original: &Original, simulated: bool) -> Option<Action> {
    let bank = flow.bank;
    let (starting, last_value) = {
        let run = flow.run();
        (run.starting(), run.last_recorded())
    };
    let already =
        matches!(original, Original::Matches(labels) if last_value.as_ref().is_some_and(|last| labels.contains(last)));
    let mut action;
    if already {
        layout::head(ui, None, &format!("C{bank} is back as it was"));
        layout::text(
            ui,
            format!(
                "ISO {}, the last value you set, is the one C{bank} began with, so there's nothing to put back. The \
                 app is checking the file.",
                last_value.unwrap_or_default()
            ),
        );
        action = status(ui, &flow.wait);
    } else {
        let value = match starting {
            Some(StartingIso::Known(label)) => Some(label),
            _ => match original {
                Original::Matches(labels) if labels.len() == 1 => {
                    hand::ISO_VALUES.iter().copied().find(|value| *value == labels[0])
                }
                _ => None,
            },
        };
        match value {
            Some(value) => {
                layout::head(ui, None, &format!("Put C{bank} back to ISO {value}"));
                layout::text(ui, format!("Last, set C{bank}'s ISO back to what it was, the same way as the others."));
                big_value(ui, "Set ISO", value, None);
                value_steps(ui, flow, &format!("Set ISO {value}"), true);
            }
            None => {
                layout::head(ui, None, &format!("Put C{bank}'s ISO back"));
                layout::text(ui, unknown_original_text(bank, original));
                value_steps(ui, flow, &format!("Set the ISO C{bank} had"), true);
            }
        }
        action = status(ui, &flow.wait);
        if simulated && ui.button("Set it on the simulated camera").clicked() {
            action = hand(HandAction::Simulate);
        }
        ui.add_space(10.0);
        action = action.or(menus_open(ui));
    }
    ui.add_space(6.0);
    if ui.button("Finish without checking").clicked() {
        action = hand(HandAction::FinishWithoutCheck);
    }
    action
}

fn unknown_original_text(bank: u16, original: &Original) -> String {
    match original {
        Original::Matches(labels) => format!(
            "C{bank} began at ISO {}. Set it back and save it, the same way as the others.",
            labels.join(" or ISO ")
        ),
        Original::NoValueMatches => format!(
            "The app can't tell from the file which ISO C{bank} had. Set the one you think it was: the file shows \
             whether it's right."
        ),
        Original::FieldNotFound => format!(
            "The app didn't find where the file keeps C{bank}'s ISO, so it can't check it. Set the one C{bank} had \
             and save it."
        ),
    }
}

fn put_back_differs(ui: &mut egui::Ui, flow: &HandFlow) -> Option<Action> {
    let bank = flow.bank;
    let (starting, reads_as) = {
        let run = flow.run();
        (run.starting(), run.reads_as_now())
    };
    let save = save_path(bank, flow.saving());
    let (title, set) = match starting {
        Some(StartingIso::Known(label)) => (
            format!("C{bank} doesn't read as ISO {label} yet"),
            format!("Unplug the camera, set ISO {label}, save it into C{bank}, and plug it back in."),
        ),
        _ => (
            format!("C{bank}'s ISO doesn't read as it began"),
            format!("Unplug the camera, set the ISO C{bank} had, save it into C{bank}, and plug it back in."),
        ),
    };
    layout::head(ui, None, &format!("Put C{bank}'s ISO back"));
    let reads = reads_as.map(|label| format!("It reads as ISO {label} now."));
    let mut lines: Vec<&str> = reads.iter().map(String::as_str).collect();
    lines.extend([set.as_str(), save.as_str()]);
    layout::notice(ui, Tone::Warning, &title, &lines);
    let mut action = None;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if layout::primary(ui, true, "Try again") {
            action = hand(HandAction::Again);
        }
        if ui.button("Finish without checking").clicked() {
            action = hand(HandAction::FinishWithoutCheck);
        }
    });
    action
}

fn done(ui: &mut egui::Ui, flow: &HandFlow, put_back: Option<PutBack>) -> Option<Action> {
    let bank = flow.bank;
    layout::head(ui, None, "All done");
    let (recorded, not_offered, turned_on) = {
        let run = flow.run();
        (run.recorded(), run.done().len() - run.recorded(), run.auto_update_turned_on())
    };
    let values = format!(
        "{recorded} ISO {} recorded, {not_offered} not on your camera.",
        if recorded == 1 { "value" } else { "values" }
    );
    let back = match put_back {
        Some(PutBack::Matches) => format!("C{bank}'s ISO is back as it began."),
        Some(PutBack::FieldNotFound) => {
            format!("C{bank}'s ISO couldn't be checked; set it back yourself if you haven't.")
        }
        Some(PutBack::Differs) | None => format!("C{bank}'s ISO wasn't checked; set it back yourself if you haven't."),
    };
    layout::notice(ui, Tone::Good, "Thank you", &[&values, &back, "You can unplug the camera now."]);
    if turned_on {
        layout::notice(
            ui,
            Tone::Warning,
            "Turn AUTO UPDATE CUSTOM SETTING back off",
            &["You turned it on for the ISO values. It's on the IMAGE QUALITY SETTING menu."],
        );
    }
    ui.add_space(6.0);
    sending::send_folder(ui, &flow.folder, Lead::Main);
    ui.add_space(8.0);
    ui.button("Back to the start").clicked().then_some(Action::Welcome)
}

fn failed(ui: &mut egui::Ui, flow: &HandFlow, text: &str) -> Option<Action> {
    layout::head(ui, None, "ISO can't go on");
    layout::notice(ui, Tone::Warning, "Nothing more can be recorded into this map", &[text]);
    if flow.run.is_some() {
        layout::text(ui, "What was recorded before this is kept in the map's folder.");
        sending::send_folder(ui, &flow.folder, Lead::Aside);
    }
    ui.add_space(8.0);
    ui.button("Back to the start").clicked().then_some(Action::Welcome)
}

/// What the last download recorded, and the value asked next, large enough to see from the camera.
fn last(ui: &mut egui::Ui, flow: &HandFlow, next: &str) {
    let Some(last) = &flow.last else { return };
    egui::Frame::new()
        .fill(layout::GOOD.gamma_multiply(0.15))
        .stroke(egui::Stroke::new(1.0, layout::GOOD))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(format!("{last}. Next, unplug the camera for ISO {next}."))
                    .size(18.0)
                    .strong()
                    .color(layout::GOOD),
            );
        });
    ui.add_space(4.0);
}
