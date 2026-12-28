//! The map's pages: four to prepare and check the camera and choose a bank, then its progress, and
//! its result.

use std::path::Path;

use eframe::egui;
use egui::RichText;

use desktop_mapper::bank::setting_name;
use desktop_mapper::camera::CameraError;
use desktop_mapper::map::{self, AutoUpdate, BankState, CameraCheck, Finished, MapStop, Progress, Stage, Stopped};
use desktop_mapper::plan::{self, Level};
use desktop_mapper::restore::{BankRestored, LiveRestored, RunToRestore};
use desktop_mapper::toning::{Axis, Finding, NotRun, WithLive};

use super::layout::{self, Instruction, Place, Tone};
use super::sending::{self, Lead};
use super::{Action, Screen};

const FLOW: &str = "Map";
const STEPS: usize = 5;

/// What the setup knows about the connected camera.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CameraState {
    #[default]
    NotChecked,
    Checking,
    Ready(CameraCheck),
    /// The map wouldn't write to it, with why and what to do instead.
    Refused {
        reason: String,
        advice: Option<String>,
        /// The body can't be mapped however often it's checked.
        survey_instead: bool,
        /// The camera couldn't be reached at all.
        not_reached: bool,
    },
}

/// The operator's answers on the map's setup pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapChoices {
    page: usize,
    usb_set: bool,
    power_off: bool,
    pub camera: CameraState,
    pub bank: u16,
    pub auto_update: Option<AutoUpdate>,
    iso_set: bool,
}

impl Default for MapChoices {
    fn default() -> MapChoices {
        MapChoices {
            page: 1,
            usb_set: false,
            power_off: false,
            camera: CameraState::NotChecked,
            bank: 1,
            auto_update: None,
            iso_set: false,
        }
    }
}

impl MapChoices {
    /// Takes the check's result. A camera that passed starts on its last bank, as the in-app map does.
    pub fn checked(&mut self, result: Result<CameraCheck, MapStop>) {
        self.camera = match result {
            Ok(camera) => {
                self.bank = camera.banks;
                CameraState::Ready(camera)
            }
            Err(stop) => CameraState::Refused {
                reason: layout::map_stop_text(&stop),
                advice: stop.advice(),
                survey_instead: stop.suits_the_survey(),
                not_reached: matches!(stop, MapStop::Camera(CameraError::Connect(_))),
            },
        };
    }

    /// Takes a check whose thread ended without a result. The check selects each bank in turn, so
    /// the camera may be on another bank than before; it changed no setting.
    pub fn check_ended_without_result(&mut self) {
        if self.camera != CameraState::Checking {
            return;
        }
        self.camera = CameraState::Refused {
            reason: "The check stopped unexpectedly. The camera may be on another custom bank than before; no \
                     setting was changed."
                .into(),
            advice: Some(format!(
                "Check the camera again. If a message appeared when it stopped, email a picture of it to {}.",
                desktop_mapper::send::send_to_text()
            )),
            survey_instead: false,
            not_reached: false,
        };
    }

    fn banks(&self) -> u16 {
        match &self.camera {
            CameraState::Ready(camera) => camera.banks,
            _ => 0,
        }
    }

    fn has_film_simulation_dial(&self) -> bool {
        matches!(&self.camera, CameraState::Ready(camera) if camera.film_simulation_dial)
    }

    fn iso_floor(&self) -> Option<u16> {
        match &self.camera {
            CameraState::Ready(camera) => camera.iso_floor,
            _ => None,
        }
    }

    /// The bank whose name the map changes once: the chosen bank's neighbour, below it where there
    /// is one. None when the camera has one bank.
    pub fn check_bank(&self) -> Option<u16> {
        if self.bank > 1 { Some(self.bank - 1) } else { (self.banks() > 1).then_some(2) }
    }

