mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use common::{Scratch, read_json};

use desktop_mapper::fake::{Body, Faults, SimulatedConnector, StrayChange};
use desktop_mapper::live::{LiveState, Pending};
use desktop_mapper::map::{self, AutoUpdate, BankState, Finished, MapStop, Request, Stage, Stopped};
use desktop_mapper::plan::Level;
use desktop_mapper::ptp::Operation;
use desktop_mapper::restore::{self, LiveRestored, RestoreStop};
use serde_json::{Value, json};

const LIVE: u16 = 0xD001;
/// Monochromatic Color's two axes, warm–cool and magenta–green.
const TONING: &[u16] = &[0xD193, 0xD194];
const SELECTOR: u16 = 0xD18C;
const ACROS: u16 = 12;
/// The simulated camera's live film simulation before a map, beside C7's own Classic Chrome.
const BEFORE: u16 = 2;
const REQUEST: Request =
    Request { bank: 7, check_bank: Some(6), level: Level::Quick, auto_update: AutoUpdate::Off, live_at_check: None };
const PENDING: &str = "live-film-simulation.json";

fn map_with(faults: Faults, request: Request, scratch: &Scratch) -> (Result<Finished, Stopped>, SimulatedConnector) {
    let connector = SimulatedConnector::new(faults);
    let result = map::map_camera(&connector, &scratch.storage(), request, &AtomicBool::new(false), &mut |_| {});
    (result, connector)
}

fn finished(result: Result<Finished, Stopped>) -> PathBuf {
    result.unwrap_or_else(|stopped| panic!("map stopped: {}", stopped.stop)).folder
}

fn stopped(result: Result<Finished, Stopped>) -> Stopped {
    result.err().expect("the map stops")
}

fn steps(folder: &Path, kind: &str) -> Vec<Value> {
    let steps = read_json(&folder.join("steps.json"));
    steps["steps"].as_array().unwrap().iter().filter(|step| step["kind"] == kind).cloned().collect()
}

fn live_meta(folder: &Path) -> Value {
    read_json(&folder.join("steps.json"))["meta"]["live_film_simulation"].clone()
}

/// Every value written to the live film simulation, in order.
fn live_writes(camera: &SimulatedConnector) -> Vec<u16> {
    let record = camera.record.lock().unwrap();
    record
        .writes()
        .into_iter()
        .filter(|(code, _)| *code == LIVE)
        .map(|(_, bytes)| u16::from_le_bytes([bytes[0], bytes[1]]))
        .collect()
}

fn live_simulation(camera: &SimulatedConnector) -> u16 {
    camera.record.lock().unwrap().body.live_simulation
}

fn banks_as_before(camera: &SimulatedConnector) -> bool {
    let record = camera.record.lock().unwrap();
    record.body.banks.iter().all(|(bank, held)| held.same_settings(&record.initial.banks[bank]))
}

/// The answers to every toning write the map made.
fn toning_answers(folder: &Path) -> Vec<Value> {
    steps(folder, "write")
        .into_iter()
        .filter(|step| ["mono_wc", "mono_mg"].contains(&step["key"].as_str().unwrap()))
        .map(|step| step["rc"].clone())
        .collect()
}

fn pending(scratch: &Scratch, folder: &Path) -> bool {
    scratch.storage().private_run(folder).join(PENDING).exists()
}

/// A camera that takes toning only with ACROS as its live film simulation.
fn needs_live() -> Faults {
    Faults { toning_needs_live: TONING, ..Faults::default() }
}

#[test]
fn sets_acros_for_each_axis_s_second_test_and_puts_the_simulation_back() {
    let scratch = Scratch::new();
    let (result, camera) = map_with(needs_live(), REQUEST, &scratch);
    let folder = finished(result);
    // Written for each axis's second test and put back before the next axis's first.
    assert_eq!(live_writes(&camera), [ACROS, BEFORE, ACROS, BEFORE]);
    assert_eq!(live_simulation(&camera), BEFORE);
    assert!(banks_as_before(&camera));
    assert_eq!(toning_answers(&folder), vec![json!("0x2001"); 6]);
    assert_eq!(
        live_meta(&folder),
        json!({
            "property": "0xD001", "at_check": null, "before": 2, "before_rc": "0x2001",
            "after_counting_banks": 2, "state": "put back", "not_written_because": null,
        })
    );
    let live = steps(&folder, "live");
    let first = live.iter().find(|step| step["wanted"] == ACROS).unwrap();
    assert_eq!(
        (&first["at"], &first["key"], &first["read"], &first["write_rc"], &first["read_after"]),
        (&json!("before the reference download"), &json!("mono_wc"), &json!(2), &json!("0x2001"), &json!(12))
    );
    assert_eq!((&first["test"], &first["outcome"]), (&json!("C"), &json!("matched")));
    let held: Vec<&Value> = live.iter().filter(|step| step["outcome"] == "already held").collect();
    assert_eq!(held.len(), 6, "after each axis's reference download and its probe's two downloads");
    let last = live.last().unwrap();
    assert_eq!((&last["at"], &last["wanted"], &last["outcome"]), (&json!("put back"), &json!(2), &json!("matched")));
    assert!(!pending(&scratch, &folder));
    assert!(restore::runs_to_restore(&scratch.storage()).is_empty());
}

