//! The window: a welcome, then one guided flow at a time, each a series of pages with one thing to
//! do on each: the survey, the map, ISO set by hand after a map, and putting banks back after a map
//! that couldn't.
//!
//! Camera work runs on its own thread and reports through a channel, so the window keeps drawing
//! while USB transfers block. Starting new work drops the channel of the work before it, so a
//! superseded thread's reports go nowhere. A thread that ends without its result has panicked, and
//! the window shows that in place of the page that was waiting for it.

mod ended;
mod failure;
mod hand_screens;
mod layout;
mod licenses;
mod map_screens;
mod restore_screens;
mod sending;
mod survey_screens;
mod welcome;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;

use desktop_mapper::map;
use desktop_mapper::restore::{self, RestoreStop, Restored, RunToRestore};
use desktop_mapper::run_folder::Storage;
use desktop_mapper::survey::{self, Stage};
use desktop_mapper::transport::Connector;

use ended::Ended;
use hand_screens::{HandEvent, HandFlow, Received};
use map_screens::MapChoices;
pub use map_screens::{bank_state_text, live_restored_text, restored_text, stage_text, toning_text};
use welcome::Waiting;

const WINDOW_SIZE: [f32; 2] = [680.0, 720.0];
/// How often the connect pages look for the camera.
const PRESENCE_POLL: Duration = Duration::from_secs(1);

/// The icon for the window, and the Dock or taskbar when the program runs outside an app bundle.
fn window_icon() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).ok()
}

/// The renderers tried, in order, until one opens the window. Many Windows setups lack OpenGL 2:
/// virtual machines without 3D acceleration, Windows on ARM without Microsoft's compatibility
/// pack, Remote Desktop and the basic display driver. Windows tries Direct3D first.
#[cfg(windows)]
const RENDERERS: &[eframe::Renderer] = &[eframe::Renderer::Wgpu, eframe::Renderer::Glow];
#[cfg(not(windows))]
const RENDERERS: &[eframe::Renderer] = &[eframe::Renderer::Glow];

pub fn run(connector: Arc<dyn Connector + Sync>, storage: Storage) -> ExitCode {
    failure::report_panics();
    let mut failures = Vec::new();
    for &renderer in RENDERERS {
        match open_window(renderer, Arc::clone(&connector), storage.clone()) {
            Ok(()) => return ExitCode::SUCCESS,
            Err(error) => failures.push(format!("{renderer:?}: {error}")),
        }
    }
    failure::window_failed(&failures.join("\n"));
    ExitCode::FAILURE
}

fn open_window(renderer: eframe::Renderer, connector: Arc<dyn Connector + Sync>, storage: Storage) -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default().with_inner_size(WINDOW_SIZE).with_min_inner_size(WINDOW_SIZE);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, renderer, ..Default::default() };
    eframe::run_native(
        "Settings Mapper",
        options,
        Box::new(|creation| {
            layout::style(&creation.egui_ctx);
            let waiting = Waiting::find(&storage);
            Ok(Box::new(MapperApp {
                connector,
                storage,
                screen: Screen::Welcome(waiting),
                running: None,
                presence: Presence::default(),
                closing: Closing::default(),
            }))
        }),
    )
}

enum Screen {
    Welcome(Waiting),
    SurveyChecklist,
    Surveying(Stage),
    SurveyFinished(Box<survey::Finished>),
    SurveyStopped(Box<survey::Stopped>),
    MapSetup(MapChoices),
    Mapping { progress: map::Progress, bank: u16 },
    MapFinished(Box<map::Finished>),
    MapStopped(Box<map::Stopped>),
    Hand(Box<HandFlow>),
    RestoreReady(Box<RunToRestore>),
    Restoring(Box<RunToRestore>),
    Restored { run: Box<RunToRestore>, restored: Restored },
    RestoreStopped { run: Box<RunToRestore>, stop: RestoreStop },
    WorkEnded(Ended),
    Licenses,
}

enum Event {
    Survey(Stage),
    SurveyDone(Box<Result<survey::Finished, survey::Stopped>>),
    Map(map::Progress),
    MapDone(Box<Result<map::Finished, map::Stopped>>),
    CameraChecked(Box<Result<map::CameraCheck, map::MapStop>>),
    Hand(HandEvent),
    RestoreDone(Box<Result<Restored, RestoreStop>>),
}

/// Work running on its own thread. The thread ends on its own once it sends its result; only a
/// wait for the camera that was asked to stop ends without one.
struct Running {
    events: Receiver<Event>,
    /// Asks the work to stop: a map after its current step, a wait for the camera at once.
    stop: Arc<AtomicBool>,
}