    /// The request, once every page is done.
    pub fn request(&self) -> Option<map::Request> {
        let ready = self.usb_set && self.power_off && self.iso_set && self.banks() > 0;
        let auto_update = self.auto_update.filter(|_| ready)?;
        let live_at_check = match &self.camera {
            CameraState::Ready(camera) => camera.live_film_simulation,
            _ => None,
        };
        Some(map::Request {
            bank: self.bank,
            check_bank: self.check_bank(),
            level: Level::Standard,
            auto_update,
            live_at_check,
        })
    }

    fn page_done(&self) -> bool {
        match self.page {
            1 => self.usb_set && self.power_off,
            2 => self.banks() > 0,
            3 => self.auto_update.is_some(),
            _ => self.request().is_some(),
        }
    }

    /// What's left before the page's main button works, or None once it does.
    fn still_to_do(&self, present: bool) -> Option<&'static str> {
        let text = match self.page {
            1 if !self.page_done() => "Tick both once they're set to go on.",
            2 if matches!(self.camera, CameraState::Refused { survey_instead: true, .. }) => return None,
            2 if !self.page_done() => "Check the camera to go on.",
            3 if !self.page_done() => "Answer the question to go on.",
            4 if !self.iso_set => "Tick the box once the bank is selected and its ISO is set and saved to go on.",
            4 if !present => "Plug the camera back in and turn it on to start.",
            _ => return None,
        };
        Some(text)
    }

    /// Forgets a check once the camera it was of is gone, so the page can't show another camera's.
    /// The later pages expect the camera to be unplugged while its menus are used.
    fn forget_a_gone_camera(&mut self, present: bool) {
        if self.page == 2 && !present && !matches!(self.camera, CameraState::Checking) {
            self.camera = CameraState::NotChecked;
        }
    }
}

pub fn setup(ui: &mut egui::Ui, choices: &mut MapChoices, present: bool) -> Option<Action> {
    choices.forget_a_gone_camera(present);
    let titles = ["Prepare the camera", "Connect the camera", "Choose the bank to map", "Set the bank's ISO"];
    let title = titles[choices.page - 1].replace("the bank", &format!("C{}", choices.bank));
    layout::head(ui, Some(Place { flow: FLOW, step: choices.page, steps: STEPS }), &title);
    let mut action = match choices.page {
        1 => {
            prepare(ui, choices);
            None
        }
        2 => connect(ui, &choices.camera, present),
        3 => {
            bank(ui, choices);
            None
        }
        _ => {
            iso(ui, choices, present);
            None
        }
    };
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let last = choices.page == titles.len();
        let next = if last { format!("Map C{}", choices.bank) } else { "Next".to_owned() };
        if layout::primary(ui, choices.page_done() && (!last || present), &next) {
            match choices.request().filter(|_| last) {
                Some(request) => action = Some(Action::StartMap(request)),
                None => choices.page += 1,
            }
        }
        if ui.button("Back").clicked() {
            if choices.page == 1 {
                action = Some(Action::Welcome);
            } else {
                choices.page -= 1;
            }
        }
    });
    if let Some(text) = choices.still_to_do(present) {
        layout::to_go_on(ui, text);
    }
    action
}

fn prepare(ui: &mut egui::Ui, choices: &mut MapChoices) {
    layout::text(ui, "In the camera's menus, set these two. Tick each once it's done.");
    layout::done_box(
        ui,
        &mut choices.usb_set,
        "USB connection setting: USB RAW CONV./BACKUP RESTORE",
        Some("The menu wording varies slightly between cameras."),
    );
    layout::done_box(
        ui,
        &mut choices.power_off,
        "AUTO POWER OFF: OFF",
        Some("A camera that switches itself off ends the map partway."),
    );
}

