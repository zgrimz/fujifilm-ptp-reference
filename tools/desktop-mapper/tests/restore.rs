mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use common::{Scratch, files_with_a_time_of_day, identifying_files, is_date, read_json};

use desktop_mapper::fake::{Faults, SimulatedConnector};
use desktop_mapper::map::{self, AutoUpdate, BankState, Request};
use desktop_mapper::plan::Level;
use desktop_mapper::ptp::Operation;
use desktop_mapper::restore::{self, RestoreStop, RunToRestore, Unconfirmed};
use desktop_mapper::serial_hash::SerialHash;

const REQUEST: Request =
    Request { bank: 7, check_bank: Some(6), level: Level::Quick, auto_update: AutoUpdate::Off, live_at_check: None };

/// Maps until the camera stops answering at the first write of `property` after `skip` of them,
/// and returns the run folder and the camera as the map left it.
fn interrupted_map(scratch: &Scratch, property: u32, skip: usize) -> (PathBuf, SimulatedConnector) {
    let probe = SimulatedConnector::new(Faults::default());
    map::map_camera(&probe, &Scratch::new().storage(), REQUEST, &AtomicBool::new(false), &mut |_| {})
        .unwrap_or_else(|_| panic!());
    let requests = probe.record.lock().unwrap().requests.clone();
    let write = requests
        .iter()
        .enumerate()
        .filter(|(_, request)| request.operation == Operation::SetDevicePropValue && request.params == [property])
        .nth(skip)
        .map(|(index, _)| index)
        .unwrap();
    // The camera takes the write and then drops off the bus before it answers.
    let faults = Faults { disconnect_at: Some(write + 1), ..Faults::default() };
    let connector = SimulatedConnector::new(faults);
    let stopped = match map::map_camera(&connector, &scratch.storage(), REQUEST, &AtomicBool::new(false), &mut |_| {}) {
        Ok(_) => panic!("map finished"),
        Err(stopped) => stopped,
    };
    assert!(matches!(stopped.banks, BankState::Unknown(_)));
    (stopped.folder.unwrap(), connector)
}

/// The same camera, plugged in again.
fn reconnected(camera: &SimulatedConnector) -> SimulatedConnector {
    SimulatedConnector { faults: Faults::default(), record: Arc::clone(&camera.record) }
}

/// The same camera, plugged in again and misbehaving.
fn reconnected_with(camera: &SimulatedConnector, faults: Faults) -> SimulatedConnector {
    SimulatedConnector { faults, record: Arc::clone(&camera.record) }
}

/// The one run a newly started app would offer to restore.
fn waiting(scratch: &Scratch) -> RunToRestore {
    let mut runs = restore::runs_to_restore(&scratch.storage());
    assert_eq!(runs.len(), 1);
    runs.remove(0)
}

fn decision(folder: &Path) -> serde_json::Value {
    read_json(&folder.join("restore.json"))["decision"].clone()
}

fn camera_as_before(camera: &SimulatedConnector) -> bool {
    let record = camera.record.lock().unwrap();
    let banks = record.body.banks.iter().all(|(bank, held)| held.same_settings(&record.initial.banks[bank]));
    banks && record.body.selector == record.initial.selector
}

#[test]
fn puts_a_bank_back_after_the_camera_stopped_answering() {
    let scratch = Scratch::new();
    let (folder, camera) = interrupted_map(&scratch, 0xD192, 2);
    assert!(!camera_as_before(&camera));
    let runs = restore::runs_to_restore(&scratch.storage());
    assert_eq!(runs.len(), 1);
    assert_eq!((runs[0].banks(), runs[0].selector_before), (vec![7, 6], Some(3)));
    let restored =
        restore::restore(&reconnected(&camera), &runs[0], &scratch.private()).unwrap_or_else(|stop| panic!("{stop}"));
    assert!(restored.all_back());
    assert!(restored.banks.iter().all(|bank| bank.exact()));
    assert!(camera_as_before(&camera));
    assert_eq!(read_json(&folder.join("restore.json"))["decision"], "restored");
    assert!(restore::runs_to_restore(&scratch.storage()).is_empty());
}

