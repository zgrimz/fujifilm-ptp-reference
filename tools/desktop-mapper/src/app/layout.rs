//! What every page shares: the text sizes, the page's head with where it is in its flow, numbered
//! instructions, notices, and what to check when the camera isn't found.

use eframe::egui::{self, Color32, RichText};

use desktop_mapper::camera::CameraError;
use desktop_mapper::hand::HandStop;
use desktop_mapper::map::MapStop;

pub fn style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        for (text_style, font) in style.text_styles.iter_mut() {
            font.size = match text_style {
                egui::TextStyle::Heading => 24.0,
                egui::TextStyle::Small => 13.5,
                _ => 16.0,
            };
        }
        style.spacing.item_spacing.y = 10.0;
        style.spacing.button_padding = egui::vec2(16.0, 8.0);
    });
}

/// Where a page is in its flow: "Step 2 of 4 · Map".
pub struct Place {
    pub flow: &'static str,
    pub step: usize,
    pub steps: usize,
}

/// The page's head: where it is, then its title.
pub fn head(ui: &mut egui::Ui, place: Option<Place>, title: &str) {
    ui.add_space(6.0);
    if let Some(place) = place {
        ui.horizontal(|ui| {
            for step in 1..=place.steps {
                let filled = step <= place.step;
                let colour =
                    if filled { ui.visuals().selection.bg_fill } else { ui.visuals().widgets.inactive.bg_fill };
                let (rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 5.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, colour);
            }
            ui.add_space(6.0);
            ui.label(RichText::new(format!("{} · step {} of {}", place.flow, place.step, place.steps)).small().weak());
        });
    }
    ui.heading(title);
    ui.add_space(2.0);
}

pub fn text(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(text.into()).wrap());
}

pub fn small(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(text.into()).small()).wrap());
}

/// One numbered instruction, with a detail under it when there is one.
pub struct Instruction<'a> {
    pub text: std::borrow::Cow<'a, str>,
    pub detail: Option<std::borrow::Cow<'a, str>>,
}

impl<'a> Instruction<'a> {
    pub fn new(text: &'a str, detail: Option<&'a str>) -> Instruction<'a> {
        Instruction { text: text.into(), detail: detail.map(Into::into) }
    }
}

pub fn instructions(ui: &mut egui::Ui, items: &[Instruction<'_>]) {
    for (number, item) in items.iter().enumerate() {
        ui.horizontal_top(|ui| {
            ui.label(RichText::new(format!("{}", number + 1)).strong().size(18.0));
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(item.text.as_ref()).strong()).wrap());
                if let Some(detail) = &item.detail {
                    small(ui, detail.as_ref());
                }
            });
        });
    }
}

/// A checkbox the operator ticks once they've done what it says.
pub fn done_box(ui: &mut egui::Ui, done: &mut bool, text: &str, detail: Option<&str>) {
    ui.horizontal_top(|ui| {
        ui.checkbox(done, "");
        ui.vertical(|ui| {
            ui.add(egui::Label::new(RichText::new(text).strong()).wrap());
            if let Some(detail) = detail {
                small(ui, detail);
            }
        });
    });
}

#[derive(Clone, Copy)]
pub enum Tone {
    Good,
    Warning,
    Neutral,
}

/// A boxed notice: a result, a warning, or something to know before going on.
pub fn notice(ui: &mut egui::Ui, tone: Tone, title: &str, body: &[&str]) {
    let visuals = ui.visuals();
    let (fill, accent) = match tone {
        Tone::Good => (visuals.faint_bg_color, Color32::from_rgb(46, 160, 67)),
        Tone::Warning => (visuals.faint_bg_color, visuals.warn_fg_color),
        Tone::Neutral => (visuals.faint_bg_color, visuals.text_color()),
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.5, accent))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(title).strong().color(accent)).wrap());
            for line in body {
                text(ui, *line);
            }
        });
}

pub const GOOD: Color32 = Color32::from_rgb(46, 160, 67);

/// What the camera search found, for the pages that connect.
pub fn presence(ui: &mut egui::Ui, present: bool) {
    if present {
        marked(ui, Mark::Filled, "Camera found", GOOD);
    } else {
        marked(ui, Mark::Ring, "No camera found yet", ui.visuals().weak_text_color());
    }
}