fn connect(ui: &mut egui::Ui, camera: &CameraState, present: bool) -> Option<Action> {
    layout::instructions(
        ui,
        &[
            Instruction::new(layout::CLOSE_APPS, Some("Any of them can take the camera before this app can.")),
            Instruction::new("Connect the camera with a USB cable that carries data", None),
            Instruction::new("Turn the camera on", None),
        ],
    );
    layout::presence(ui, present);
    ui.add_space(6.0);
    let mut action = None;
    match camera {
        CameraState::Checking => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking the camera…");
            });
        }
        CameraState::Ready(camera) => {
            let banks = match camera.banks {
                1 => "1 custom bank, C1. Nothing was changed.".to_owned(),
                banks => format!("{banks} custom banks, C1 to C{banks}. Nothing was changed."),
            };
            layout::notice(ui, Tone::Good, &format!("{}, firmware {}", camera.model, camera.firmware), &[&banks]);
            if !camera.mapped_before {
                layout::notice(
                    ui,
                    Tone::Warning,
                    &format!("No {} has been mapped before", camera.model),
                    &["So far the map has run only on an X-T50 and an X-E5, so this camera may answer in ways \
                         the app hasn't seen. The map saves a copy of the bank before it changes anything and puts \
                         every setting back at the end. If it stops partway, open the app again: it offers to put \
                         the bank back from that copy."],
                );
            }
        }
        CameraState::Refused { reason, advice, survey_instead: true, .. } => {
            layout::notice(ui, Tone::Warning, "The map can't use this camera", &[reason]);
            if let Some(advice) = advice {
                layout::text(ui, advice);
            }
            if layout::primary(ui, true, "Run the survey instead") {
                action = Some(Action::Show(Screen::SurveyChecklist));
            }
            return action;
        }
        CameraState::Refused { reason, advice, .. } => {
            let mut lines = vec![reason.as_str()];
            lines.extend(advice.as_deref());
            layout::notice(ui, Tone::Warning, "The check didn't finish", &lines);
        }
        CameraState::NotChecked => {}
    }
    if !matches!(camera, CameraState::Checking | CameraState::Ready(_)) {
        layout::small(
            ui,
            "The check reads which camera this is and how many custom banks it has. It selects each bank in turn \
             and goes back to the one the camera was on; it changes no setting.",
        );
        if layout::primary(ui, present, "Check the camera") {
            action = Some(Action::CheckCamera);
        }
    }
    if !present || matches!(camera, CameraState::Refused { not_reached: true, .. }) {
        layout::camera_help(ui);
    }
    action
}

fn bank(ui: &mut egui::Ui, choices: &mut MapChoices) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Bank").strong());
        egui::ComboBox::from_id_salt("bank").selected_text(format!("C{}", choices.bank)).show_ui(ui, |ui| {
            for bank in 1..=choices.banks() {
                ui.selectable_value(&mut choices.bank, bank, format!("C{bank}"));
            }
        });
    });
    let check = choices
        .check_bank()
        .map(|check| {
            format!(
                " It also changes C{check}'s name once and puts it back, so the app can tell where each bank starts \
                 in the file."
            )
        })
        .unwrap_or_default();
    layout::small(
        ui,
        format!(
            "Any bank will do: the map changes its settings one at a time and puts each back before the next. The \
             last bank is chosen for you.{check}"
        ),
    );
    ui.add_space(6.0);
    ui.label(RichText::new("AUTO UPDATE CUSTOM SETTING").strong());
    layout::small(
        ui,
        "A setting on the camera's IMAGE QUALITY SETTING menu, near EDIT/SAVE CUSTOM SETTING. Not every camera has \
         it. If yours does, set it to DISABLE now, then answer below.",
    );
    ui.add_space(4.0);
    ui.label("How is it set on the camera right now?");
    ui.radio_value(&mut choices.auto_update, Some(AutoUpdate::Off), "DISABLE");
    ui.radio_value(&mut choices.auto_update, Some(AutoUpdate::On), "ENABLE");
    ui.radio_value(&mut choices.auto_update, Some(AutoUpdate::Unknown), "Not sure, or my camera doesn't have it");
    layout::small(ui, LIVE_SIMULATION_NOTE);
}