#[test]
fn leaves_the_simulation_alone_unless_auto_update_is_reported_off() {
    for auto_update in [AutoUpdate::On, AutoUpdate::Unknown] {
        let scratch = Scratch::new();
        let (result, camera) = map_with(needs_live(), Request { auto_update, ..REQUEST }, &scratch);
        let folder = finished(result);
        assert!(live_writes(&camera).is_empty());
        // The camera refused each axis's probe, so the map wrote no more toning values.
        assert_eq!(toning_answers(&folder), Vec::<Value>::new());
        assert!(steps(&folder, "live").iter().all(|step| step["outcome"] == "read only"));
        let meta = live_meta(&folder);
        assert_eq!(
            (&meta["state"], &meta["not_written_because"]),
            (&json!("untouched"), &json!("AUTO UPDATE CUSTOM SETTING isn't reported off"))
        );
    }
}

fn live_acros(body: &mut Body) {
    body.live_simulation = ACROS;
}

#[test]
fn sends_nothing_when_the_live_simulation_is_already_acros() {
    let scratch = Scratch::new();
    let faults = Faults { prepare: Some(live_acros), ..needs_live() };
    let (result, camera) = map_with(faults, REQUEST, &scratch);
    let folder = finished(result);
    assert!(live_writes(&camera).is_empty());
    assert_eq!(toning_answers(&folder), vec![json!("0x2001"); 6]);
    assert_eq!(live_meta(&folder)["state"], "untouched");
}

fn live_as_the_bank_s(body: &mut Body) {
    body.live_simulation = body.banks[&7].properties[&0xD192];
}

#[test]
fn sends_nothing_when_the_live_simulation_follows_the_bank() {
    let scratch = Scratch::new();
    let faults = Faults {
        prepare: Some(live_as_the_bank_s),
        live_follows_bank: true,
        toning_needs_live: TONING,
        ..Faults::default()
    };
    let (result, camera) = map_with(faults, REQUEST, &scratch);
    let folder = finished(result);
    assert!(live_writes(&camera).is_empty());
    assert_eq!(toning_answers(&folder), vec![json!("0x2001"); 6]);
    assert_eq!(live_simulation(&camera), 11);
}

#[test]
fn puts_back_a_simulation_the_camera_changed_with_the_bank() {
    let scratch = Scratch::new();
    // The live simulation is Velvia, then each simulation written to C7, and at the end C7's own:
    // the bank reads as before and the live simulation doesn't.
    let (result, camera) = map_with(Faults { live_follows_bank: true, ..Faults::default() }, REQUEST, &scratch);
    let folder = finished(result);
    // Put back after each toning axis, so that the next starts as the camera was before the map.
    assert_eq!(live_writes(&camera), [BEFORE, BEFORE]);
    assert_eq!(live_simulation(&camera), BEFORE);
    assert_eq!(live_meta(&folder)["state"], "put back");
    assert!(!pending(&scratch, &folder));
}

#[test]
fn stops_when_it_may_not_put_back_a_simulation_the_camera_changed() {
    let scratch = Scratch::new();
    let request = Request { auto_update: AutoUpdate::On, ..REQUEST };
    let (result, camera) = map_with(Faults { live_follows_bank: true, ..Faults::default() }, request, &scratch);
    let stopped = stopped(result);
    assert!(matches!(stopped.stop, MapStop::LiveNotPutBack));
    assert_eq!((stopped.banks.clone(), stopped.live), (BankState::PutBack, LiveState::NotPutBack { before: BEFORE }));
    assert!(stopped.advice().unwrap().contains("film simulation"));
    assert!(live_writes(&camera).is_empty());
}

#[test]
fn maps_bank_only_when_the_simulation_doesn_t_read_as_a_value() {
    let unreadable = [
        (Faults { no_live_simulation: true, ..Faults::default() }, "0x200A"),
        (Faults { refuse_reads_of: Some(LIVE), ..Faults::default() }, "0x2002"),
        (Faults { live_reads_malformed: true, ..Faults::default() }, "0x2001"),
    ];
    for (faults, answer) in unreadable {
        let scratch = Scratch::new();
        let (result, camera) = map_with(faults, REQUEST, &scratch);
        let folder = finished(result);
        assert!(live_writes(&camera).is_empty());
        assert_eq!(toning_answers(&folder), vec![json!("0x2001"); 6]);
        let meta = live_meta(&folder);
        assert_eq!(
            (&meta["before"], &meta["before_rc"], &meta["state"]),
            (&Value::Null, &json!(answer), &json!("untouched"))
        );
        let first = &steps(&folder, "live")[0];
        assert_eq!(
            (&first["outcome"], &first["rc"], &first["read"]),
            (&json!("read only"), &json!(answer), &Value::Null)
        );
    }
}