pub enum Mark {
    Filled,
    Ring,
}

/// A line led by a painted dot. egui's built-in fonts have no ● or ○, so the dot is drawn.
pub fn marked(ui: &mut egui::Ui, mark: Mark, text: &str, colour: Color32) {
    ui.horizontal(|ui| {
        let size = ui.text_style_height(&egui::TextStyle::Body);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size * 0.7, size), egui::Sense::hover());
        let radius = size * 0.28;
        match mark {
            Mark::Filled => ui.painter().circle_filled(rect.center(), radius, colour),
            Mark::Ring => ui.painter().circle_stroke(rect.center(), radius, egui::Stroke::new(1.5, colour)),
        };
        ui.label(RichText::new(text).color(colour));
    });
}

/// The page's main button. Disabled, it loses its colour, so it doesn't look like it can be clicked.
pub fn primary(ui: &mut egui::Ui, enabled: bool, label: &str) -> bool {
    let button = if enabled {
        egui::Button::new(RichText::new(label).strong()).fill(ui.visuals().selection.bg_fill)
    } else {
        egui::Button::new(label)
    };
    ui.add_enabled(enabled, button).clicked()
}

/// What the operator still has to do before the page's main button works.
pub fn to_go_on(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().weak());
}

/// A camera error as the window says it: without the PTP operation the files record with it.
pub fn camera_error_text(error: &CameraError) -> String {
    match error {
        CameraError::Transport(_, error) => sentence(&error.to_string()),
        CameraError::Refused(_, code) => format!("The camera refused a request ({code})."),
        CameraError::Malformed(..) => "The camera's answer didn't make sense.".to_owned(),
        other => other.to_string(),
    }
}

/// A map stop as the window says it.
pub fn map_stop_text(stop: &MapStop) -> String {
    match stop {
        MapStop::Camera(error) => camera_error_text(error),
        other => other.to_string(),
    }
}

/// An ISO-by-hand stop as the window says it.
pub fn hand_stop_text(stop: &HandStop) -> String {
    match stop {
        HandStop::Camera(error) => camera_error_text(error),
        other => other.to_string(),
    }
}

fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|first| first.to_uppercase().collect::<String>()).unwrap_or_default();
    format!("{first}{}.", chars.as_str())
}

/// What to check when the camera can't be reached.
pub fn camera_help(ui: &mut egui::Ui) {
    ui.label(RichText::new("If the camera isn't found").strong());
    let mut items = vec![
        Instruction::new("Turn the camera on", Some("Wake it with the shutter button if it's dimmed.")),
        Instruction::new(
            "Check the USB setting",
            Some(
                "In the camera's menu, the USB connection setting must be USB RAW CONV./BACKUP RESTORE. The wording \
                 varies slightly between cameras.",
            ),
        ),
        Instruction::new(
            "Try another cable or port",
            Some("Some USB cables only charge. Use one that carries data, plugged straight into the computer."),
        ),
    ];
    items.push(Instruction::new(CLOSE_APPS, Some(CLOSE_APPS_DETAIL)));
    instructions(ui, &items);
}

#[cfg(target_os = "macos")]
pub const CLOSE_APPS: &str = "Quit Photos, Image Capture and X RAW Studio";
#[cfg(target_os = "macos")]
const CLOSE_APPS_DETAIL: &str = "Any of them can take the camera first. If Photos opens by itself when you plug the \
                                 camera in, open Image Capture, select the camera, and set Connecting this camera \
                                 opens to No application.";
#[cfg(not(target_os = "macos"))]
pub const CLOSE_APPS: &str = "Close X RAW Studio and the Photos app";
#[cfg(not(target_os = "macos"))]
const CLOSE_APPS_DETAIL: &str =
    "Any app that opens when the camera is plugged in can take it first. Close it, and dismiss any AutoPlay prompt.";

pub fn footer(ui: &mut egui::Ui) {
    ui.add_space(8.0);
    ui.label(
        RichText::new(
            "Connecting third-party software to your camera might void its warranty. Part of the \
             fujifilm-ptp-reference project; not made by or affiliated with Fujifilm.",
        )
        .small()
        .weak(),
    );
}