const LIVE_SIMULATION_NOTE: &str = "The map measures black-and-white toning in the bank alone first. Only if the \
                                    camera refuses that, and only with DISABLE, it tries once more: for a few seconds \
                                    it changes a film simulation setting the camera keeps outside its banks, then \
                                    puts it back. With ENABLE, or if you're not sure, the map leaves that setting \
                                    alone.";
const DIAL_STEP: &str = "Turn the Film Simulation dial to C";
/// Record `docs/04-custom-slots.md#bodies-with-a-film-simulation-dial`.
const DIAL_REASON: &str = "At any other position the dial sets the film simulation in place of the bank, so the map \
                           can't see what the camera does with the bank's own. Leave it at C until the map finishes.";

fn iso(ui: &mut egui::Ui, choices: &mut MapChoices, present: bool) {
    let bank = choices.bank;
    let (set, done) = match choices.iso_floor() {
        Some(floor) => (
            format!("Set ISO {floor} or higher"),
            format!("C{bank} is selected on the camera, and its ISO is {floor} or higher"),
        ),
        None => (
            "Set an ISO four times your camera's base ISO or higher".to_owned(),
            format!("C{bank} is selected on the camera, and its ISO is four times the base ISO or higher"),
        ),
    };
    let select = format!("Select C{bank} on the camera as the custom setting it shoots with");
    let keep = format!("The bank chosen above. Leave C{bank} selected until the map finishes.");
    let save = format!("Save it into C{bank}");
    let path = save_path(bank, choices.auto_update);
    let mut steps = vec![
        Instruction::new("Unplug the camera if its menus don't open while it's connected", None),
        Instruction::new(&select, Some(&keep)),
    ];
    if choices.has_film_simulation_dial() {
        steps.push(Instruction::new(DIAL_STEP, Some(DIAL_REASON)));
    }
    steps.extend([
        Instruction::new(&set, Some("A standard value, not L, H or AUTO.")),
        Instruction::new(&save, Some(&path)),
        Instruction::new("Plug the camera back in and turn it on", None),
    ]);
    layout::instructions(ui, &steps);
    layout::done_box(ui, &mut choices.iso_set, &done, None);
    layout::small(
        ui,
        "Below that ISO the camera refuses some Dynamic Range values, so the map couldn't see where they go.",
    );
    layout::presence(ui, present);
    if present {
        layout::small(ui, "The map takes about a minute. Leave the cable in and this window open until it finishes.");
    } else {
        layout::camera_help(ui);
    }
}

/// How a value set on the shooting screen gets into the bank.
pub fn save_path(bank: u16, auto_update: Option<AutoUpdate>) -> String {
    match auto_update {
        Some(AutoUpdate::On) => format!("With C{bank} selected, AUTO UPDATE CUSTOM SETTING saves it."),
        _ => format!("EDIT/SAVE CUSTOM SETTING › C{bank} › SAVE THE CHANGES."),
    }
}

pub fn running(ui: &mut egui::Ui, progress: &Progress, bank: u16, stopping: bool) -> Option<Action> {
    layout::head(ui, Some(Place { flow: FLOW, step: STEPS, steps: STEPS }), &format!("Mapping C{bank}"));
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(stage_text(&progress.stage));
    });
    if progress.planned > 0 {
        let fraction = progress.writes as f32 / progress.planned as f32;
        ui.add(
            egui::ProgressBar::new(fraction.min(1.0))
                .text(format!("{} of about {} changes", progress.writes, progress.planned)),
        );
    }
    layout::text(ui, "Leave the cable in and this window open. It takes about a minute.");
    ui.add_space(8.0);
    let label = if stopping { "Stopping after this step…" } else { "Stop and put it back" };
    ui.add_enabled(!stopping, egui::Button::new(label)).clicked().then_some(Action::StopMap)
}

