//! ISO set by hand, after a map: a reconnect with nothing changed, each value in turn, and the
//! bank's ISO put back, each a page that waits for the operator to unplug the camera, set the value
//! and plug it back in.
//!
//! The run is shared with the thread that waits and downloads. A thread superseded by the
//! operator's next choice is told to stop, and checks that under the run's lock before it reads,
//! so only the newest one records anything.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use desktop_mapper::camera::CameraError;
use desktop_mapper::fake::SimulatedConnector;
use desktop_mapper::hand::{self, HandRun, HandStop, NothingSet, Original, Pending, PutBack, Recorded, StartingIso};
use desktop_mapper::map::AutoUpdate;
use desktop_mapper::transport::{ConnectError, Connector};

use super::layout;
use super::{Event, Worker};

pub use pages::page;

mod pages;

const POLL: Duration = Duration::from_millis(300);
/// How long after the camera appears before it's opened: macOS's own camera software opens a new
/// device too, and the camera may still be starting up.
const SETTLE: Duration = Duration::from_millis(1500);
/// How many times a camera that's present but can't be opened yet is tried again, a second apart.
const OPEN_ATTEMPTS: usize = 8;

/// What the page asks the operator for.
enum Phase {
    Intro,
    /// A reconnect with nothing set.
    Control,
    Value(&'static str),
    Held(Held),
    PutBack(Original),
    PutBackDiffers,
    Done(Option<PutBack>),
    Failed(String),
}

/// A download held back until the operator says what happened.
enum Held {
    BankChanged(Pending),
    Unchanged { label: &'static str, pending: Pending, stored_like: Option<String> },
}

/// What the thread is doing.
#[derive(Clone, Debug)]
pub enum Wait {
    Idle,
    Unplug,
    Camera,
    Reading,
    /// The download didn't happen; another try can follow.
    Problem {
        text: String,
        advice: Option<&'static str>,
    },
}

#[derive(Clone, Copy, Debug)]
pub enum JobKind {
    Control,
    Value(&'static str),
    PutBack,
}

/// What the thread does: wait for the cable to come out and go back in, or only for the camera,
/// then download.
#[derive(Clone, Copy, Debug)]
pub struct Job {
    kind: JobKind,
    unplug_first: bool,
}

/// What a report from the thread means for it.
pub enum Received {
    /// It's still waiting or reading.
    Waiting,
    /// It has ended; the page may need another to wait for what it asks next.
    Finished(Option<Job>),
}

pub enum HandEvent {
    Wait(Wait),
    Control(Result<NothingSet, HandStop>),
    Value(&'static str, Result<Recorded, HandStop>),
    PutBack(Result<PutBack, HandStop>),
}

pub enum HandAction {
    /// Starts with the intro's answers.
    Begin,
    /// Takes back the value recorded or skipped last, and asks it again.
    Undo,
    /// Takes back an earlier value, and asks it next.
    Redo(&'static str),
    /// Download now, with the camera left connected.
    ReadNow,
    /// Wait for the cable to come out and go back in again.
    Again,
    NotOffered(&'static str),
    Keep,
    StopValues,
    FinishWithoutCheck,
    /// Set the value on the simulated camera, then download.
    Simulate,
}

pub struct HandFlow {
    folder: PathBuf,
    run: Option<Arc<Mutex<HandRun>>>,
    bank: u16,
    auto_update: Option<AutoUpdate>,
    phase: Phase,
    wait: Wait,
    /// What the last download recorded, shown on the next page.
    last: Option<String>,
    /// The intro's answers, as the operator gives them.
    intro: Intro,
}

/// The intro's questions.
#[derive(Clone, Copy, Default)]
pub struct Intro {
    pub starting: Option<StartingIso>,
    pub turn_auto_update_on: bool,
}

impl HandFlow {
    /// Opens the map in `folder`, with the tool's private folder `private`.
    pub fn open(folder: &Path, private: &Path) -> Result<HandFlow, HandStop> {
        let run = HandRun::open(folder, private)?;
        let auto_update = match run.auto_update() {
            "on" => Some(AutoUpdate::On),
            "off" => Some(AutoUpdate::Off),
            _ => None,
        };
        let intro = Intro { starting: run.starting(), turn_auto_update_on: run.auto_update_turned_on() };
        Ok(HandFlow {
            folder: folder.to_path_buf(),
            bank: run.bank,
            auto_update,
            run: Some(Arc::new(Mutex::new(run))),
            phase: Phase::Intro,
            wait: Wait::Idle,
            last: None,
            intro,
        })
    }

    pub fn failed(folder: PathBuf, error: HandStop) -> HandFlow {
        let phase = Phase::Failed(layout::hand_stop_text(&error));
        HandFlow {
            folder,
            run: None,
            bank: 0,
            auto_update: None,
            phase,
            wait: Wait::Idle,
            last: None,
            intro: Intro::default(),
        }
    }

    /// How the operator saves a value into the bank: by itself when AUTO UPDATE CUSTOM SETTING is on,
    /// as the map recorded it or as the operator turned it on for the values.
    fn saving(&self) -> Option<AutoUpdate> {
        if self.run.is_some() && self.run().auto_update_turned_on() { Some(AutoUpdate::On) } else { self.auto_update }
    }

    pub fn shared_run(&self) -> Arc<Mutex<HandRun>> {
        Arc::clone(self.run.as_ref().expect("a job runs only on a run that opened"))
    }

    fn run(&self) -> MutexGuard<'_, HandRun> {
        // A thread that panicked under the lock left the run as its last save had it.
        let run = self.run.as_ref().expect("pages that use the run exist only for a run that opened");
        run.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The page for the next thing to ask, and the job that waits for it.
    fn advance(&mut self) -> Option<Job> {
        let (control, next) = {
            let run = self.run();
            (run.has_control(), run.next_value())
        };
        self.phase = match (control, next) {
            (false, _) => Phase::Control,
            (true, Some(value)) => Phase::Value(value),
            (true, None) => return self.ask_for_put_back(),
        };
        self.job(true)
    }

    fn ask_for_put_back(&mut self) -> Option<Job> {
        let (original, last) = {
            let run = self.run();
            (run.original(), run.last_recorded())
        };
        let already = matches!(&original, Original::Matches(labels) if last.is_some_and(|last| labels.contains(&last)));
        self.phase = Phase::PutBack(original);
        self.job(!already)
    }

    /// The job the current page waits on.
    fn job(&mut self, unplug_first: bool) -> Option<Job> {
        let kind = match self.phase {
            Phase::Control => JobKind::Control,
            Phase::Value(label) => JobKind::Value(label),
            Phase::PutBack(_) | Phase::PutBackDiffers => JobKind::PutBack,
            _ => return None,
        };
        if matches!(self.phase, Phase::PutBackDiffers) {
            let original = self.run().original();
            self.phase = Phase::PutBack(original);
        }
        self.wait = if unplug_first { Wait::Unplug } else { Wait::Camera };
        Some(Job { kind, unplug_first })
    }

    /// Acts on the operator's choice, and returns the job to start, if any.
    pub fn act(&mut self, action: HandAction, simulated: Option<&SimulatedConnector>) -> Option<Job> {
        match action {
            HandAction::Begin => {
                let Intro { starting, turn_auto_update_on } = self.intro;
                let starting = starting?;
                let saved = {
                    let mut run = self.run();
                    run.set_starting(starting).and_then(|()| run.set_auto_update_turned_on(turn_auto_update_on))
                };
                match saved {
                    Ok(()) => self.advance(),
                    Err(error) => self.problem(HandStop::Folder(error)),
                }
            }
            HandAction::Undo => {
                let last = self.run().last_done()?;
                self.take_back(&last)
            }
            HandAction::Redo(label) => self.take_back(label),
            HandAction::ReadNow => self.job(false),
            HandAction::Again => {
                if let Phase::Held(held) = &self.phase {
                    self.phase = match held {
                        Held::BankChanged(_) => Phase::Control,
                        Held::Unchanged { label, .. } => Phase::Value(label),
                    };
                }
                self.job(true)
            }
            HandAction::NotOffered(label) => {
                let noted = self.run().record_not_offered(label);
                self.after_save(noted, format!("ISO {label} noted as not on your camera"))
            }
            HandAction::Keep => {
                let Phase::Held(held) = std::mem::replace(&mut self.phase, Phase::Intro) else { return None };
                let (pending, kept) = match held {
                    Held::BankChanged(pending) => (pending, "The practice unplug recorded".to_owned()),
                    Held::Unchanged { label, pending, .. } => (pending, format!("ISO {label} recorded")),
                };
                let saved = self.run().keep(pending);
                self.after_save(saved, kept)
            }
            HandAction::StopValues => self.ask_for_put_back(),
            HandAction::FinishWithoutCheck => {
                let saved = self.run().finish(None);
                if let Err(error) = saved {
                    return self.problem(HandStop::Folder(error));
                }
                self.phase = Phase::Done(None);
                self.wait = Wait::Idle;
                None
            }
            HandAction::Simulate => {
                let camera = simulated?;
                let starting = match self.run().starting() {
                    Some(StartingIso::Known(label)) => Some(label),
                    _ => None,
                };
                let label = match &self.phase {
                    Phase::Value(label) => Some(*label),
                    Phase::PutBack(_) if starting.is_some() => starting,
                    Phase::PutBack(Original::Matches(labels)) => labels.first().map(String::as_str).and_then(guided),
                    _ => None,
                };
                if let Some(label) = label {
                    camera.set_iso_by_hand(label, self.bank, true);
                }
                self.job(false)
            }
        }
    }

    /// Withdraws `label` and asks it again.
    fn take_back(&mut self, label: &str) -> Option<Job> {
        let withdrawn = self.run().withdraw(label);
        match withdrawn {
            Ok(_) => {
                self.last = None;
                self.advance()
            }
            Err(error) => self.problem(HandStop::Folder(error)),
        }
    }

    /// Goes on once a step is saved into the run folder.
    fn after_save(&mut self, saved: std::io::Result<()>, recorded: String) -> Option<Job> {
        match saved {
            Ok(()) => {
                self.last = Some(recorded);
                self.advance()
            }
            Err(error) => self.problem(HandStop::Folder(error)),
        }
    }

    fn problem(&mut self, stop: HandStop) -> Option<Job> {
        self.wait = Wait::Problem { text: layout::hand_stop_text(&stop), advice: stop.advice() };
        None
    }

    /// Takes the thread's report.
    pub fn receive(&mut self, event: HandEvent) -> Received {
        let next = match event {
            HandEvent::Wait(wait) => {
                self.wait = wait;
                return Received::Waiting;
            }
            HandEvent::Control(Ok(NothingSet::Recorded)) => {
                self.last = Some("The practice unplug recorded".into());
                self.advance()
            }
            HandEvent::Control(Ok(NothingSet::BankChanged(pending))) => self.hold(Held::BankChanged(pending)),
            HandEvent::Value(label, Ok(Recorded::Changed)) => {
                self.last = Some(format!("ISO {label} recorded"));
                self.advance()
            }
            HandEvent::Value(label, Ok(Recorded::Unchanged { pending, stored_like })) => {
                self.hold(Held::Unchanged { label, pending, stored_like })
            }
            HandEvent::PutBack(Ok(PutBack::Differs)) => {
                self.phase = Phase::PutBackDiffers;
                self.wait = Wait::Idle;
                None
            }
            HandEvent::PutBack(Ok(put_back)) => {
                self.phase = Phase::Done(Some(put_back));
                self.wait = Wait::Idle;
                None
            }
            HandEvent::Control(Err(stop)) | HandEvent::Value(_, Err(stop)) | HandEvent::PutBack(Err(stop)) => {
                if stop.ends_mapping() {
                    self.phase = Phase::Failed(layout::hand_stop_text(&stop));
                    self.wait = Wait::Idle;
                } else {
                    self.problem(stop);
                }
                None
            }
        };
        Received::Finished(next)
    }

    fn hold(&mut self, held: Held) -> Option<Job> {
        self.phase = Phase::Held(held);
        self.wait = Wait::Idle;
        None
    }
}

/// The guided value that `label` names.
fn guided(label: &str) -> Option<&'static str> {
    hand::ISO_VALUES.iter().copied().find(|value| *value == label)
}

/// Waits as `job` says, then downloads and records, reporting through `worker`.
pub fn run_job(job: Job, run: &Arc<Mutex<HandRun>>, worker: Worker) {
    let send = |event| (worker.send)(Event::Hand(event));
    let connector = worker.connector.as_ref();
    let stopped = || worker.stop.load(Ordering::Relaxed);
    if job.unplug_first {
        send(HandEvent::Wait(Wait::Unplug));
        if !wait_until(&worker.stop, || !connector.camera_present()) {
            return;
        }
    }
    send(HandEvent::Wait(Wait::Camera));
    if !wait_until(&worker.stop, || connector.camera_present()) || !pause(&worker.stop, SETTLE) {
        return;
    }
    send(HandEvent::Wait(Wait::Reading));
    for attempt in 1..=OPEN_ATTEMPTS {
        let mut run = run.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if stopped() {
            return;
        }
        let event = download(job.kind, &mut run, connector);
        drop(run);
        if not_open_yet(&event) && attempt < OPEN_ATTEMPTS {
            if !pause(&worker.stop, Duration::from_secs(1)) {
                return;
            }
            continue;
        }
        send(event);
        return;
    }
}

fn download(kind: JobKind, run: &mut HandRun, connector: &dyn Connector) -> HandEvent {
    match kind {
        JobKind::Control => HandEvent::Control(run.record_nothing_changed(connector)),
        JobKind::Value(label) => HandEvent::Value(label, run.record(connector, label)),
        JobKind::PutBack => HandEvent::PutBack(run.check_put_back(connector)),
    }
}

/// A camera on the bus that couldn't be opened yet: it's still starting, or the system has it.
fn not_open_yet(event: &HandEvent) -> bool {
    let stop = match event {
        HandEvent::Control(Err(stop)) | HandEvent::Value(_, Err(stop)) | HandEvent::PutBack(Err(stop)) => stop,
        _ => return false,
    };
    matches!(stop, HandStop::Camera(CameraError::Connect(ConnectError::NoCamera | ConnectError::InterfaceBusy)))
}

/// Polls `ready` until it's true; false when told to stop first.
fn wait_until(stop: &AtomicBool, mut ready: impl FnMut() -> bool) -> bool {
    loop {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        if ready() {
            return true;
        }
        thread::sleep(POLL);
    }
}

fn pause(stop: &AtomicBool, length: Duration) -> bool {
    let mut left = length;
    while !left.is_zero() {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let step = left.min(POLL);
        thread::sleep(step);
        left -= step;
    }
    !stop.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use desktop_mapper::fake::{Faults, SimulatedConnector};
    use desktop_mapper::map::{self, Request};
    use desktop_mapper::plan::Level;
    use desktop_mapper::run_folder::Storage;

    use super::*;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn mapped(name: &str) -> (Folder, PathBuf, SimulatedConnector) {
        let root = std::env::temp_dir().join(format!("desktop-mapper-hand-screens-{name}-{}", std::process::id()));
        let camera = SimulatedConnector::new(Faults::default());
        let request = Request {
            bank: 7,
            check_bank: Some(6),
            level: Level::Quick,
            auto_update: AutoUpdate::Off,
            live_at_check: None,
        };
        let storage = Storage { runs: root.clone(), private: root.join("private") };
        let finished = map::map_camera(&camera, &storage, request, &AtomicBool::new(false), &mut |_| {});
        let folder = finished.unwrap_or_else(|_| panic!("map stopped")).folder;
        (Folder(root), folder, camera)
    }

    /// The private folder `mapped` gives a run.
    fn private(folder: &Path) -> PathBuf {
        folder.parent().unwrap().join("private")
    }

    /// Runs `job` at once, as its thread would once the camera is back.
    fn finish(flow: &mut HandFlow, job: Job, camera: &SimulatedConnector) -> Option<Job> {
        let event = download(job.kind, &mut flow.run(), camera);
        match flow.receive(event) {
            Received::Finished(next) => next,
            Received::Waiting => panic!("a download ends its job"),
        }
    }

    /// Answers the intro with `starting` and starts.
    fn begin(flow: &mut HandFlow, starting: StartingIso) -> Job {
        flow.intro.starting = Some(starting);
        flow.act(HandAction::Begin, None).unwrap()
    }

    /// Notes every value asked before `label` as not offered, and returns the job for `label`.
    fn skip_to(flow: &mut HandFlow, mut job: Job, label: &str) -> Job {
        while !matches!(job.kind, JobKind::Value(asked) if asked == label) {
            let JobKind::Value(asked) = job.kind else { panic!("asked for {:?}", job.kind) };
            job = flow.act(HandAction::NotOffered(asked), None).unwrap();
        }
        job
    }

    #[test]
    fn starts_only_once_the_starting_iso_is_answered() {
        let (_root, folder, _camera) = mapped("unanswered");
        let mut flow = HandFlow::open(&folder, &private(&folder)).unwrap();
        assert!(flow.act(HandAction::Begin, None).is_none());
        assert!(matches!(flow.phase, Phase::Intro));
        flow.intro.turn_auto_update_on = true;
        begin(&mut flow, StartingIso::Known("500"));
        assert!(matches!(flow.saving(), Some(AutoUpdate::On)));
        let reopened = HandFlow::open(&folder, &private(&folder)).unwrap();
        assert!(matches!(reopened.intro.starting, Some(StartingIso::Known("500"))));
        assert!(reopened.intro.turn_auto_update_on);
    }

    #[test]
    fn asks_the_starting_iso_last_so_setting_it_puts_the_bank_back() {
        let (_root, folder, camera) = mapped("starting");
        let mut flow = HandFlow::open(&folder, &private(&folder)).unwrap();
        let job = begin(&mut flow, StartingIso::Known("500"));
        let job = finish(&mut flow, job, &camera).unwrap();
        let job = skip_to(&mut flow, job, "AUTO3");
        camera.set_iso_by_hand("AUTO3", 7, true);
        let job = finish(&mut flow, job, &camera).unwrap();
        assert!(matches!(job.kind, JobKind::Value("500")));
        camera.set_iso_by_hand("500", 7, true);
        let check = finish(&mut flow, job, &camera).unwrap();
        assert!(matches!((check.kind, check.unplug_first), (JobKind::PutBack, false)));
        assert!(finish(&mut flow, check, &camera).is_none());
        assert!(matches!(flow.phase, Phase::Done(Some(PutBack::Matches))));
    }

    #[test]
    fn undoes_the_last_value_and_redoes_an_earlier_one() {
        let (_root, folder, camera) = mapped("undo");
        let mut flow = HandFlow::open(&folder, &private(&folder)).unwrap();
        let job = begin(&mut flow, StartingIso::NotSure);
        let job = finish(&mut flow, job, &camera).unwrap();
        camera.set_iso_by_hand("L 64", 7, true);
        let job = finish(&mut flow, job, &camera).unwrap();
        let job = flow.act(
            HandAction::NotOffered(match job.kind {
                JobKind::Value(label) => label,
                _ => panic!("asked for {:?}", job.kind),
            }),
            None,
        );
        assert!(matches!(job.map(|job| job.kind), Some(JobKind::Value("L 100"))));
        let undone = flow.act(HandAction::Undo, None).unwrap();
        assert!(matches!((undone.kind, undone.unplug_first), (JobKind::Value("L 80"), true)));
        let redo = flow.act(HandAction::Redo("L 64"), None).unwrap();
        assert!(matches!(redo.kind, JobKind::Value("L 64")));
        assert_eq!(flow.run().recorded(), 0);
        camera.set_iso_by_hand("L 64", 7, true);
        let next = finish(&mut flow, redo, &camera).unwrap();
        assert!(matches!(next.kind, JobKind::Value("L 80")));
        assert_eq!(flow.run().recorded(), 1);
    }

    #[test]
    fn walks_from_the_reconnect_through_the_values_to_the_put_back() {
        let (_root, folder, camera) = mapped("walk");
        let mut flow = HandFlow::open(&folder, &private(&folder)).unwrap();
        let job = begin(&mut flow, StartingIso::NotSure);
        assert!(matches!((job.kind, job.unplug_first), (JobKind::Control, true)));
        let job = finish(&mut flow, job, &camera).unwrap();
        assert!(matches!(job.kind, JobKind::Value("L 64")));
        camera.set_iso_by_hand("L 64", 7, true);
        let job = finish(&mut flow, job, &camera).unwrap();
        assert!(matches!(job.kind, JobKind::Value("L 80")));
        assert_eq!(flow.last.as_deref(), Some("ISO L 64 recorded"));
        let job = flow.act(HandAction::NotOffered("L 80"), None).unwrap();
        assert!(matches!(job.kind, JobKind::Value("L 100")));
        let job = flow.act(HandAction::StopValues, None).unwrap();
        assert!(matches!(flow.phase, Phase::PutBack(Original::NoValueMatches)));
        camera.set_iso_by_hand("500", 7, true);
        assert!(finish(&mut flow, job, &camera).is_none());
        assert!(matches!(flow.phase, Phase::Done(Some(PutBack::Matches))));
    }

    #[test]
    fn holds_a_value_left_unsaved_until_the_operator_tries_again_or_keeps_it() {
        let (_root, folder, camera) = mapped("held");
        let mut flow = HandFlow::open(&folder, &private(&folder)).unwrap();
        let job = begin(&mut flow, StartingIso::NotSure);
        let job = finish(&mut flow, job, &camera).unwrap();
        assert!(finish(&mut flow, job, &camera).is_none());
        assert!(matches!(flow.phase, Phase::Held(Held::Unchanged { label: "L 64", stored_like: None, .. })));
        let again = flow.act(HandAction::Again, None).unwrap();
        assert!(matches!((again.kind, again.unplug_first), (JobKind::Value("L 64"), true)));
        assert!(finish(&mut flow, again, &camera).is_none());
        let next = flow.act(HandAction::Keep, None).unwrap();
        assert!(matches!(next.kind, JobKind::Value("L 80")));
        assert_eq!(flow.run().recorded(), 1);
    }

    #[test]
    fn notes_a_value_the_camera_lacks_from_the_page_that_held_it() {
        let (_root, folder, camera) = mapped("lacks");
        let mut flow = HandFlow::open(&folder, &private(&folder)).unwrap();
        let job = begin(&mut flow, StartingIso::NotSure);
        let job = finish(&mut flow, job, &camera).unwrap();
        assert!(finish(&mut flow, job, &camera).is_none());
        assert!(matches!(flow.phase, Phase::Held(Held::Unchanged { label: "L 64", .. })));
        let next = flow.act(HandAction::NotOffered("L 64"), None).unwrap();
        assert!(matches!(next.kind, JobKind::Value("L 80")));
        let run = flow.run();
        assert_eq!((run.recorded(), run.done().len()), (0, 1));
    }

    #[test]
    fn asks_for_nothing_to_be_put_back_when_the_last_value_was_the_original() {
        let (_root, folder, camera) = mapped("original");
        let mut flow = HandFlow::open(&folder, &private(&folder)).unwrap();
        let job = begin(&mut flow, StartingIso::NotSure);
        let mut job = finish(&mut flow, job, &camera).unwrap();
        for label in ["L 64", "500"] {
            job = skip_to(&mut flow, job, label);
            camera.set_iso_by_hand(label, 7, true);
            job = finish(&mut flow, job, &camera).unwrap();
        }
        let put_back = flow.act(HandAction::StopValues, None).unwrap();
        assert!(!put_back.unplug_first);
        assert!(finish(&mut flow, put_back, &camera).is_none());
        assert!(matches!(flow.phase, Phase::Done(Some(PutBack::Matches))));
    }
}