#[test]
fn skips_toning_when_the_camera_refuses_the_simulation() {
    let scratch = Scratch::new();
    let (result, camera) = map_with(Faults { refuse_writes_after: Some((LIVE, 0)), ..needs_live() }, REQUEST, &scratch);
    let folder = finished(result);
    assert_eq!(toning_answers(&folder), Vec::<Value>::new());
    let skipped: Vec<Value> = steps(&folder, "skip").into_iter().map(|step| step["key"].clone()).collect();
    assert_eq!(skipped, [json!("mono_wc"), json!("mono_mg")]);
    let live = steps(&folder, "live");
    let refusal = live.iter().find(|step| step["wanted"] == ACROS).unwrap();
    assert_eq!(
        (&refusal["outcome"], &refusal["write_rc"], &refusal["read_after"]),
        (&json!("refused"), &json!("0x201C"), &json!(2))
    );
    assert_eq!(live_simulation(&camera), BEFORE);
    assert!(banks_as_before(&camera));
    assert!(!pending(&scratch, &folder));
}

#[test]
fn skips_toning_when_the_simulation_doesn_t_read_back_as_written() {
    let scratch = Scratch::new();
    let (result, camera) = map_with(Faults { live_write_ignored: true, ..needs_live() }, REQUEST, &scratch);
    let folder = finished(result);
    assert_eq!(toning_answers(&folder), Vec::<Value>::new());
    let live = steps(&folder, "live");
    let mismatch = live.iter().find(|step| step["wanted"] == ACROS).unwrap();
    assert_eq!((&mismatch["outcome"], &mismatch["write_rc"]), (&json!("mismatched"), &json!("0x2001")));
    assert_eq!(live_simulation(&camera), BEFORE);
    assert_eq!(live_meta(&folder)["state"], "put back");
}

#[test]
fn sets_the_simulation_again_after_a_new_session_changed_it() {
    let scratch = Scratch::new();
    let faults = Faults { live_reset_by_session: Some(BEFORE), ..needs_live() };
    let (result, camera) = map_with(faults, REQUEST, &scratch);
    let folder = finished(result);
    assert_eq!(toning_answers(&folder), vec![json!("0x2001"); 6]);
    // Each axis: ACROS again after every download of its second test, then what the camera had.
    let writes = live_writes(&camera);
    for axis in writes.split_inclusive(|&simulation| simulation == BEFORE) {
        let (last, again) = axis.split_last().unwrap();
        assert!(again.len() > 2 && again.iter().all(|&simulation| simulation == ACROS), "{writes:?}");
        assert_eq!(*last, BEFORE, "{writes:?}");
    }
    assert!(steps(&folder, "live").iter().any(|step| step["at"] == "after a download" && step["outcome"] == "matched"));
    assert_eq!(live_simulation(&camera), BEFORE);
}

#[test]
fn puts_the_simulation_back_when_stopped_during_a_toning_sweep() {
    for toning in [0xD193, 0xD194] {
        let scratch = Scratch::new();
        let camera = SimulatedConnector::new(needs_live());
        let stop = AtomicBool::new(false);
        // The axis's second test is under way when the stage is reported the second time.
        let mut reported = 0;
        let mut progress = |progress: map::Progress| {
            if progress.stage == Stage::Sweep(toning) {
                reported += 1;
                stop.store(reported == 2, Ordering::Relaxed);
            }
        };
        let stopped = stopped(map::map_camera(&camera, &scratch.storage(), REQUEST, &stop, &mut progress));
        assert!(matches!(stopped.stop, MapStop::Requested));
        assert_eq!((stopped.banks, stopped.live), (BankState::PutBack, LiveState::PutBack));
        assert!(live_writes(&camera).ends_with(&[ACROS, BEFORE]));
        assert_eq!(live_simulation(&camera), BEFORE);
        assert!(banks_as_before(&camera));
        assert!(!pending(&scratch, &stopped.folder.unwrap()));
    }
}

/// Maps until the camera takes the first write of `property` after `skip` of them and drops off
/// the bus before it answers.
fn interrupted_map(scratch: &Scratch, property: u16, skip: usize) -> (Stopped, SimulatedConnector) {
    interrupted_map_of(scratch, Faults::default(), property, skip)
}