/// Whether a camera is on the bus, as the connect pages show it.
#[derive(Default)]
struct Presence {
    present: bool,
    checked: Option<Instant>,
}

struct MapperApp {
    connector: Arc<dyn Connector + Sync>,
    storage: Storage,
    screen: Screen,
    running: Option<Running>,
    presence: Presence,
    closing: Closing,
}

/// Whether the window may close. While the app is writing to the camera, closing would end the
/// write partway, so the operator is asked first.
#[derive(Default, PartialEq, Eq)]
enum Closing {
    #[default]
    Open,
    Asking,
    Confirmed,
}

/// What a page's buttons ask for.
enum Action {
    Show(Screen),
    Welcome,
    StartSurvey,
    CheckCamera,
    StartMap(map::Request),
    StopMap,
    StartHand(PathBuf),
    Hand(hand_screens::HandAction),
    Restore(Box<RunToRestore>),
    LeaveAsTheyAre(Box<RunToRestore>),
}

/// What the work's thread holds.
struct Worker {
    connector: Arc<dyn Connector + Sync>,
    storage: Storage,
    stop: Arc<AtomicBool>,
    send: Box<dyn Fn(Event) + Send>,
    /// After `send`, which holds the channel: fields drop in this order, so the window finds the
    /// channel closed when it draws again.
    _repaint: RepaintWhenDropped,
}

/// Has the window draw again once the work's thread ends, however it ends. A thread that panics
/// sends nothing to draw for, and the window would wait on its page until something else woke it.
struct RepaintWhenDropped(egui::Context);

impl Drop for RepaintWhenDropped {
    fn drop(&mut self) {
        self.0.request_repaint();
    }
}

impl MapperApp {
    /// Runs `work` on its own thread, which sends its events through a new channel. Work already
    /// running is asked to stop and its channel dropped. Sends fail only once nobody listens.
    fn spawn(&mut self, ctx: &egui::Context, work: impl FnOnce(Worker) + Send + 'static) {
        if let Some(running) = self.running.take() {
            running.stop.store(true, Ordering::Relaxed);
        }
        let (sender, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            connector: Arc::clone(&self.connector),
            storage: self.storage.clone(),
            stop: Arc::clone(&stop),
            send: Box::new({
                let ctx = ctx.clone();
                move |event| {
                    let _ = sender.send(event);
                    ctx.request_repaint();
                }
            }),
            _repaint: RepaintWhenDropped(ctx.clone()),
        };
        thread::spawn(move || work(worker));
        self.running = Some(Running { events, stop });
    }

    fn start_survey(&mut self, ctx: &egui::Context) {
        self.spawn(ctx, |worker| {
            let mut progress = |stage| (worker.send)(Event::Survey(stage));
            let result = survey::survey_camera(worker.connector.as_ref(), &worker.storage, &mut progress);
            (worker.send)(Event::SurveyDone(Box::new(result)));
        });
        self.screen = Screen::Surveying(Stage::Connecting);
    }

    fn check_camera(&mut self, ctx: &egui::Context) {
        self.spawn(ctx, |worker| {
            let result = map::check_camera(worker.connector.as_ref());
            (worker.send)(Event::CameraChecked(Box::new(result)));
        });
        if let Screen::MapSetup(choices) = &mut self.screen {
            choices.camera = map_screens::CameraState::Checking;
        }
    }

    fn start_map(&mut self, ctx: &egui::Context, request: map::Request) {
        self.spawn(ctx, move |worker| {
            let mut progress = |progress| (worker.send)(Event::Map(progress));
            let result =
                map::map_camera(worker.connector.as_ref(), &worker.storage, request, &worker.stop, &mut progress);
            (worker.send)(Event::MapDone(Box::new(result)));
        });
        let progress =
            map::Progress { stage: map::Stage::Connecting, writes: 0, planned: map_screens::planned_changes() };
        self.screen = Screen::Mapping { progress, bank: request.bank };
    }

    fn start_restore(&mut self, ctx: &egui::Context, run: Box<RunToRestore>) {
        let to_restore = run.as_ref().clone();
        self.spawn(ctx, move |worker| {
            let result = restore::restore(worker.connector.as_ref(), &to_restore, &worker.storage.private);
            (worker.send)(Event::RestoreDone(Box::new(result)));
        });
        self.screen = Screen::Restoring(run);
    }

    fn stop_running(&mut self) {
        if let Some(running) = &self.running {
            running.stop.store(true, Ordering::Relaxed);
        }
    }

    fn stopping(&self) -> bool {
        self.running.as_ref().is_some_and(|running| running.stop.load(Ordering::Relaxed))
    }