pub fn stage_text(stage: &Stage) -> String {
    match stage {
        Stage::Connecting => "Connecting to the camera…".into(),
        Stage::CountingBanks => "Counting the camera's banks…".into(),
        Stage::Baseline => "Reading the settings file before any change…".into(),
        Stage::Names => "Changing the bank's name…".into(),
        Stage::Sweep(code) => format!("Changing {}…", setting_name(*code)),
        Stage::Shifts(_) => "Changing the white balance shifts…".into(),
        Stage::CheckBank => "Changing the check bank's name…".into(),
        Stage::FinalDownloads => "Reading the settings file after the map…".into(),
    }
}

pub fn finished(ui: &mut egui::Ui, finished: &Finished) -> Option<Action> {
    let summary = &finished.summary;
    layout::head(ui, None, "The map finished");
    let mut lines = vec![
        format!("{}, firmware {}", summary.model, summary.firmware),
        format!(
            "{} changes, {} refused by the camera, {} downloads",
            summary.writes, summary.refused, summary.downloads
        ),
    ];
    let banks: Vec<String> =
        std::iter::once(summary.bank).chain(summary.check_bank).map(|bank| format!("C{bank}")).collect();
    if !summary.skipped.is_empty() {
        lines.push(format!("{} left out because the camera didn't allow them", skipped(summary.skipped.len())));
    }
    lines.extend(summary.toning.iter().map(toning_text));
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    layout::notice(ui, Tone::Good, &format!("The map finished, and {} back as before", back_as_before(&banks)), &lines);
    ui.add_space(6.0);
    ui.label(RichText::new("Next: ISO, set by hand").strong().size(18.0));
    layout::text(
        ui,
        format!(
            "ISO has no setting the app can change, so you set each value on the camera and save it into C{}, and \
             the app reads the file after each. There are {} values, each with an unplug and a replug, and you can \
             stop whenever you like.",
            summary.bank,
            desktop_mapper::hand::ISO_VALUES.len()
        ),
    );
    ui.add_space(6.0);
    let mut action = None;
    ui.horizontal(|ui| {
        if layout::primary(ui, true, "Set ISO now") {
            action = Some(Action::StartHand(finished.folder.clone()));
        }
        if ui.button("Later").clicked() {
            action = Some(Action::Welcome);
        }
    });
    layout::small(
        ui,
        "If you choose Later, the app offers ISO on its first page next time. Leave the folder where it is.",
    );
    ui.add_space(10.0);
    layout::text(
        ui,
        "If you won't set ISO, send the map as it is now. If you set ISO later, the app asks you to make the zip \
         again, so it includes ISO.",
    );
    sending::send_folder(ui, &finished.folder, Lead::Aside);
    action
}

fn back_as_before(banks: &[String]) -> String {
    match banks {
        [bank] => format!("{bank} is"),
        banks => format!("{} are", banks.join(" and ")),
    }
}

fn skipped(count: usize) -> String {
    if count == 1 { "1 setting or mode was".to_owned() } else { format!("{count} settings or modes were") }
}

pub fn stopped(ui: &mut egui::Ui, stopped: &Stopped, private: &Path) -> Option<Action> {
    layout::head(ui, None, "The map didn't finish");
    let progress = format!("It stopped after {} of about {} changes.", stopped.writes, stopped.planned);
    let reason = layout::map_stop_text(&stopped.stop);
    let state = bank_state_text(&stopped.banks);
    let mut lines = vec![progress.as_str(), reason.as_str()];
    if !stopped.live.known_put_back() {
        lines.push(LIVE_NOT_KNOWN_BACK);
    }
    layout::notice(ui, Tone::Warning, &state, &lines);
    if let Some(advice) = stopped.advice() {
        layout::text(ui, advice);
    }
    if matches!(stopped.stop, MapStop::Camera(CameraError::Connect(_))) {
        layout::camera_help(ui);
    }
    let mut action = None;
    let all_back = stopped.banks.not_known_put_back().is_empty() && stopped.live.known_put_back();
    let to_restore = stopped.folder.as_deref().filter(|_| !all_back);
    if let Some(run) = to_restore.and_then(|folder| RunToRestore::read(folder, private).ok()) {
        let banks = super::welcome::names(&run.banks());
        ui.add_space(6.0);
        if layout::primary(ui, true, &format!("Put {banks} back")) {
            action = Some(Action::Show(Screen::RestoreReady(Box::new(run))));
        }
        layout::small(ui, "The next page asks you to connect the camera again.");
    }
    ui.add_space(6.0);
    if ui.button("Back to the start").clicked() {
        action = Some(Action::Welcome);
    }
    if let Some(folder) = &stopped.folder {
        ui.add_space(10.0);
        layout::small(ui, "What the map read before it stopped is in its folder; the project may still want it.");
        sending::send_folder(ui, folder, Lead::Aside);
    }
    action
}

