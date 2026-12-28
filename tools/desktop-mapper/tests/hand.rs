mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use common::{Scratch, identifying_files, read_json};

use desktop_mapper::fake::{Faults, SimulatedConnector};
use desktop_mapper::hand::{HandRun, HandStop, NothingSet, Original, PutBack, Recorded, StartingIso, ValueStatus};
use desktop_mapper::map::{self, AutoUpdate, Request};
use desktop_mapper::plan::Level;
use serde_json::{Map, Value, json};

const REQUEST: Request =
    Request { bank: 7, check_bank: Some(6), level: Level::Quick, auto_update: AutoUpdate::Off, live_at_check: None };

fn mapped(scratch: &Scratch) -> (PathBuf, SimulatedConnector) {
    let camera = SimulatedConnector::new(Faults::default());
    let finished = map::map_camera(&camera, &scratch.storage(), REQUEST, &AtomicBool::new(false), &mut |_| {});
    (finished.unwrap_or_else(|_| panic!("map stopped")).folder, camera)
}

/// The operator unplugs the camera, sets `label`, saves it into C7 or not, and plugs it back in.
fn set(camera: &SimulatedConnector, label: &str, saved: bool) {
    camera.unplug();
    camera.set_iso_by_hand(label, 7, saved);
    camera.plug_in();
}

#[test]
fn records_each_value_saved_and_checks_the_bank_was_put_back() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    assert_eq!(run.next_value(), Some("L 64"));
    assert_eq!(run.record_nothing_changed(&camera).unwrap(), NothingSet::Recorded);
    for label in ["L 64", "L 80", "500", "AUTO1"] {
        set(&camera, label, true);
        assert_eq!(run.record(&camera, label).unwrap(), Recorded::Changed, "{label}");
    }
    run.record_not_offered("L 125").unwrap();
    assert_eq!(run.original(), Original::Matches(vec!["500".into()]));
    set(&camera, "500", true);
    assert_eq!(run.check_put_back(&camera).unwrap(), PutBack::Matches);

    let steps = read_json(&folder.join("steps.json"));
    let kinds: Vec<&str> = steps["steps"].as_array().unwrap().iter().filter_map(|step| step["kind"].as_str()).collect();
    assert_eq!(kinds.iter().filter(|&&kind| kind == "by_hand").count(), 4);
    assert!(kinds.contains(&"unchanged") && kinds.contains(&"not_offered") && kinds.contains(&"put_back"));
    assert_eq!(steps["meta"]["by_hand"]["iso"]["put_back"], "matches");
    let resumed = HandRun::open(&folder, &scratch.private()).unwrap();
    assert_eq!((resumed.recorded(), resumed.next_value()), (4, Some("L 100")));
}

#[test]
fn holds_back_a_value_that_was_set_but_not_saved() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    run.record_nothing_changed(&camera).unwrap();
    set(&camera, "L 64", false);
    let Recorded::Unchanged { stored_like, .. } = run.record(&camera, "L 64").unwrap() else {
        panic!("an unsaved value was recorded")
    };
    assert_eq!(stored_like, None);
    set(&camera, "L 64", true);
    assert_eq!(run.record(&camera, "L 64").unwrap(), Recorded::Changed);
    assert_eq!(run.recorded(), 1);
}

#[test]
fn names_the_earlier_value_a_download_is_stored_like() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    run.record_nothing_changed(&camera).unwrap();
    set(&camera, "L 64", true);
    run.record(&camera, "L 64").unwrap();
    set(&camera, "L 80", true);
    run.record(&camera, "L 80").unwrap();
    set(&camera, "L 64", true); // the operator set L 64 again where L 100 was asked for
    let recorded = run.record(&camera, "L 100").unwrap();
    let Recorded::Unchanged { pending, stored_like } = recorded else { panic!("recorded") };
    assert_eq!(stored_like.as_deref(), Some("L 64"));
    run.keep(pending).unwrap();
    assert_eq!(run.recorded(), 3);
}

#[test]
fn holds_back_a_reconnect_that_changed_the_bank() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    set(&camera, "200", true);
    assert!(matches!(run.record_nothing_changed(&camera).unwrap(), NothingSet::BankChanged(_)));
    assert!(!run.has_control());
}

/// Rewrites the run's `steps.json` meta with `change`.
fn change_meta(folder: &Path, change: impl FnOnce(&mut Map<String, Value>)) {
    let path = folder.join("steps.json");
    let mut steps = read_json(&path);
    change(steps["meta"].as_object_mut().unwrap());
    fs::write(path, serde_json::to_string_pretty(&steps).unwrap()).unwrap();
}

#[test]
fn refuses_a_camera_whose_serial_hash_differs() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    change_meta(&folder, |meta| {
        meta.insert("serial_hash".into(), "0000000000000000".into());
    });
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    assert!(matches!(run.record_nothing_changed(&camera), Err(HandStop::DifferentCamera)));
    assert!(!run.has_control());
}