/// `interrupted_map` on a camera with `faults`.
fn interrupted_map_of(scratch: &Scratch, faults: Faults, property: u16, skip: usize) -> (Stopped, SimulatedConnector) {
    let (_, probe) = map_with(faults, REQUEST, &Scratch::new());
    let requests = probe.record.lock().unwrap().requests.clone();
    let write = requests
        .iter()
        .enumerate()
        .filter(|(_, request)| {
            request.operation == Operation::SetDevicePropValue && request.params == [u32::from(property)]
        })
        .nth(skip)
        .map(|(index, _)| index)
        .unwrap();
    let (result, camera) = map_with(Faults { disconnect_at: Some(write + 1), ..faults }, REQUEST, scratch);
    (stopped(result), camera)
}

fn reconnected(camera: &SimulatedConnector, faults: Faults) -> SimulatedConnector {
    SimulatedConnector { faults, record: Arc::clone(&camera.record) }
}

#[test]
fn puts_the_simulation_back_after_the_camera_stopped_answering() {
    // After the simulation's own write, and after the probe of the test that write was for.
    for (property, skip) in [(LIVE, 0), (0xD193, 1)] {
        let scratch = Scratch::new();
        let (stopped, camera) = interrupted_map_of(&scratch, needs_live(), property, skip);
        assert_eq!(stopped.live, LiveState::Unknown { before: BEFORE });
        assert_eq!(live_simulation(&camera), ACROS);
        let folder = stopped.folder.unwrap();
        assert_eq!(live_meta(&folder)["state"], "unknown");
        assert!(pending(&scratch, &folder));
        let runs = restore::runs_to_restore(&scratch.storage());
        assert_eq!(runs[0].live, Some(Pending { before: BEFORE, may_write: true }));
        let restored = restore::restore(&reconnected(&camera, Faults::default()), &runs[0], &scratch.private())
            .unwrap_or_else(|stop| panic!("{stop}"));
        assert_eq!(restored.live, Some(LiveRestored::Back));
        assert!(restored.all_back());
        assert!(banks_as_before(&camera));
        assert_eq!(live_simulation(&camera), BEFORE);
        assert_eq!(read_json(&folder.join("restore.json"))["live_film_simulation_put_back"], true);
        assert!(!pending(&scratch, &folder));
    }
}