pub const LIVE_NOT_KNOWN_BACK: &str =
    "The camera's own film simulation setting, which it keeps outside its banks, may not be as it was before the map.";

/// What a map's tests of one toning setting found.
pub fn toning_text(axis: &Axis) -> String {
    const OUTSIDE: &str = "the film simulation setting it keeps outside its banks";
    let setting = setting_name(axis.code);
    match (axis.finding(), axis.with_live) {
        (Finding::OverrideUnnecessary, _) => format!("{setting}: measured in the bank alone"),
        (Finding::SupportsOverride, _) => format!(
            "{setting}: the camera didn't take it in the bank alone, and took it while {OUTSIDE} was ACROS as well"
        ),
        (Finding::Unresolved, _) => {
            format!("{setting}: the camera didn't take it, in the bank alone or while {OUTSIDE} was ACROS as well")
        }
        (Finding::Inconclusive, WithLive::Ran(_)) if axis.swept() => format!(
            "{setting}: the camera took it only while {OUTSIDE} was ACROS as well, and its settings file showed no \
             change with it"
        ),
        (Finding::Inconclusive, _) if axis.swept() => {
            format!("{setting}: the camera took it in the bank alone, and its settings file showed no change with it")
        }
        (Finding::Inconclusive, WithLive::NotRun(NotRun::NoProbe)) => format!("{setting}: not measured"),
        (Finding::Inconclusive, WithLive::NotRun(not_run)) => format!(
            "{setting}: not measured. The camera didn't take it in the bank alone, and the map didn't try it with \
             {OUTSIDE} changed: {}",
            not_run.reason()
        ),
        (Finding::Inconclusive, WithLive::Ran(_)) => format!("{setting}: not settled"),
    }
}

pub fn bank_state_text(banks: &BankState) -> String {
    let names = |banks: &[u16]| banks.iter().map(|bank| format!("C{bank}")).collect::<Vec<_>>().join(" and ");
    match banks {
        BankState::Untouched => "Nothing in the camera's banks was changed.".into(),
        BankState::PutBack => "The banks were put back and checked.".into(),
        BankState::NotPutBack(banks) => format!("{} doesn't read as it did before the map.", names(banks)),
        BankState::Unknown(banks) => {
            let verb = if banks.len() == 1 { "holds" } else { "hold" };
            format!("The camera stopped answering partway through, so what {} {verb} now isn't known.", names(banks))
        }
    }
}

/// How many changes a standard map of one bank and a check bank makes.
pub fn planned_changes() -> usize {
    plan::planned_writes(Level::Standard, true)
}

/// Where a restore left the live film simulation, in a sentence or two.
pub fn live_restored_text(live: LiveRestored) -> &'static str {
    match live {
        LiveRestored::Back => "The camera's own film simulation setting is as it was before the map.",
        LiveRestored::NotBack => {
            "The camera's own film simulation setting didn't go back to what it was before the map. Check the \
             film simulation on the camera and set it if it changed. You can try again, or leave it as it is."
        }
        LiveRestored::LeftToTheOperator => {
            "The camera's own film simulation setting isn't as it was before the map, and the app doesn't write it \
             unless AUTO UPDATE CUSTOM SETTING was reported as DISABLE for the map. Check the film simulation on the \
             camera and set it if it changed. You can try again, or leave it as it is."
        }
    }
}