#[test]
fn goes_on_by_model_and_firmware_when_there_is_no_hash_to_compare() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    fs::remove_file(scratch.private().join("serial-hash.key")).unwrap();
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    assert_eq!(run.record_nothing_changed(&camera).unwrap(), NothingSet::Recorded);
    let transcript = read_json(&folder.join("transcript-by-hand.json"));
    assert!(transcript["connections"][0].get("serial_hash").is_none());
}

#[test]
fn records_the_connected_camera_s_serial_hash_with_each_connection() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    run.record_nothing_changed(&camera).unwrap();
    let meta = read_json(&folder.join("steps.json"))["meta"].clone();
    let connection = read_json(&folder.join("transcript-by-hand.json"))["connections"][0].clone();
    assert_eq!(
        (&connection["serial_hash"], &connection["serial_hash_scheme"]),
        (&meta["serial_hash"], &json!("hmac-sha256"))
    );
}

#[test]
fn waits_for_an_unplugged_camera_without_recording_anything() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    camera.unplug();
    assert!(matches!(run.record_nothing_changed(&camera), Err(HandStop::Camera(_))));
    assert!(!run.has_control());
}

#[test]
fn continues_only_a_map_that_finished() {
    let scratch = Scratch::new();
    let camera = SimulatedConnector::new(Faults { disconnect_at: Some(200), ..Faults::default() });
    let result = map::map_camera(&camera, &scratch.storage(), REQUEST, &AtomicBool::new(false), &mut |_| {});
    let folder = result.err().and_then(|stopped| stopped.folder).unwrap();
    assert!(matches!(HandRun::open(&folder, &scratch.private()), Err(HandStop::MapNotCompleted)));
}

#[test]
fn asks_the_starting_iso_last_and_remembers_it() {
    let scratch = Scratch::new();
    let (folder, _camera) = mapped(&scratch);
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    assert_eq!(run.starting(), None);
    run.set_starting(StartingIso::Known("500")).unwrap();
    let order = run.values_in_order();
    assert_eq!((order.len(), order.first().copied(), order.last().copied()), (30, Some("L 64"), Some("500")));
    let resumed = HandRun::open(&folder, &scratch.private()).unwrap();
    assert_eq!(resumed.starting(), Some(StartingIso::Known("500")));
    run.set_starting(StartingIso::NotSure).unwrap();
    assert_eq!(run.values_in_order().last().copied(), Some("AUTO3"));
}

#[test]
fn withdraws_a_value_so_it_is_asked_again_and_redone_as_a_change() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    assert_eq!(run.record_nothing_changed(&camera).unwrap(), NothingSet::Recorded);
    set(&camera, "L 64", true);
    assert_eq!(run.record(&camera, "L 64").unwrap(), Recorded::Changed);
    run.record_not_offered("L 80").unwrap();
    assert_eq!(run.last_done().as_deref(), Some("L 80"));
    assert!(run.withdraw("L 80").unwrap());
    assert_eq!((run.next_value(), run.status("L 80")), (Some("L 80"), ValueStatus::ToDo));
    assert!(run.withdraw("L 64").unwrap());
    assert!(!run.withdraw("L 64").unwrap());
    assert_eq!((run.next_value(), run.recorded(), run.last_done()), (Some("L 64"), 0, None));

    set(&camera, "L 64", true);
    assert_eq!(run.record(&camera, "L 64").unwrap(), Recorded::Changed);
    assert_eq!(run.status("L 64"), ValueStatus::Recorded);
    let steps = read_json(&folder.join("steps.json"));
    let withdrawn: Vec<&str> = steps["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|step| step["kind"] == "withdrawn")
        .filter_map(|step| step["withdrawn_kind"].as_str())
        .collect();
    assert_eq!(withdrawn, ["by_hand", "not_offered"]);
}

#[test]
fn says_which_value_the_bank_reads_as_when_it_was_not_put_back() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    run.record_nothing_changed(&camera).unwrap();
    for label in ["L 64", "L 80"] {
        set(&camera, label, true);
        assert_eq!(run.record(&camera, label).unwrap(), Recorded::Changed);
    }
    set(&camera, "L 64", true);
    assert_eq!(run.check_put_back(&camera).unwrap(), PutBack::Differs);
    assert_eq!(run.reads_as_now().as_deref(), Some("L 64"));
}

#[test]
fn writes_its_downloads_without_what_identifies_the_camera() {
    let scratch = Scratch::new();
    let (folder, camera) = mapped(&scratch);
    let mut run = HandRun::open(&folder, &scratch.private()).unwrap();
    let files_before = read_json(&folder.join("steps.json"))["files"].as_array().unwrap().len();
    run.record_nothing_changed(&camera).unwrap();
    assert!(folder.join("raw").join(format!("{files_before:04}.bin")).exists());
    assert_eq!(identifying_files(&folder.join("raw")), []);
}

#[test]
fn needs_this_computer_s_copy_of_the_first_download() {
    let scratch = Scratch::new();
    let (folder, _) = mapped(&scratch);
    fs::remove_dir_all(scratch.private().join("runs")).unwrap();
    assert!(matches!(HandRun::open(&folder, &scratch.private()), Err(HandStop::RunUnreadable(_))));
}