#[test]
fn offers_a_restore_when_only_the_simulation_didn_t_go_back() {
    let scratch = Scratch::new();
    // The camera takes ACROS and refuses the simulation it had.
    let (result, camera) = map_with(Faults { refuse_writes_after: Some((LIVE, 1)), ..needs_live() }, REQUEST, &scratch);
    let stopped = stopped(result);
    assert!(matches!(stopped.stop, MapStop::LiveNotPutBack));
    assert_eq!((stopped.banks.clone(), stopped.live), (BankState::PutBack, LiveState::NotPutBack { before: BEFORE }));
    assert_eq!(live_simulation(&camera), ACROS);
    let folder = stopped.folder.unwrap();
    assert_eq!(steps(&folder, "live").last().unwrap()["outcome"], "refused");
    let runs = restore::runs_to_restore(&scratch.storage());
    assert_eq!(runs.len(), 1, "the banks read as before, and the run is still listed");

    // A restore the camera refuses again reports it and keeps the value to put back.
    let refusing = reconnected(&camera, Faults { refuse_writes_after: Some((LIVE, 0)), ..Faults::default() });
    let restored = restore::restore(&refusing, &runs[0], &scratch.private()).unwrap_or_else(|stop| panic!("{stop}"));
    assert_eq!(restored.live, Some(LiveRestored::NotBack));
    assert!(!restored.all_back());
    assert!(pending(&scratch, &folder));
    assert_eq!(live_simulation(&camera), ACROS);
    assert_eq!(read_json(&folder.join("restore.json"))["decision"], "partly restored");

    // The app is started again: the run is still there to restore.
    let runs = restore::runs_to_restore(&scratch.storage());
    assert_eq!(runs.len(), 1);
    let restored = restore::restore(&reconnected(&camera, Faults::default()), &runs[0], &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    assert_eq!(restored.live, Some(LiveRestored::Back));
    assert_eq!(live_simulation(&camera), BEFORE);
    assert!(!pending(&scratch, &folder));
    assert!(restore::runs_to_restore(&scratch.storage()).is_empty());
}

#[test]
fn writes_no_simulation_to_another_camera() {
    let scratch = Scratch::new();
    let (_, camera) = interrupted_map_of(&scratch, needs_live(), LIVE, 0);
    let run = &restore::runs_to_restore(&scratch.storage())[0];
    let other = reconnected(&camera, Faults { another_camera_after_close: true, ..Faults::default() });
    let writes_before = live_writes(&camera).len();
    let stop = restore::restore(&other, run, &scratch.private()).unwrap_err();
    assert!(matches!(stop, RestoreStop::NotTheSameCamera), "{stop}");
    assert_eq!(live_writes(&camera).len(), writes_before);
    assert_eq!(live_simulation(&camera), ACROS);
}

/// Where a map is interrupted in its toning sweeps: the property written, and how many of its
/// writes went before. Each is a probe or a sweep's first value, which leaves a toning value the
/// bank didn't hold.
const TONING_INTERRUPTIONS: [(u16, usize); 4] = [(0xD193, 0), (0xD193, 2), (0xD194, 0), (0xD194, 2)];
/// The same on a camera that refuses each axis's first probe.
const SECOND_TEST_INTERRUPTIONS: [(u16, usize); 4] = [(0xD193, 1), (0xD193, 3), (0xD194, 1), (0xD194, 3)];

fn selector_as_before(camera: &SimulatedConnector) -> bool {
    let record = camera.record.lock().unwrap();
    record.body.selector == record.initial.selector
}

fn live_as_before(camera: &SimulatedConnector) -> bool {
    let record = camera.record.lock().unwrap();
    record.body.live_simulation == record.initial.live_simulation
}

/// Restores the one run waiting on `camera`, and checks that the camera is as it was before the
/// map and that nothing is left to restore.
fn restore_everything(scratch: &Scratch, camera: &SimulatedConnector, context: &str) {
    let runs = restore::runs_to_restore(&scratch.storage());
    assert_eq!(runs.len(), 1, "{context}");
    let restored = restore::restore(camera, &runs[0], &scratch.private()).unwrap_or_else(|stop| panic!("{stop}"));
    assert!(restored.all_back(), "{context}: {restored:?}");
    assert!(banks_as_before(camera), "{context}");
    assert!(live_as_before(camera), "{context}");
    assert!(selector_as_before(camera), "{context}");
    assert!(!pending(scratch, &runs[0].folder), "{context}");
    assert!(restore::runs_to_restore(&scratch.storage()).is_empty(), "{context}");
}

#[test]
fn puts_back_toning_a_map_left_under_a_colour_simulation() {
    for (property, skip) in TONING_INTERRUPTIONS {
        let scratch = Scratch::new();
        let (_, camera) = interrupted_map(&scratch, property, skip);
        restore_everything(&scratch, &reconnected(&camera, Faults::default()), &format!("{property:#06X} {skip}"));
    }
}

fn colour_bank_with_toning_kept(body: &mut Body) {
    let bank = body.banks.get_mut(&7).unwrap();
    bank.properties.insert(0xD193, 30);
    bank.properties.insert(0xD194, -20i16 as u16);
}

fn monochrome_bank_with_toning(body: &mut Body) {
    colour_bank_with_toning_kept(body);
    body.banks.get_mut(&7).unwrap().properties.insert(0xD192, 13);
}

#[test]
fn puts_back_the_toning_a_bank_held_whatever_its_simulation() {
    for prepare in [colour_bank_with_toning_kept, monochrome_bank_with_toning] {
        for (property, skip) in TONING_INTERRUPTIONS {
            let scratch = Scratch::new();
            let faults = Faults { prepare: Some(prepare), ..Faults::default() };
            let (_, camera) = interrupted_map_of(&scratch, faults, property, skip);
            restore_everything(&scratch, &reconnected(&camera, Faults::default()), &format!("{property:#06X} {skip}"));
        }
    }
}

#[test]
fn puts_back_toning_on_a_camera_that_needs_live_acros_to_take_it() {
    // The second camera also goes back to its own simulation whenever a session opens.
    for reconnect in [needs_live(), Faults { live_reset_by_session: Some(BEFORE), ..needs_live() }] {
        for (property, skip) in SECOND_TEST_INTERRUPTIONS {
            let scratch = Scratch::new();
            let (_, camera) = interrupted_map_of(&scratch, needs_live(), property, skip);
            restore_everything(&scratch, &reconnected(&camera, reconnect), &format!("{property:#06X} {skip}"));
        }
    }
}

#[test]
fn reports_a_toning_value_the_camera_won_t_take_back() {
    for (property, other) in [(0xD193, 0xD194), (0xD194, 0xD193)] {
        let scratch = Scratch::new();
        // The axis holds its probe's value; the other was put back before this one began.
        let (_, camera) = interrupted_map(&scratch, property, 0);
        let run = &restore::runs_to_restore(&scratch.storage())[0];
        let refusing = reconnected(&camera, Faults { refuse_writes_after: Some((property, 0)), ..Faults::default() });
        let restored = restore::restore(&refusing, run, &scratch.private()).unwrap_or_else(|stop| panic!("{stop}"));
        assert!(!restored.all_back());
        assert_eq!(restored.banks[0].different, [property]);
        let record = camera.record.lock().unwrap();
        let (held, before) = (&record.body.banks[&7].properties, &record.initial.banks[&7].properties);
        assert_eq!(held[&other], before[&other], "the other axis goes back");
        assert_eq!(held[&0xD192], before[&0xD192], "and the bank's own simulation");
    }
}

#[test]
fn restores_again_after_the_camera_stopped_answering_during_a_restore() {
    let mut interrupted = 0;
    for after in (0..160).step_by(16) {
        let scratch = Scratch::new();
        let (_, camera) = interrupted_map(&scratch, 0xD194, 0);
        let run = &restore::runs_to_restore(&scratch.storage())[0];
        let sent = camera.record.lock().unwrap().requests.len();
        let dropping = reconnected(&camera, Faults { disconnect_at: Some(sent + after), ..Faults::default() });
        if restore::restore(&dropping, run, &scratch.private()).is_ok() {
            continue;
        }
        interrupted += 1;
        restore_everything(&scratch, &reconnected(&camera, Faults::default()), &format!("after {after}"));
    }
    assert!(interrupted > 4, "{interrupted}");
}

/// A camera whose live film simulation takes whatever is written to the selected bank.
fn follows() -> Faults {
    Faults { live_follows_bank: true, ..Faults::default() }
}

/// In the ordinary film simulation sweep, and in a toning sweep after the bank took ACROS: the
/// camera whose live simulation follows the bank is never sent a live simulation.
const BANK_WRITES_THAT_MOVE_THE_SIMULATION: [(u16, usize); 2] = [(0xD192, 0), (0xD193, 0)];

#[test]
fn puts_back_a_simulation_a_bank_write_changed_before_the_camera_stopped_answering() {
    for (property, skip) in BANK_WRITES_THAT_MOVE_THE_SIMULATION {
        let scratch = Scratch::new();
        let (stopped, camera) = interrupted_map_of(&scratch, follows(), property, skip);
        assert!(live_writes(&camera).is_empty());
        assert_ne!(live_simulation(&camera), BEFORE);
        assert_eq!(stopped.live, LiveState::Unknown { before: BEFORE });
        assert!(pending(&scratch, &stopped.folder.unwrap()));
        restore_everything(&scratch, &reconnected(&camera, follows()), &format!("{property:#06X}"));
        assert_eq!(live_writes(&camera), [BEFORE]);
    }
}

#[test]
fn sends_no_simulation_in_a_restore_when_the_camera_kept_its_own() {
    let scratch = Scratch::new();
    let (_, camera) = interrupted_map(&scratch, 0xD192, 0);
    assert_eq!(live_simulation(&camera), BEFORE);
    restore_everything(&scratch, &reconnected(&camera, Faults::default()), "independent");
    assert!(live_writes(&camera).is_empty());
}

#[test]
fn leaves_a_changed_simulation_to_the_operator_unless_auto_update_is_reported_off() {
    for auto_update in [AutoUpdate::On, AutoUpdate::Unknown] {
        let scratch = Scratch::new();
        let request = Request { auto_update, ..REQUEST };
        let (_, probe) = map_with(follows(), request, &Scratch::new());
        let is_write = |request: &desktop_mapper::ptp::Request| {
            request.operation == Operation::SetDevicePropValue && request.params == [0xD192]
        };
        let write = probe.record.lock().unwrap().requests.iter().position(is_write).unwrap();
        let (result, camera) = map_with(Faults { disconnect_at: Some(write + 1), ..follows() }, request, &scratch);
        let folder = stopped(result).folder.unwrap();

        let runs = restore::runs_to_restore(&scratch.storage());
        let restored = restore::restore(&reconnected(&camera, follows()), &runs[0], &scratch.private())
            .unwrap_or_else(|stop| panic!("{stop}"));
        assert!(!restored.all_back());
        assert!(banks_as_before(&camera));
        assert!(live_writes(&camera).is_empty());
        assert_ne!(live_simulation(&camera), BEFORE);
        assert_eq!(read_json(&folder.join("restore.json"))["live_film_simulation"], "left to the operator");
        assert!(pending(&scratch, &folder));

        // The operator sets it on the camera; the next restore reads it and is done.
        camera.record.lock().unwrap().body.live_simulation = BEFORE;
        restore_everything(&scratch, &reconnected(&camera, follows()), "set by hand");
        assert!(live_writes(&camera).is_empty());
    }
}

#[test]
fn puts_back_a_simulation_the_final_downloads_changed() {
    let scratch = Scratch::new();
    // From the map's second session on, every session sets the live simulation to Provia.
    let faults = Faults { live_reset_by_session: Some(1), live_reset_spares_sessions: 1, ..Faults::default() };
    let (result, camera) = map_with(faults, REQUEST, &scratch);
    let folder = finished(result);
    assert_eq!(live_meta(&folder)["before"], BEFORE);
    assert_eq!(live_simulation(&camera), BEFORE);
    assert_eq!(live_meta(&folder)["state"], "put back");
    assert!(!pending(&scratch, &folder));
}

#[test]
fn puts_back_a_bank_s_simulation_that_putting_the_camera_s_back_changed() {
    let scratch = Scratch::new();
    let (_, camera) = interrupted_map_of(&scratch, needs_live(), LIVE, 0);
    let writes_through = Faults { live_changes_bank: true, ..Faults::default() };
    restore_everything(&scratch, &reconnected(&camera, writes_through), "a live write that reaches the bank");
}

#[test]
fn reports_a_camera_whose_bank_and_own_simulation_can_t_both_go_back() {
    let scratch = Scratch::new();
    let (stopped, camera) = interrupted_map_of(&scratch, needs_live(), LIVE, 0);
    let tied = Faults { live_changes_bank: true, ..follows() };
    let runs = restore::runs_to_restore(&scratch.storage());
    let restored = restore::restore(&reconnected(&camera, tied), &runs[0], &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    assert!(!restored.all_back());
    assert!(banks_as_before(&camera), "the banks come first");
    assert!(pending(&scratch, &stopped.folder.unwrap()));
    assert_eq!(restore::runs_to_restore(&scratch.storage()).len(), 1);
}

#[test]
fn writes_nothing_when_the_private_folder_can_t_hold_the_run() {
    let scratch = Scratch::new();
    std::fs::create_dir_all(scratch.private()).unwrap();
    // A file where the private folder keeps its runs.
    std::fs::write(scratch.private().join("runs"), b"").unwrap();
    let (result, camera) = map_with(Faults::default(), REQUEST, &scratch);
    assert!(matches!(stopped(result).stop, MapStop::Folder(_)));
    let record = camera.record.lock().unwrap();
    assert!(record.writes().iter().all(|(code, _)| *code == 0xD18C), "only the bank selector, which went back");
    assert_eq!(record.body, record.initial);
}

/// Where in the camera's requests the first of `operation` on `property` is.
fn first_request(camera: &SimulatedConnector, operation: Operation, property: u16) -> usize {
    let record = camera.record.lock().unwrap();
    record
        .requests
        .iter()
        .position(|request| request.operation == operation && request.params.first() == Some(&property.into()))
        .unwrap_or_else(|| panic!("no {operation:?} of {property:#06X}"))
}

#[test]
fn reads_the_simulation_before_selecting_any_bank() {
    let scratch = Scratch::new();
    let (result, camera) = map_with(Faults::default(), REQUEST, &scratch);
    finished(result);
    assert!(
        first_request(&camera, Operation::GetDevicePropValue, LIVE)
            < first_request(&camera, Operation::SetDevicePropValue, SELECTOR)
    );
}

#[test]
fn the_camera_check_reads_the_simulation_before_selecting_any_bank() {
    let camera = SimulatedConnector::new(Faults::default());
    let checked = map::check_camera(&camera).unwrap();
    assert_eq!(checked.live_film_simulation, Some(BEFORE));
    assert!(
        first_request(&camera, Operation::GetDevicePropValue, LIVE)
            < first_request(&camera, Operation::SetDevicePropValue, SELECTOR)
    );
}

#[test]
fn records_the_check_s_reading_beside_the_map_s_own_and_puts_back_the_map_s() {
    // Between the check and the map the operator uses the camera's menus, so the two may differ.
    let scratch = Scratch::new();
    let request = Request { live_at_check: Some(9), ..REQUEST };
    let (result, camera) = map_with(needs_live(), request, &scratch);
    let meta = live_meta(&finished(result));
    assert_eq!((&meta["at_check"], &meta["before"], &meta["after_counting_banks"]), (&json!(9), &json!(2), &json!(2)));
    assert_eq!(live_simulation(&camera), BEFORE);
}

/// Where in the camera's requests each property write of the map's toning part is, from the first
/// write of an axis to the last write of the live film simulation.
fn toning_part_writes(faults: Faults) -> Vec<usize> {
    let (_, probe) = map_with(faults, REQUEST, &Scratch::new());
    let record = probe.record.lock().unwrap();
    let written = |request: &desktop_mapper::ptp::Request| {
        (request.operation == Operation::SetDevicePropValue).then(|| request.params[0] as u16)
    };
    let first = record.requests.iter().position(|request| written(request) == Some(0xD193)).unwrap();
    let last = record.requests.iter().rposition(|request| written(request) == Some(LIVE)).unwrap();
    (first..=last).filter(|&index| written(&record.requests[index]).is_some()).collect()
}

#[test]
fn restores_the_camera_after_a_cable_pulled_at_any_write_of_the_toning_tests() {
    // Both tests of both axes: probes, sweeps, the bank put back between them, and the live film
    // simulation written and put back.
    let writes = toning_part_writes(needs_live());
    assert!(writes.len() > 30, "{}", writes.len());
    for write in writes {
        let scratch = Scratch::new();
        let (result, camera) = map_with(Faults { disconnect_at: Some(write + 1), ..needs_live() }, REQUEST, &scratch);
        stopped(result);
        restore_everything(&scratch, &reconnected(&camera, needs_live()), &format!("after request {write}"));
    }
}

/// A setting no toning test writes.
const HIGH_ISO_NR: u16 = 0xD1A1;

/// A camera on which C7's High ISO NR changes as it takes its next write of the live film
/// simulation.
fn changing_c7_with_the_next_live_write(camera: &SimulatedConnector, faults: Faults) -> Faults {
    let record = camera.record.lock().unwrap();
    let after = record.writes().iter().filter(|(code, _)| *code == LIVE).count();
    let value = record.initial.banks[&7].properties[&HIGH_ISO_NR].wrapping_add(10);
    let stray = StrayChange { with_write_of: LIVE, after, bank: 7, property: HIGH_ISO_NR, value };
    Faults { stray_change: Some(stray), ..faults }
}

#[test]
fn keeps_a_restore_open_when_a_bank_changed_after_it_was_put_back() {
    let scratch = Scratch::new();
    // The camera holds ACROS as its live film simulation, for the restore to write back.
    let (_, camera) = interrupted_map_of(&scratch, needs_live(), LIVE, 0);
    let run = &restore::runs_to_restore(&scratch.storage())[0];
    let changing = changing_c7_with_the_next_live_write(&camera, Faults::default());
    let restored = restore::restore(&reconnected(&camera, changing), run, &scratch.private())
        .unwrap_or_else(|stop| panic!("{stop}"));
    assert!(!restored.all_back(), "{restored:?}");
    assert_eq!(restored.banks[0].different, [HIGH_ISO_NR]);
    assert_eq!(read_json(&run.folder.join("restore.json"))["decision"], "partly restored");
    assert!(selector_as_before(&camera));
    restore_everything(&scratch, &reconnected(&camera, Faults::default()), "the restore after it");
}

#[test]
fn a_restore_puts_the_selector_back_after_the_simulation_and_reads_the_banks_again() {
    let scratch = Scratch::new();
    let (_, camera) = interrupted_map_of(&scratch, needs_live(), LIVE, 0);
    let sent = camera.record.lock().unwrap().requests.len();
    restore_everything(&scratch, &reconnected(&camera, Faults::default()), "the restore");
    let record = camera.record.lock().unwrap();
    let written = |request: &desktop_mapper::ptp::Request| {
        (request.operation == Operation::SetDevicePropValue).then(|| {
            (request.params[0] as u16, u16::from_le_bytes(request.data.clone().unwrap()[..2].try_into().unwrap()))
        })
    };
    let restore = &record.requests[sent..];
    let live = restore.iter().position(|request| written(request) == Some((LIVE, BEFORE))).unwrap();
    let selector = record.initial.selector;
    let back =
        live + restore[live..].iter().position(|request| written(request) == Some((SELECTOR, selector))).unwrap();
    let between: Vec<(u16, u16)> = restore[live + 1..back].iter().filter_map(written).collect();
    assert!(between.is_empty(), "the selector is the next write after the live film simulation: {between:?}");
    // The banks are read again after it, and the selector's bank is selected last.
    let again = &restore[back + 1..];
    assert!(again.iter().any(|request| written(request) == Some((SELECTOR, 7))));
    assert!(again.iter().any(|request| {
        request.operation == Operation::GetDevicePropValue && request.params == [u32::from(HIGH_ISO_NR)]
    }));
    assert_eq!(again.iter().filter_map(written).next_back(), Some((SELECTOR, selector)));
    let last = again.last().unwrap();
    assert_eq!((last.operation, last.params.as_slice()), (Operation::GetDevicePropValue, &[u32::from(LIVE)][..]));
}

#[test]
fn a_map_stops_when_a_bank_changed_as_the_simulation_went_back_at_its_end() {
    // From the map's second session on, every session sets the live simulation to Provia, so the
    // map puts it back after each toning axis, before its final downloads and after them.
    let resets = Faults { live_reset_by_session: Some(1), live_reset_spares_sessions: 1, ..Faults::default() };
    let (result, clean) = map_with(resets, REQUEST, &Scratch::new());
    finished(result);
    let writes = live_writes(&clean).len();
    assert_eq!(writes, 4);
    let held = clean.record.lock().unwrap().initial.banks[&7].properties[&HIGH_ISO_NR];
    // The write before the final downloads.
    let stray =
        StrayChange { with_write_of: LIVE, after: writes - 2, bank: 7, property: HIGH_ISO_NR, value: held + 10 };
    let scratch = Scratch::new();
    let (result, camera) = map_with(Faults { stray_change: Some(stray), ..resets }, REQUEST, &scratch);
    let stopped = stopped(result);
    assert!(matches!(stopped.stop, MapStop::RestoreMismatch(HIGH_ISO_NR)), "{}", stopped.stop);
    assert_eq!(stopped.banks, BankState::NotPutBack(vec![7]));
    assert!(selector_as_before(&camera));
    assert_eq!(live_simulation(&camera), BEFORE);
    restore_everything(&scratch, &reconnected(&camera, Faults::default()), "the restore after it");
}