#[test]
fn says_when_each_restore_was_tried_by_its_date_alone() {
    let scratch = Scratch::new();
    let (folder, camera) = interrupted_map(&scratch, FILM_SIMULATION.into(), 0);
    // The camera refuses a setting on the first try, which leaves the bank changed.
    let refusing = Faults { refuse_writes_after: Some((FILM_SIMULATION, 0)), ..Faults::default() };
    let _ = restore::restore(&reconnected_with(&camera, refusing), &waiting(&scratch), &scratch.private());
    restore::restore(&reconnected(&camera), &waiting(&scratch), &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    let record = read_json(&folder.join("restore.json"));
    assert!(is_date(&record["when"]), "{record:#}");
    let earlier = record["earlier_attempts"].as_array().unwrap();
    assert!(!earlier.is_empty() && earlier.iter().all(|attempt| is_date(&attempt["when"])), "{record:#}");
    assert_eq!(files_with_a_time_of_day(&folder), Vec::<PathBuf>::new());
}

#[test]
fn puts_back_dependent_settings_in_an_order_the_camera_takes() {
    let scratch = Scratch::new();
    // Color's sweep sets the film simulation first; stop partway through it.
    let (_, camera) = interrupted_map(&scratch, 0xD19F, 1);
    let run = &restore::runs_to_restore(&scratch.storage())[0];
    let restored =
        restore::restore(&reconnected(&camera), run, &scratch.private()).unwrap_or_else(|stop| panic!("{stop}"));
    assert!(restored.all_back(), "{restored:?}");
    assert!(camera_as_before(&camera));
}

/// Restores `run` and returns why it stopped, checking that nothing was written to the camera.
fn refused(scratch: &Scratch, folder: &Path, camera: &SimulatedConnector, run: &RunToRestore) -> RestoreStop {
    let writes_before = camera.record.lock().unwrap().writes().len();
    let stop = restore::restore(&reconnected(camera), run, &scratch.private()).unwrap_err();
    assert_eq!(camera.record.lock().unwrap().writes().len(), writes_before);
    assert!(!folder.join("restore.json").exists());
    stop
}

#[test]
fn writes_nothing_to_another_camera() {
    let scratch = Scratch::new();
    let (folder, camera) = interrupted_map(&scratch, 0xD192, 2);
    let mut run = RunToRestore::read(&folder, &scratch.private()).unwrap();
    assert!(run.serial_hash.is_some());
    let mut meta = serde_json::Map::new();
    meta.insert("serial_hash".into(), "0000000000000000".into());
    meta.insert("serial_hash_scheme".into(), "hmac-sha256".into());
    run.serial_hash = SerialHash::recorded_in(&meta);
    assert!(matches!(refused(&scratch, &folder, &camera, &run), RestoreStop::NotTheSameCamera));
}

#[test]
fn writes_nothing_when_the_run_recorded_no_serial_hash() {
    let scratch = Scratch::new();
    let (folder, camera) = interrupted_map(&scratch, 0xD192, 2);
    let mut run = RunToRestore::read(&folder, &scratch.private()).unwrap();
    run.serial_hash = None;
    let stop = refused(&scratch, &folder, &camera, &run);
    assert!(matches!(stop, RestoreStop::CameraUnconfirmed(Unconfirmed::RunHasNoHash)));
    assert!(stop.to_string().contains("didn't record which camera"));
}

#[test]
fn writes_nothing_when_this_computer_lost_its_key() {
    let scratch = Scratch::new();
    let (folder, camera) = interrupted_map(&scratch, 0xD192, 2);
    let run = RunToRestore::read(&folder, &scratch.private()).unwrap();
    fs::remove_file(scratch.private().join("serial-hash.key")).unwrap();
    let stop = refused(&scratch, &folder, &camera, &run);
    assert!(matches!(stop, RestoreStop::CameraUnconfirmed(Unconfirmed::NoKey)));
}

#[test]
fn writes_nothing_to_a_camera_that_reports_no_serial() {
    let scratch = Scratch::new();
    let (folder, camera) = interrupted_map(&scratch, 0xD192, 2);
    let run = RunToRestore::read(&folder, &scratch.private()).unwrap();
    let silent = SimulatedConnector {
        faults: Faults { no_serial: true, ..Faults::default() },
        record: Arc::clone(&camera.record),
    };
    let writes_before = camera.record.lock().unwrap().writes().len();
    let stop = restore::restore(&silent, &run, &scratch.private()).unwrap_err();
    assert!(matches!(stop, RestoreStop::CameraUnconfirmed(Unconfirmed::NoSerial)));
    assert_eq!(camera.record.lock().unwrap().writes().len(), writes_before);
}

#[test]
fn lists_no_run_whose_banks_were_checked() {
    let scratch = Scratch::new();
    let finished = map::map_camera(
        &SimulatedConnector::new(Faults::default()),
        &scratch.storage(),
        REQUEST,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    let folder = finished.unwrap_or_else(|_| panic!()).folder;
    assert_eq!(read_json(&folder.join("steps.json"))["meta"]["banks"], "put back");
    assert!(restore::runs_to_restore(&scratch.storage()).is_empty());
}

#[test]
fn stops_listing_a_run_left_as_it_is() {
    let scratch = Scratch::new();
    interrupted_map(&scratch, 0xD192, 2);
    let run = &restore::runs_to_restore(&scratch.storage())[0];
    restore::leave_as_they_are(run).unwrap();
    assert!(restore::runs_to_restore(&scratch.storage()).is_empty());
}

#[test]
fn restores_only_from_this_computer_s_backups() {
    let scratch = Scratch::new();
    let (folder, _) = interrupted_map(&scratch, 0xD192, 2);
    assert!(!folder.join("backups").exists());
    assert_eq!(restore::runs_to_restore(&scratch.storage()).len(), 1);
    let elsewhere = Scratch::new();
    let other_computer = desktop_mapper::run_folder::Storage { runs: scratch.0.clone(), private: elsewhere.private() };
    assert!(restore::runs_to_restore(&other_computer).is_empty());
    assert!(matches!(RunToRestore::read(&folder, &elsewhere.private()), Err(RestoreStop::RunUnreadable(_))));
}

#[test]
fn leaves_nothing_that_identifies_the_camera_in_the_run_folder() {
    let scratch = Scratch::new();
    let (folder, camera) = interrupted_map(&scratch, 0xD192, 2);
    let run = RunToRestore::read(&folder, &scratch.private()).unwrap();
    restore::restore(&reconnected(&camera), &run, &scratch.private()).unwrap_or_else(|stop| panic!("{stop}"));
    assert_eq!(identifying_files(&folder), []);
}

const FILM_SIMULATION: u16 = 0xD192;
const NAME: u16 = 0xD18D;

#[test]
fn keeps_offering_a_restore_that_left_a_bank_changed() {
    let scratch = Scratch::new();
    let (folder, camera) = interrupted_map(&scratch, FILM_SIMULATION.into(), 0);
    let refusing = Faults { refuse_writes_after: Some((FILM_SIMULATION, 0)), ..Faults::default() };
    let restored = restore::restore(&reconnected_with(&camera, refusing), &waiting(&scratch), &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    assert!(!restored.all_back());
    // The check bank, which the map hadn't reached, reads as before.
    assert_eq!(decision(&folder), "partly restored");

    // The app is started again, and the camera takes the simulation this time.
    let restored = restore::restore(&reconnected(&camera), &waiting(&scratch), &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    assert!(restored.all_back());
    assert!(camera_as_before(&camera));
    assert!(restore::runs_to_restore(&scratch.storage()).is_empty());
    let record = read_json(&folder.join("restore.json"));
    assert_eq!(record["decision"], "restored");
    let earlier = record["earlier_attempts"].as_array().unwrap();
    assert_eq!(earlier.len(), 1);
    assert_eq!(
        (&earlier[0]["decision"], &earlier[0]["banks"][0]["different"][0]),
        (&"partly restored".into(), &"0xD192".into())
    );
}

/// A map stopped at its write of the check bank's name, and the map's own bank changed since.
fn both_banks_changed(scratch: &Scratch) -> (PathBuf, SimulatedConnector) {
    let probe = SimulatedConnector::new(Faults::default());
    map::map_camera(&probe, &Scratch::new().storage(), REQUEST, &AtomicBool::new(false), &mut |_| {})
        .unwrap_or_else(|_| panic!());
    let names = probe.record.lock().unwrap().writes().iter().filter(|(code, _)| *code == NAME).count();
    // The last name written is the check bank's own, going back.
    let (folder, camera) = interrupted_map(scratch, NAME.into(), names - 2);
    {
        let mut record = camera.record.lock().unwrap();
        assert_ne!(record.body.banks[&6].name, record.initial.banks[&6].name);
        record.body.banks.get_mut(&7).unwrap().properties.insert(0xD1A0, 3);
    }
    (folder, camera)
}

#[test]
fn keeps_offering_a_restore_that_put_back_one_bank_of_two() {
    let scratch = Scratch::new();
    let (folder, camera) = both_banks_changed(&scratch);
    let refusing = Faults { refuse_writes_after: Some((NAME, 0)), ..Faults::default() };
    let restored = restore::restore(&reconnected_with(&camera, refusing), &waiting(&scratch), &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    let different: Vec<(u16, &[u16])> = restored.banks.iter().map(|bank| (bank.bank, &bank.different[..])).collect();
    assert_eq!(different, [(7, &[][..]), (6, &[NAME][..])]);
    assert_eq!(decision(&folder), "partly restored");
    restore::restore(&reconnected(&camera), &waiting(&scratch), &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    assert!(camera_as_before(&camera));
    assert!(restore::runs_to_restore(&scratch.storage()).is_empty());
}

#[test]
fn keeps_offering_a_restore_that_put_no_bank_back() {
    let scratch = Scratch::new();
    let (folder, camera) = both_banks_changed(&scratch);
    {
        let mut record = camera.record.lock().unwrap();
        record.body.banks.get_mut(&7).unwrap().name = "CHANGED SINCE".into();
        record.body.live_simulation = 5;
    }
    let refusing = Faults { refuse_writes_after: Some((NAME, 0)), live_write_ignored: true, ..Faults::default() };
    let restored = restore::restore(&reconnected_with(&camera, refusing), &waiting(&scratch), &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    assert!(restored.banks.iter().all(|bank| bank.different.contains(&NAME)));
    assert_eq!(decision(&folder), "not restored");
    assert_eq!(waiting(&scratch).folder, folder);
}

#[test]
fn keeps_offering_a_restore_the_camera_dropped_out_of() {
    let scratch = Scratch::new();
    let (folder, camera) = interrupted_map(&scratch, FILM_SIMULATION.into(), 2);
    let sent = camera.record.lock().unwrap().requests.len();
    let dropping = Faults { disconnect_at: Some(sent + 40), ..Faults::default() };
    let stop = restore::restore(&reconnected_with(&camera, dropping), &waiting(&scratch), &scratch.private());
    assert!(matches!(stop, Err(RestoreStop::Camera(_))));
    assert_eq!(decision(&folder), "interrupted");
    restore::restore(&reconnected(&camera), &waiting(&scratch), &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    assert!(camera_as_before(&camera));
    assert!(restore::runs_to_restore(&scratch.storage()).is_empty());
}

#[test]
fn stops_offering_a_failed_restore_once_it_is_left_as_it_is() {
    let scratch = Scratch::new();
    let (folder, camera) = interrupted_map(&scratch, FILM_SIMULATION.into(), 0);
    let refusing = Faults { refuse_writes_after: Some((FILM_SIMULATION, 0)), ..Faults::default() };
    restore::restore(&reconnected_with(&camera, refusing), &waiting(&scratch), &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    restore::leave_as_they_are(&waiting(&scratch)).unwrap();
    assert!(restore::runs_to_restore(&scratch.storage()).is_empty());
    let record = read_json(&folder.join("restore.json"));
    assert_eq!(
        (&record["decision"], &record["earlier_attempts"][0]["decision"]),
        (&"left as they are".into(), &"partly restored".into())
    );
}

#[test]
fn offers_again_a_restore_an_earlier_version_recorded_as_done_with_a_bank_changed() {
    let scratch = Scratch::new();
    let (folder, _) = interrupted_map(&scratch, FILM_SIMULATION.into(), 2);
    let record = |different: &[&str], live: Option<bool>| {
        serde_json::json!({
            "decision": "restored", "selector": 3, "live_film_simulation_put_back": live,
            "banks": [{"bank": 7, "different": different, "semantic_only": []}],
        })
    };
    let listed = |record: serde_json::Value| {
        fs::write(folder.join("restore.json"), record.to_string()).unwrap();
        restore::runs_to_restore(&scratch.storage()).len()
    };
    assert_eq!(listed(record(&["0xD192"], None)), 1);
    assert_eq!(listed(record(&[], Some(false))), 1);
    assert_eq!(listed(record(&[], Some(true))), 0);
    assert_eq!(listed(record(&[], None)), 0);
}