    fn welcome(&mut self) {
        self.stop_running();
        self.running = None;
        self.screen = Screen::Welcome(Waiting::find(&self.storage));
    }

    fn camera_present(&mut self) -> bool {
        let due = self.presence.checked.is_none_or(|checked| checked.elapsed() >= PRESENCE_POLL);
        if due {
            self.presence = Presence { present: self.connector.camera_present(), checked: Some(Instant::now()) };
        }
        self.presence.present
    }

    fn receive_events(&mut self, ctx: &egui::Context) {
        loop {
            let Some(running) = &self.running else { return };
            match running.events.try_recv() {
                Ok(event) => self.receive(ctx, event),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    let asked_to_stop = running.stop.load(Ordering::Relaxed);
                    self.running = None;
                    self.thread_ended_without_result(asked_to_stop);
                    return;
                }
            }
        }
    }

    fn receive(&mut self, ctx: &egui::Context, event: Event) {
        let screen = std::mem::replace(&mut self.screen, Screen::Welcome(Waiting::default()));
        self.screen = match (event, screen) {
            (Event::Survey(stage), _) => Screen::Surveying(stage),
            (Event::Map(progress), Screen::Mapping { bank, .. }) => Screen::Mapping { progress, bank },
            (Event::SurveyDone(result), _) => {
                self.running = None;
                match *result {
                    Ok(finished) => Screen::SurveyFinished(Box::new(finished)),
                    Err(stopped) => Screen::SurveyStopped(Box::new(stopped)),
                }
            }
            (Event::MapDone(result), _) => {
                self.running = None;
                match *result {
                    Ok(finished) => Screen::MapFinished(Box::new(finished)),
                    Err(stopped) => Screen::MapStopped(Box::new(stopped)),
                }
            }
            (Event::CameraChecked(result), Screen::MapSetup(mut choices)) => {
                self.running = None;
                choices.checked(*result);
                Screen::MapSetup(choices)
            }
            (Event::Hand(event), Screen::Hand(mut flow)) => {
                if let Received::Finished(next) = flow.receive(event) {
                    self.running = None;
                    // The operator is at the camera, not the window: a Dock bounce or taskbar flash
                    // says the next step is on screen.
                    let attention = egui::UserAttentionType::Informational;
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(attention));
                    if let Some(job) = next {
                        let run = flow.shared_run();
                        self.spawn(ctx, move |worker| hand_screens::run_job(job, &run, worker));
                    }
                }
                Screen::Hand(flow)
            }
            (Event::RestoreDone(result), Screen::Restoring(run)) => {
                self.running = None;
                match *result {
                    Ok(restored) => Screen::Restored { run, restored },
                    Err(stop) => Screen::RestoreStopped { run, stop },
                }
            }
            (_, screen) => screen,
        };
    }

    /// Replaces the page that was waiting for the thread's result. A map's thread may have left a
    /// bank changed, so its page offers the map this computer can put back. `asked_to_stop` is the
    /// one case that isn't a panic: ISO by hand's wait for the camera ends quietly when stopped.
    fn thread_ended_without_result(&mut self, asked_to_stop: bool) {
        let screen = std::mem::replace(&mut self.screen, Screen::Welcome(Waiting::default()));
        self.screen = match screen {
            Screen::Surveying(_) => Screen::WorkEnded(Ended::Survey),
            Screen::Mapping { .. } => {
                Screen::WorkEnded(Ended::Map(restore::runs_to_restore(&self.storage).pop().map(Box::new)))
            }
            Screen::Restoring(run) => Screen::WorkEnded(Ended::Restore(run)),
            Screen::Hand(_) if !asked_to_stop => Screen::WorkEnded(Ended::ByHand),
            Screen::MapSetup(mut choices) => {
                choices.check_ended_without_result();
                Screen::MapSetup(choices)
            }
            screen => screen,
        };
    }

    fn act(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Show(screen) => self.screen = screen,
            Action::Welcome => self.welcome(),
            Action::StartSurvey => self.start_survey(ctx),
            Action::CheckCamera => self.check_camera(ctx),
            Action::StartMap(request) => self.start_map(ctx, request),
            Action::StopMap => self.stop_running(),
            Action::StartHand(folder) => {
                self.screen = match HandFlow::open(&folder, &self.storage.private) {
                    Ok(flow) => Screen::Hand(Box::new(flow)),
                    Err(error) => Screen::Hand(Box::new(HandFlow::failed(folder, error))),
                }
            }
            Action::Hand(action) => {
                // Stopped before the flow acts, so a waiting thread can't record what the operator
                // has just answered for: it checks under the run's lock before it reads.
                self.stop_running();
                if let Screen::Hand(flow) = &mut self.screen
                    && let Some(job) = flow.act(action, self.connector.simulated())
                {
                    let run = flow.shared_run();
                    self.spawn(ctx, move |worker| hand_screens::run_job(job, &run, worker));
                }
            }
            Action::Restore(run) => self.start_restore(ctx, run),
            Action::LeaveAsTheyAre(run) => {
                // The welcome lists the run again if the record didn't save, which says enough.
                let _ = restore::leave_as_they_are(&run);
                self.welcome();
            }
        }
    }
}

