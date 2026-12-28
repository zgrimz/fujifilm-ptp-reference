//! The page for work whose thread ended without its result. Every flow's thread sends a result
//! when it stops for a reason it knows, so one that sends none panicked; the window says so and
//! offers what's left to do about the camera.

use eframe::egui;

use desktop_mapper::restore::RunToRestore;

use super::layout::{self, Tone};
use super::welcome::names;
use super::{Action, Screen};

/// The work that ended, with what the page needs to offer the next step.
pub enum Ended {
    Survey,
    ByHand,
    /// The map this computer holds bank backups for and no record of the banks being put back.
    Map(Option<Box<RunToRestore>>),
    Restore(Box<RunToRestore>),
}

pub fn page(ui: &mut egui::Ui, ended: &Ended) -> Option<Action> {
    layout::head(ui, None, "Settings Mapper stopped partway");
    let (title, known) = match ended {
        Ended::Survey => {
            ("The survey stopped unexpectedly", "Nothing on the camera was changed: the survey only reads.".to_owned())
        }
        Ended::ByHand => (
            "Reading the camera stopped unexpectedly",
            "Setting ISO by hand changes nothing on the camera. What it recorded so far is in the map's folder."
                .to_owned(),
        ),
        Ended::Map(Some(run)) => (
            "The map stopped unexpectedly",
            format!("The app can't say what {} {} now.", names(&run.banks()), holds(run)),
        ),
        Ended::Map(None) => {
            ("The map stopped unexpectedly", "The app found no map with a bank to put back.".to_owned())
        }
        Ended::Restore(run) => (
            "Putting the banks back stopped unexpectedly",
            format!("Some settings of {} may be back as they were and others not.", names(&run.banks())),
        ),
    };
    layout::notice(ui, Tone::Warning, title, &[&known]);
    layout::text(
        ui,
        format!(
            "If a message appeared when it stopped, email a picture of it to {}.",
            desktop_mapper::send::send_to_text()
        ),
    );
    ui.add_space(6.0);
    let next = match ended {
        Ended::Map(Some(run)) => {
            let banks = names(&run.banks());
            layout::text(ui, format!("This app can put {banks} back from the copy it saved before the map."));
            let put_back = layout::primary(ui, true, &format!("Put {banks} back"));
            layout::small(ui, "The next page asks you to connect the camera again.");
            put_back.then(|| Action::Show(Screen::RestoreReady(run.clone())))
        }
        Ended::Restore(run) => {
            layout::primary(ui, true, "Try again").then(|| Action::Show(Screen::RestoreReady(run.clone())))
        }
        Ended::Survey | Ended::ByHand | Ended::Map(None) => None,
    };
    ui.add_space(6.0);
    let back = ui.button("Back to the start").clicked().then_some(Action::Welcome);
    next.or(back)
}

fn holds(run: &RunToRestore) -> &'static str {
    if run.banks().len() == 1 { "holds" } else { "hold" }
}
