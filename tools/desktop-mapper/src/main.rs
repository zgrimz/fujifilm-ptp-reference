// A double-clicked Windows build shouldn't open a console window beside its own.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use desktop_mapper::fake::{Faults, SimulatedConnector};
use desktop_mapper::map::{self, AutoUpdate, Progress, Request};
use desktop_mapper::plan::{self, Level};
use desktop_mapper::restore::{self, RunToRestore};
use desktop_mapper::run_folder::{self, Storage};
use desktop_mapper::survey::{self, Stage};
use desktop_mapper::transport::Connector;

const USAGE: &str = "\
usage: desktop-mapper [--simulated]
       desktop-mapper survey [--simulated] [--out DIR]
       desktop-mapper map [--bank N] [--check-bank N | --no-check-bank] [--sweep quick|standard|full]
                          [--auto-update on|off|unknown] [--simulated] [--out DIR] [--yes]
       desktop-mapper restore [RUN-FOLDER [--leave]] [--simulated] [--out DIR]

With no command, opens the window. `survey` runs the read-only survey in the terminal. `map` checks
the camera first: a body whose banks the record finds no USB path to is refused, as is one that
reports no serial number, and the others must select and read back each bank. It then writes each
setting of bank N (default: the camera's last bank) in turn, downloads the settings file after each
write, and puts the bank back after each setting; it also writes a test name once into the check
bank (default: the bank below N). It asks for the bank number before it writes unless --yes is
given, and Ctrl-C stops it after the current step, with the bank put back. It won't start while an
earlier map's banks may not be put back.

`restore` lists the map runs whose banks may not be put back. Given one's folder, it checks that the
connected camera is the one that run mapped and writes each bank back from the backups the map kept
on this computer; with --leave, it records that the banks stay as they are instead.

Runs go under DIR (default: settings-mapper-runs in your Documents folder). --simulated uses a
simulated camera instead of the one connected, and writes its runs to settings-mapper-simulated-runs
in the system's temporary folder unless --out says otherwise. Backups, a copy of each map's first
settings file and the key for the camera's code stay in Settings Mapper in your user's application
data, never in a run.";

enum Command {
    Window { simulated: bool },
    Survey { simulated: bool, out: PathBuf },
    Map { simulated: bool, out: PathBuf, choices: MapArgs, confirmed: bool },
    Restore { simulated: bool, out: PathBuf, run: Option<PathBuf>, leave: bool },
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse(&args) {
        Ok(Command::Window { simulated }) => {
            app::run(connector(simulated), storage(simulated, default_root(simulated)))
        }
        Ok(Command::Survey { simulated, out }) => {
            survey_in_terminal(connector(simulated).as_ref(), &storage(simulated, out))
        }
        Ok(Command::Map { simulated, out, choices, confirmed }) => {
            map_in_terminal(connector(simulated).as_ref(), &storage(simulated, out), choices, confirmed)
        }
        Ok(Command::Restore { simulated, out, run, leave }) => {
            restore_in_terminal(connector(simulated).as_ref(), &storage(simulated, out), run.as_deref(), leave)
        }
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn parse(args: &[String]) -> Result<Command, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let command = args.next_if(|arg| ["survey", "map", "restore"].contains(arg));
    let mapping = command == Some("map");
    let restoring = command == Some("restore");
    let mut run = None;
    let mut leave = false;
    let mut simulated = false;
    let mut out = None;
    let mut bank = None;
    let mut check_bank = Some(None);
    let mut level = Level::Standard;
    let mut auto_update = AutoUpdate::Unknown;
    let mut confirmed = false;
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg {
            "--simulated" => simulated = true,
            "--out" if command.is_some() => out = Some(PathBuf::from(value()?)),
            "--bank" if mapping => bank = Some(bank_number(value()?)?),
            "--check-bank" if mapping => check_bank = Some(Some(bank_number(value()?)?)),
            "--no-check-bank" if mapping => check_bank = None,
            "--sweep" if mapping => level = Level::parse(value()?).ok_or("--sweep is quick, standard or full")?,
            "--auto-update" if mapping => {
                auto_update = match value()? {
                    "on" => AutoUpdate::On,
                    "off" => AutoUpdate::Off,
                    "unknown" => AutoUpdate::Unknown,
                    _ => return Err("--auto-update is on, off or unknown".into()),
                }
            }
            "--yes" if mapping => confirmed = true,
            "--leave" if restoring => leave = true,
            folder if restoring && run.is_none() && !folder.starts_with('-') => run = Some(PathBuf::from(folder)),
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let out = out.unwrap_or_else(|| default_root(simulated));
    Ok(match command {
        Some("survey") => Command::Survey { simulated, out },
        Some("restore") if leave && run.is_none() => return Err("--leave needs a run folder".into()),
        Some("restore") => Command::Restore { simulated, out, run, leave },
        Some(_) => {
            Command::Map { simulated, out, choices: MapArgs { bank, check_bank, level, auto_update }, confirmed }
        }
        None => Command::Window { simulated },
    })
}

/// The map as the command line asks for it, before the camera says how many banks it has.
struct MapArgs {
    /// None: the camera's last bank.
    bank: Option<u16>,
    /// None: no check bank. `Some(None)`: the bank's neighbour.
    check_bank: Option<Option<u16>>,
    level: Level,
    auto_update: AutoUpdate,
}

impl MapArgs {
    fn request(&self, banks: u16) -> Request {
        let bank = self.bank.unwrap_or(banks);
        // The check bank defaults to the bank's neighbour, below it where there is one.
        let neighbour = if bank > 1 { Some(bank - 1) } else { (banks > 1).then_some(2) };
        let check_bank = self.check_bank.and_then(|chosen| chosen.or(neighbour));
        Request { bank, check_bank, level: self.level, auto_update: self.auto_update, live_at_check: None }
    }
}

fn bank_number(text: &str) -> Result<u16, String> {
    text.trim_start_matches(['C', 'c']).parse().map_err(|_| format!("{text:?} isn't a bank number"))
}

/// Simulated runs stay out of the Documents folder, where they could be mistaken for a camera's.
fn default_root(simulated: bool) -> PathBuf {
    match simulated {
        true => std::env::temp_dir().join("settings-mapper-simulated-runs"),
        false => run_folder::default_root(),
    }
}

/// Runs go under `runs`; the private folder is the computer's, or for simulated runs one in the
/// system's temporary folder, so that a simulated camera's key and backups stay apart from a real one's.
fn storage(simulated: bool, runs: PathBuf) -> Storage {
    let private = match simulated {
        true => std::env::temp_dir().join("settings-mapper-simulated-private"),
        false => run_folder::default_private(),
    };
    Storage { runs, private }
}

fn connector(simulated: bool) -> Arc<dyn Connector + Sync> {
    match simulated {
        true => Arc::new(SimulatedConnector::new(Faults::default())),
        false => Arc::from(desktop_mapper::system_connector()),
    }
}

fn survey_in_terminal(connector: &(dyn Connector + Sync), storage: &Storage) -> ExitCode {
    let mut progress = |stage: Stage| match stage {
        Stage::Connecting => println!("connecting"),
        Stage::RenewingSession => println!("new session"),
        Stage::Downloading(number) => println!("download {number} of {}", survey::DOWNLOADS),
    };
    match survey::survey_camera(connector, storage, &mut progress) {
        Ok(finished) => {
            let report = &finished.report;
            let ranges = serde_json::to_string(&report.volatile.ranges).expect("spans serialize");
            println!("survey: {} fw {}", report.camera.model, report.camera.firmware);
            println!(
                "  file: {} bytes, magic {}",
                report.file.size,
                if report.file.magic_ok { "ok" } else { "MISSING" }
            );
            println!("  bytes that changed on their own across {} pairs: {ranges}", report.volatile.learned_from_pairs);
            println!("  written to {}", finished.folder.display());
            ExitCode::SUCCESS
        }
        Err(stopped) => {
            eprintln!("stopped: {}", stopped.error);
            if let Some(folder) = stopped.folder {
                eprintln!("  partial run in {}", folder.display());
            }
            ExitCode::FAILURE
        }
    }
}

fn map_in_terminal(
    connector: &(dyn Connector + Sync),
    storage: &Storage,
    choices: MapArgs,
    confirmed: bool,
) -> ExitCode {
    let waiting = restore::runs_to_restore(storage);
    if !waiting.is_empty() {
        eprintln!("An earlier map's banks may not be put back, and a new map would save them as they are now:");
        list_runs(&waiting);
        eprintln!("Put them back with `desktop-mapper restore RUN-FOLDER`, or keep them with --leave.");
        return ExitCode::FAILURE;
    }
    let camera = match map::check_camera(connector) {
        Ok(camera) => camera,
        Err(stop) => {
            eprintln!("map: {stop}");
            if let Some(advice) = stop.advice() {
                eprintln!("{advice}");
            }
            return ExitCode::FAILURE;
        }
    };
    println!("camera: {} fw {}, {} banks", camera.model, camera.firmware, camera.banks);
    let request = choices.request(camera.banks);
    let check = request.check_bank.map(|bank| format!(", and C{bank}'s name once,")).unwrap_or_default();
    println!(
        "This changes bank C{}'s settings{check} about {} times over USB, and puts each back before the next.",
        request.bank,
        plan::planned_writes(request.level, request.check_bank.is_some())
    );
    let floor = camera.iso_floor.map_or("four times the camera's base ISO".to_owned(), |iso| iso.to_string());
    println!(
        "Before you go on, set C{}'s ISO to {floor} or higher in the camera menu, so that the camera takes every \
         Dynamic Range value.",
        request.bank
    );
    if !confirmed && !confirm(request.bank) {
        eprintln!("not confirmed; nothing was written");
        return ExitCode::FAILURE;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let handler_stop = Arc::clone(&stop);
    let handler = ctrlc::set_handler(move || {
        eprintln!("\nstopping after the current step; the bank will be put back");
        handler_stop.store(true, Ordering::Relaxed);
    });
    if let Err(error) = handler {
        eprintln!("Ctrl-C won't stop the map cleanly: {error}");
    }
    let mut last_stage = None;
    let mut progress = |progress: Progress| {
        if last_stage.as_ref() != Some(&progress.stage) {
            // A closed stdout mustn't panic here: the map is mid-run and still has a bank to put back.
            let line =
                format!("{} ({} of {} writes)", app::stage_text(&progress.stage), progress.writes, progress.planned);
            let _ = writeln!(io::stdout(), "{line}");
            last_stage = Some(progress.stage);
        }
    };
    match map::map_camera(connector, storage, request, &stop, &mut progress) {
        Ok(finished) => {
            let summary = &finished.summary;
            println!("map: {} fw {}, C{}", summary.model, summary.firmware, summary.bank);
            println!("  {} downloads, {} writes, {} refused", summary.downloads, summary.writes, summary.refused);
            for (what, reason) in &summary.skipped {
                println!("  skipped {what}: {reason}");
            }
            for axis in &summary.toning {
                println!("  {}", app::toning_text(axis));
                println!("    {}", axis.finding_text());
            }
            if let Some(held_back) = summary.live_held_back {
                println!("  the camera's own film simulation setting wasn't written: {}", held_back.reason());
            }
            println!("  banks put back and checked");
            println!("  written to {}", finished.folder.display());
            ExitCode::SUCCESS
        }
        Err(stopped) => {
            eprintln!(
                "the map didn't finish: it stopped after {} of about {} changes",
                stopped.writes, stopped.planned
            );
            eprintln!("  {}", stopped.stop);
            eprintln!("  {}", app::bank_state_text(&stopped.banks));
            if let Some(advice) = stopped.advice() {
                eprintln!("  {advice}");
            }
            if let Some(folder) = stopped.folder {
                eprintln!("  partial run in {}", folder.display());
            }
            ExitCode::FAILURE
        }
    }
}

fn confirm(bank: u16) -> bool {
    print!("Type the bank number ({bank}) to continue: ");
    let _ = io::stdout().flush();
    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer).is_ok() && answer.trim() == bank.to_string()
}

fn restore_in_terminal(
    connector: &(dyn Connector + Sync),
    storage: &Storage,
    run: Option<&Path>,
    leave: bool,
) -> ExitCode {
    let Some(folder) = run else {
        let waiting = restore::runs_to_restore(storage);
        if waiting.is_empty() {
            println!("No map under {} left its banks unchecked.", storage.runs.display());
        } else {
            list_runs(&waiting);
        }
        return ExitCode::SUCCESS;
    };
    let run = match RunToRestore::read(folder, &storage.private) {
        Ok(run) => run,
        Err(stop) => {
            eprintln!("{stop}");
            return ExitCode::FAILURE;
        }
    };
    if leave {
        return match restore::leave_as_they_are(&run) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("couldn't record that: {error}");
                ExitCode::FAILURE
            }
        };
    }
    match restore::restore(connector, &run, &storage.private) {
        Ok(restored) => {
            for bank in &restored.banks {
                println!("{}", app::restored_text(bank));
            }
            if let Some(live) = restored.live {
                println!("{}", app::live_restored_text(live));
            }
            if restored.all_back() {
                ExitCode::SUCCESS
            } else {
                eprintln!(
                    "Not everything went back. The run stays listed: run the restore again, or keep the camera as it is with --leave."
                );
                ExitCode::FAILURE
            }
        }
        Err(stop) => {
            eprintln!("{stop}");
            if let Some(advice) = stop.advice() {
                eprintln!("  {advice}");
            }
            ExitCode::FAILURE
        }
    }
}

fn list_runs(runs: &[RunToRestore]) {
    for run in runs {
        let banks: Vec<String> = run.banks().iter().map(|bank| format!("C{bank}")).collect();
        eprintln!("  {} ({})", run.folder.display(), banks.join(", "));
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::AtomicBool;

    use desktop_mapper::fake::{Faults, SimulatedConnector};
    use desktop_mapper::map::{AutoUpdate, Request};
    use desktop_mapper::plan::Level;
    use desktop_mapper::ptp::Operation;

    use super::*;

    const FILM_SIMULATION: u16 = 0xD192;
    const REQUEST: Request =
        Request { bank: 7, check_bank: None, level: Level::Quick, auto_update: AutoUpdate::Off, live_at_check: None };

    fn mapped(camera: &SimulatedConnector, storage: &Storage) -> Option<PathBuf> {
        match map::map_camera(camera, storage, REQUEST, &AtomicBool::new(false), &mut |_| {}) {
            Ok(finished) => Some(finished.folder),
            Err(stopped) => stopped.folder,
        }
    }

    #[test]
    fn restore_fails_until_everything_reads_back() {
        let root = std::env::temp_dir().join(format!("desktop-mapper-cli-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let probe = SimulatedConnector::new(Faults::default());
        mapped(&probe, &Storage { runs: root.join("probe"), private: root.join("probe-private") });
        let is_write = |request: &desktop_mapper::ptp::Request| {
            request.operation == Operation::SetDevicePropValue && request.params == [u32::from(FILM_SIMULATION)]
        };
        let write = probe.record.lock().unwrap().requests.iter().position(is_write).unwrap();

        let storage = Storage { runs: root.join("runs"), private: root.join("private") };
        let camera = SimulatedConnector::new(Faults { disconnect_at: Some(write + 1), ..Faults::default() });
        let folder = mapped(&camera, &storage).unwrap();
        let again = |faults| SimulatedConnector { faults, record: Arc::clone(&camera.record) };
        let refusing = again(Faults { refuse_writes_after: Some((FILM_SIMULATION, 0)), ..Faults::default() });
        let exit =
            |camera: &SimulatedConnector| format!("{:?}", restore_in_terminal(camera, &storage, Some(&folder), false));
        assert_eq!(exit(&refusing), format!("{:?}", ExitCode::FAILURE));
        assert_eq!(exit(&again(Faults::default())), format!("{:?}", ExitCode::SUCCESS));
        let _ = fs::remove_dir_all(&root);
    }
}