/// How one bank's restore ended, in a sentence.
pub fn restored_text(bank: &BankRestored) -> String {
    let names = |codes: &[u16]| codes.iter().map(|&code| setting_name(code)).collect::<Vec<_>>().join(", ");
    match (bank.different.is_empty(), bank.semantic.is_empty()) {
        (true, true) => format!("C{} is back as it was before the map.", bank.bank),
        (true, false) => format!(
            "C{} is back as it was before the map. {} reads the same but is stored slightly differently, as \
             the camera allows.",
            bank.bank,
            names(&bank.semantic)
        ),
        (false, _) => format!("C{}: {} didn't go back as it was.", bank.bank, names(&bank.different)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_mapper::live::HeldBack;
    use desktop_mapper::ptp::ResponseCode;
    use desktop_mapper::toning::{Probe, SessionTest};

    #[test]
    fn says_what_each_toning_setting_s_tests_found() {
        const REFUSED: Probe = Probe::Refused(ResponseCode::INVALID_DEVICE_PROP_VALUE);
        let text = |bank_only, with_live| {
            toning_text(&Axis { code: 0xD193, key: "mono_wc", bank_only, session: SessionTest::Skipped, with_live })
        };
        let not_needed = WithLive::NotRun(NotRun::ProbeTaken);
        assert_eq!(
            text(Some(Probe::Mapped), not_needed),
            "Monochromatic Color (warm-cool): measured in the bank alone"
        );
        assert!(text(Some(REFUSED), WithLive::Ran(Probe::Mapped)).contains("and took it while"));
        assert!(text(Some(REFUSED), WithLive::Ran(REFUSED)).contains("in the bank alone or while"));
        assert!(text(Some(Probe::NotInFile), not_needed).contains("took it in the bank alone, and its settings file"));
        assert!(text(Some(REFUSED), WithLive::Ran(Probe::NotInFile)).contains("took it only while"));
        let held_back = text(Some(REFUSED), WithLive::NotRun(NotRun::HeldBack(HeldBack::AutoUpdateNotOff)));
        assert!(held_back.ends_with("changed: AUTO UPDATE CUSTOM SETTING isn't reported off"), "{held_back}");
        assert!(text(None, WithLive::NotRun(NotRun::NoProbe)).ends_with(": not measured"));
    }

    fn checked(banks: u16) -> MapChoices {
        let mut choices = MapChoices::default();
        let camera = CameraCheck {
            model: "X-S20".into(),
            firmware: "1.00".into(),
            banks,
            iso_floor: Some(640),
            mapped_before: false,
            film_simulation_dial: false,
            live_film_simulation: Some(2),
        };
        choices.checked(Ok(camera));
        choices
    }

    #[test]
    fn starts_on_the_last_bank_with_the_one_below_as_check_bank() {
        let choices = checked(4);
        assert_eq!((choices.bank, choices.check_bank(), choices.iso_floor()), (4, Some(3), Some(640)));
    }

    #[test]
    fn asks_for_the_dial_at_c_only_on_a_body_that_has_one() {
        let mut choices = checked(7);
        assert!(!choices.has_film_simulation_dial());
        if let CameraState::Ready(camera) = &mut choices.camera {
            camera.film_simulation_dial = true;
        }
        assert!(choices.has_film_simulation_dial());
        assert!(!MapChoices::default().has_film_simulation_dial());
    }

    #[test]
    fn has_no_check_bank_on_a_body_with_one_bank() {
        assert_eq!(checked(1).check_bank(), None);
    }

    #[test]
    fn asks_for_nothing_until_the_camera_passed_its_check() {
        let mut choices = MapChoices {
            usb_set: true,
            power_off: true,
            auto_update: Some(AutoUpdate::Off),
            iso_set: true,
            ..checked(7)
        };
        assert!(choices.request().is_some());
        choices.checked(Err(MapStop::NoBanks));
        assert!(choices.request().is_none());
        assert!(matches!(choices.camera, CameraState::Refused { .. }));
    }
}