impl eframe::App for MapperApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive_events(ctx);
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if close_requested && self.writing_to_camera() && self.closing != Closing::Confirmed {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.closing = Closing::Asking;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let stopping = self.stopping();
        let present = match &self.screen {
            Screen::SurveyChecklist | Screen::MapSetup(_) | Screen::RestoreReady(_) => {
                ui.ctx().request_repaint_after(PRESENCE_POLL);
                self.camera_present()
            }
            _ => false,
        };
        let action = egui::CentralPanel::default()
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.page(ui, present, stopping)).inner
            })
            .inner;
        if let Some(action) = action {
            self.act(ui.ctx(), action);
        }
        if self.closing == Closing::Asking {
            self.ask_before_closing(ui.ctx());
        }
    }
}

impl MapperApp {
    /// Whether the app is changing the camera's banks right now: a map or a put-back.
    fn writing_to_camera(&self) -> bool {
        matches!(self.screen, Screen::Mapping { .. } | Screen::Restoring(_))
    }

    fn ask_before_closing(&mut self, ctx: &egui::Context) {
        let mapping = matches!(self.screen, Screen::Mapping { .. });
        let response = egui::Modal::new(egui::Id::unique("closing")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.heading("Close while the camera is being changed?");
            let text = if mapping {
                "Closing now leaves the bank partly changed. Stop and put it back first, or close anyway: the \
                 app offers to put the bank back the next time it opens."
            } else {
                "Closing now leaves the banks partly written. Wait a few seconds for it to finish, or close \
                 anyway: the app offers to put them back the next time it opens."
            };
            layout::text(ui, text);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let keep = if mapping { "Keep mapping" } else { "Keep going" };
                if layout::primary(ui, true, keep) {
                    self.closing = Closing::Open;
                }
                if ui.button("Close anyway").clicked() {
                    self.closing = Closing::Confirmed;
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        if response.should_close() && self.closing == Closing::Asking {
            self.closing = Closing::Open;
        }
        if !self.writing_to_camera() {
            self.closing = Closing::Open;
        }
    }

    fn page(&mut self, ui: &mut egui::Ui, present: bool, stopping: bool) -> Option<Action> {
        let simulated = self.connector.simulated().is_some();
        match &mut self.screen {
            Screen::Welcome(waiting) => welcome::page(ui, waiting),
            Screen::SurveyChecklist => survey_screens::checklist(ui, present),
            Screen::Surveying(stage) => survey_screens::running(ui, *stage),
            Screen::SurveyFinished(finished) => survey_screens::finished(ui, finished),
            Screen::SurveyStopped(stopped) => survey_screens::stopped(ui, stopped),
            Screen::MapSetup(choices) => map_screens::setup(ui, choices, present),
            Screen::Mapping { progress, bank } => map_screens::running(ui, progress, *bank, stopping),
            Screen::MapFinished(finished) => map_screens::finished(ui, finished),
            Screen::MapStopped(stopped) => map_screens::stopped(ui, stopped, &self.storage.private),
            Screen::Hand(flow) => hand_screens::page(ui, flow, simulated),
            Screen::RestoreReady(run) => restore_screens::ready(ui, run, present),
            Screen::Restoring(run) => restore_screens::restoring(ui, run),
            Screen::Restored { run, restored } => restore_screens::restored(ui, run, restored),
            Screen::RestoreStopped { run, stop } => restore_screens::stopped(ui, run, stop),
            Screen::WorkEnded(ended) => ended::page(ui, ended),
            Screen::Licenses => licenses::page(ui),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use desktop_mapper::fake::{Faults, SimulatedConnector};
    use desktop_mapper::hand::HandStop;
    use desktop_mapper::plan::Level;
    use desktop_mapper::ptp::{self, Operation};

    use super::*;

    #[test]
    fn decodes_the_window_icon() {
        let icon = super::window_icon().expect("the bundled icon is a PNG");
        assert_eq!((icon.width, icon.height), (256, 256));
    }

    const REQUEST: map::Request = map::Request {
        bank: 7,
        check_bank: Some(6),
        level: Level::Quick,
        auto_update: map::AutoUpdate::Off,
        live_at_check: None,
    };

    /// An app with its own folders under the system's temporary one, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir().join(format!("desktop-mapper-app-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Scratch(path)
        }

        fn storage(&self) -> Storage {
            Storage { runs: self.0.join("runs"), private: self.0.join("private") }
        }

        fn app(&self, screen: Screen) -> MapperApp {
            MapperApp {
                connector: Arc::new(SimulatedConnector::new(Faults::default())),
                storage: self.storage(),
                screen,
                running: None,
                presence: Presence::default(),
                closing: Closing::default(),
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Runs `work` on the app's thread and takes its events until the thread has ended.
    fn after(app: &mut MapperApp, work: impl FnOnce(Worker) + Send + 'static) {
        let ctx = egui::Context::default();
        app.spawn(&ctx, work);
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.running.is_some() {
            assert!(Instant::now() < deadline, "the window never noticed that the thread ended");
            app.receive_events(&ctx);
            thread::yield_now();
        }
    }

    fn mapping() -> Screen {
        let progress = map::Progress { stage: map::Stage::Baseline, writes: 0, planned: 1 };
        Screen::Mapping { progress, bank: REQUEST.bank }
    }

    #[test]
    fn says_so_when_a_map_s_thread_ends_without_its_result() {
        let scratch = Scratch::new("map-ended");
        let mut app = scratch.app(mapping());
        after(&mut app, |_worker| {});
        assert!(matches!(app.screen, Screen::WorkEnded(Ended::Map(None))));
    }

    #[test]
    fn offers_to_put_back_the_map_a_thread_left_partway() {
        let scratch = Scratch::new("map-left-partway");
        let map = |camera: &SimulatedConnector, storage: &Storage| {
            let _ = map::map_camera(camera, storage, REQUEST, &AtomicBool::new(false), &mut |_| {});
        };
        // The transaction after the map's first film simulation write, found on a run of its own.
        let probe = SimulatedConnector::new(Faults::default());
        map(&probe, &Storage { runs: scratch.0.join("probe"), private: scratch.0.join("probe-private") });
        let is_write =
            |request: &ptp::Request| request.operation == Operation::SetDevicePropValue && request.params == [0xD192];
        let write = probe.record.lock().unwrap().requests.iter().position(is_write).unwrap();
        map(
            &SimulatedConnector::new(Faults { disconnect_at: Some(write + 1), ..Faults::default() }),
            &scratch.storage(),
        );

        let mut app = scratch.app(mapping());
        after(&mut app, |_worker| panic!("the map's thread panics in this test"));
        let Screen::WorkEnded(Ended::Map(Some(run))) = &app.screen else { panic!("no map to put back is offered") };
        assert_eq!(run.banks(), [7, 6]);
    }

    #[test]
    fn keeps_the_result_a_thread_sent_before_it_ended() {
        let scratch = Scratch::new("map-done");
        let mut app = scratch.app(mapping());
        after(&mut app, |worker| {
            let stop = AtomicBool::new(true);
            let result = map::map_camera(worker.connector.as_ref(), &worker.storage, REQUEST, &stop, &mut |_| {});
            (worker.send)(Event::MapDone(Box::new(result)));
        });
        assert!(matches!(app.screen, Screen::MapStopped(_)));
    }

    #[test]
    fn tells_a_stopped_wait_for_the_camera_from_a_thread_that_failed() {
        let scratch = Scratch::new("by-hand");
        let by_hand = || Screen::Hand(Box::new(HandFlow::failed(PathBuf::new(), HandStop::MapNotCompleted)));
        let mut app = scratch.app(by_hand());
        after(&mut app, |worker| worker.stop.store(true, Ordering::Relaxed));
        assert!(matches!(app.screen, Screen::Hand(_)));
        app.screen = by_hand();
        after(&mut app, |_worker| {});
        assert!(matches!(app.screen, Screen::WorkEnded(Ended::ByHand)));
    }

    #[test]
    fn ends_a_camera_check_whose_thread_ended_without_its_result() {
        let scratch = Scratch::new("check");
        let mut choices = MapChoices::default();
        choices.camera = map_screens::CameraState::Checking;
        let mut app = scratch.app(Screen::MapSetup(choices));
        after(&mut app, |_worker| {});
        let Screen::MapSetup(choices) = &app.screen else { panic!("the setup page is gone") };
        assert!(matches!(choices.camera, map_screens::CameraState::Refused { survey_instead: false, .. }));
    }
}
