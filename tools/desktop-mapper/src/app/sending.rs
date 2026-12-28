//! How the operator sends a run: a button that zips its folder and shows the zip in Finder or File
//! Explorer, the address to email it to with a button that copies it, and the folder itself underneath.
//!
//! The zip is made on its own thread. Its state lives in egui's memory, keyed by the folder, so every
//! page that shows the same folder shows the same zip.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use eframe::egui::{self, RichText};

use desktop_mapper::send::{self, SEND_TO};

use super::layout::{self, Mark};

/// How much a page leads with sending.
#[derive(Clone, Copy)]
pub enum Lead {
    /// Sending is what the page is for now: its button is the page's main one.
    Main,
    /// The page's main action is something else.
    Aside,
}

#[derive(Clone, Default)]
enum Zipping {
    #[default]
    NotYet,
    Making,
    Made(PathBuf),
    Failed(String),
}

type Shared = Arc<Mutex<Zipping>>;

/// The section that sends `folder`: make the zip, then show it.
pub fn send_folder(ui: &mut egui::Ui, folder: &Path, lead: Lead) {
    let shared = ui.data_mut(|data| data.get_temp_mut_or_default::<Shared>(egui::Id::unique(("send", folder))).clone());
    let zipping = current(&shared, folder);
    let accent = match lead {
        Lead::Main => ui.visuals().selection.bg_fill,
        Lead::Aside => ui.visuals().widgets.inactive.bg_stroke.color,
    };
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.5, accent))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Email this to the project").strong().size(18.0));
            match &zipping {
                Zipping::NotYet | Zipping::Failed(_) => {
                    layout::text(ui, "The app puts everything from this run into one .zip file for you to email.");
                    if let Zipping::Failed(error) = &zipping {
                        layout::notice(
                            ui,
                            layout::Tone::Warning,
                            "The zip couldn't be made",
                            &[&format!("{error}."), ZIP_BY_HAND],
                        );
                    }
                    let make = "Make the zip to send";
                    let clicked = match lead {
                        Lead::Main => layout::primary(ui, true, make),
                        Lead::Aside => ui.button(make).clicked(),
                    };
                    if clicked {
                        start(ui.ctx(), &shared, folder);
                    }
                }
                Zipping::Making => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Making the zip…");
                    });
                }
                Zipping::Made(zip) => {
                    let name = zip.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
                    layout::marked(ui, Mark::Filled, &format!("{name} is ready"), layout::GOOD);
                    layout::text(ui, MADE_HOW);
                    if ui.button("Show the zip").clicked() {
                        show_selected(zip);
                    }
                }
            }
            address(ui);
            layout::small(
                ui,
                "The files leave out your camera's serial number, every part of its settings file the run didn't \
                 change, and the settings of every bank but the one mapped. They're meant only for the project: \
                 email them rather than posting them anywhere public, such as a GitHub issue.",
            );
        });
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("The run's folder:").small().weak());
        ui.add(egui::Label::new(RichText::new(folder.display().to_string()).small().monospace()).wrap());
    });
    if ui.small_button("Show the folder").clicked() {
        show(folder);
    }
}

/// The address to email the zip to, with a button that copies it. A build without one says whom to ask.
fn address(ui: &mut egui::Ui) {
    let Some(address) = SEND_TO else {
        layout::text(ui, format!("Ask {} where to send it.", send::send_to_text()));
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label("Email it to");
        ui.label(RichText::new(address).monospace().strong());
    });
    let copied_id = egui::Id::unique("address copied");
    let copied = ui.data(|data| data.get_temp::<bool>(copied_id).unwrap_or(false));
    ui.horizontal(|ui| {
        if ui.button("Copy the address").clicked() {
            ui.ctx().copy_text(address.to_owned());
            ui.data_mut(|data| data.insert_temp(copied_id, true));
        }
        if copied {
            layout::marked(ui, Mark::Filled, "Copied", layout::GOOD);
        }
    });
}

/// The zip's state, as of now: a zip the folder has changed since, or that's gone, is made again.
fn current(shared: &Shared, folder: &Path) -> Zipping {
    let mut zipping = shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Zipping::Made(zip) = &*zipping
        && !up_to_date(zip, folder)
    {
        *zipping = Zipping::NotYet;
    }
    zipping.clone()
}

/// Whether nothing in the folder changed after the zip was written. A download adds a file to a
/// folder, which changes that folder's time, so the folder and its direct entries cover a run.
fn up_to_date(zip: &Path, folder: &Path) -> bool {
    let modified = |path: &Path| path.metadata().and_then(|metadata| metadata.modified()).ok();
    let Some(zipped) = modified(zip) else { return false };
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    std::iter::once(folder.to_path_buf()).chain(entries).all(|path| modified(&path).is_none_or(|time| time <= zipped))
}

/// Zips on its own thread. It ends once the zip is written; the page shows the result when it
/// repaints, and a closed window simply loses it.
fn start(ctx: &egui::Context, shared: &Shared, folder: &Path) {
    *shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Zipping::Making;
    let (shared, folder, ctx) = (Arc::clone(shared), folder.to_path_buf(), ctx.clone());
    thread::spawn(move || {
        let zipping = match send::zip_folder(&folder) {
            Ok(zip) => {
                show_selected(&zip);
                Zipping::Made(zip)
            }
            Err(error) => Zipping::Failed(error.to_string()),
        };
        *shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = zipping;
        ctx.request_repaint();
    });
}

#[cfg(target_os = "macos")]
const MADE_HOW: &str = "It's selected in the Finder window that opened. Start an email to the address below and \
                        drag the zip into it.";
#[cfg(not(target_os = "macos"))]
const MADE_HOW: &str = "It's selected in the File Explorer window that opened. Start an email to the address below \
                        and drag the zip into it.";

#[cfg(target_os = "macos")]
const ZIP_BY_HAND: &str = "Show the folder below, Control-click it in Finder, choose Compress, and send the .zip.";
#[cfg(not(target_os = "macos"))]
const ZIP_BY_HAND: &str = "Show the folder below, right-click it in File Explorer, choose Compress to ZIP file (Send \
                           to › Compressed (zipped) folder on Windows 10), and send the .zip.";

/// Opens the folder in Finder or File Explorer. A failure leaves the path on screen to find by hand.
fn show(folder: &Path) {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(windows)]
    let program = "explorer";
    #[cfg(not(any(target_os = "macos", windows)))]
    let program = "xdg-open";
    let _ = std::process::Command::new(program).arg(folder).spawn();
}

/// Opens the folder that holds `file` with `file` selected. A failure leaves the button to try again.
fn show_selected(file: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(file).spawn();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer reads `/select,"path"` as one argument, so it's passed as written.
        let select = format!("/select,\"{}\"", file.display());
        let _ = std::process::Command::new("explorer").raw_arg(select).spawn();
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    if let Some(folder) = file.parent() {
        show(folder);
    }
}
