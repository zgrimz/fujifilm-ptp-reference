//! A map's two Monochromatic Color sweeps, each run as its own test of what the camera needs
//! before it takes the write.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use common::{Scratch, read_json};

use desktop_mapper::fake::{Body, Faults, SimulatedConnector};
use desktop_mapper::map::{self, AutoUpdate, Finished, Request, Stopped};
use desktop_mapper::plan::Level;
use desktop_mapper::ptp::Operation;
use serde_json::{Value, json};

const LIVE: u16 = 0xD001;
const WARM_COOL: u16 = 0xD193;
const MAGENTA_GREEN: u16 = 0xD194;
const BOTH: &[u16] = &[WARM_COOL, MAGENTA_GREEN];
const ACROS: u16 = 12;
/// The simulated camera's live film simulation before a map.
const BEFORE: u16 = 2;
const REQUEST: Request =
    Request { bank: 7, check_bank: Some(6), level: Level::Quick, auto_update: AutoUpdate::Off, live_at_check: None };

fn map_with(faults: Faults, request: Request, scratch: &Scratch) -> (PathBuf, SimulatedConnector) {
    let connector = SimulatedConnector::new(faults);
    let result = map::map_camera(&connector, &scratch.storage(), request, &AtomicBool::new(false), &mut |_| {});
    let folder = match result {
        Ok(Finished { folder, .. }) => folder,
        Err(Stopped { stop, .. }) => panic!("map stopped: {stop}"),
    };
    (folder, connector)
}

fn steps(folder: &Path, kind: &str) -> Vec<Value> {
    let steps = read_json(&folder.join("steps.json"));
    steps["steps"].as_array().unwrap().iter().filter(|step| step["kind"] == kind).cloned().collect()
}

/// What the run recorded of one axis's tests.
fn tests_of(folder: &Path, key: &str) -> Value {
    let all = steps(folder, "toning_tests");
    let of_key: Vec<&Value> = all.iter().filter(|step| step["key"] == key).collect();
    assert_eq!(of_key.len(), 1, "one record of {key}'s tests");
    let meta = read_json(&folder.join("steps.json"))["meta"]["toning_tests"].clone();
    let in_meta = meta.as_array().unwrap().iter().find(|entry| entry["key"] == key).expect("meta has the axis");
    for field in ["A", "B", "C", "C_reason", "finding"] {
        assert_eq!(in_meta[field], of_key[0][field], "meta and the step agree on {field}");
    }
    of_key[0].clone()
}

/// The answers to the sweep's own writes of one axis, the probe aside.
fn sweep_answers(folder: &Path, key: &str) -> Vec<Value> {
    steps(folder, "write").into_iter().filter(|step| step["key"] == key).map(|step| step["rc"].clone()).collect()
}

fn skip_reason(folder: &Path, key: &str) -> Option<String> {
    steps(folder, "skip")
        .into_iter()
        .find(|step| step["key"] == key)
        .map(|step| step["reason"].as_str().unwrap().to_owned())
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

/// Every value written to `property`, in order, as the signed value the camera's menu scales.
fn writes_of(camera: &SimulatedConnector, property: u16) -> Vec<i16> {
    let record = camera.record.lock().unwrap();
    record
        .writes()
        .into_iter()
        .filter(|(code, _)| *code == property)
        .map(|(_, bytes)| i16::from_le_bytes([bytes[0], bytes[1]]))
        .collect()
}

/// The camera as it was before the map: every bank, the live film simulation and the selector.
fn as_before(camera: &SimulatedConnector) -> bool {
    let record = camera.record.lock().unwrap();
    record.body.banks.iter().all(|(bank, held)| held.same_settings(&record.initial.banks[bank]))
        && record.body.live_simulation == record.initial.live_simulation
        && record.body.selector == record.initial.selector
}

const UNNECESSARY: &str = "an explicit 0xD001 override was unnecessary under these conditions";
const SUPPORTS: &str = "evidence supporting the override, pending repeatability";
const UNRESOLVED: &str = "the cause remains unresolved";

#[test]
fn maps_toning_bank_only_without_writing_the_live_simulation() {
    let scratch = Scratch::new();
    let (folder, camera) = map_with(Faults::default(), REQUEST, &scratch);
    assert!(live_writes(&camera).is_empty());
    for key in ["mono_wc", "mono_mg"] {
        let tests = tests_of(&folder, key);
        assert_eq!(
            (&tests["A"], &tests["C"], &tests["finding"]),
            (&json!("mapped"), &json!("not run"), &json!(UNNECESSARY))
        );
        assert_eq!(tests["C_reason"], "Test A's probe was taken");
        assert_eq!(sweep_answers(&folder, key), vec![json!("0x2001"); 3]);
    }
    // Each reading of the live film simulation is recorded with the test it belongs to.
    let read: Vec<Value> = steps(&folder, "live").into_iter().filter(|step| step["test"] == "A").collect();
    assert_eq!(read.len(), 8, "around each axis's reference download and its probe's two downloads");
    assert!(read.iter().all(|step| step["read"] == BEFORE && step["outcome"] == "read only"));
    assert!(as_before(&camera));
}

#[test]
fn a_probe_changes_the_axis_by_one_step_and_puts_it_back_before_the_sweep() {
    let scratch = Scratch::new();
    let (folder, camera) = map_with(Faults::default(), REQUEST, &scratch);
    assert_eq!(writes_of(&camera, WARM_COOL)[..2], [10, 0]);
    assert_eq!(writes_of(&camera, MAGENTA_GREEN)[..2], [-10, 0]);
    let probes = steps(&folder, "probe");
    assert_eq!(probes.len(), 2);
    let probe = &probes[0];
    assert_eq!(
        (&probe["test"], &probe["key"], &probe["wire"], &probe["rc"], &probe["read"]),
        (&json!("A"), &json!("mono_wc"), &json!(10), &json!("0x2001"), &json!(10))
    );
    assert_eq!(probe["result"], "mapped");
    assert!(probe["bytes_changed_and_back"].as_u64().unwrap() >= 1);
    assert_eq!(
        (&probe["restored"]["wire"], &probe["restored"]["rc"], &probe["restored"]["read"]),
        (&json!(0), &json!("0x2001"), &json!(0))
    );
}

fn toning_already_at_the_probe_values(body: &mut Body) {
    let bank = body.banks.get_mut(&7).unwrap();
    bank.properties.insert(WARM_COOL, 10);
    bank.properties.insert(MAGENTA_GREEN, -10i16 as u16);
}

#[test]
fn a_probe_takes_the_opposite_sign_when_the_axis_already_holds_its_value() {
    let scratch = Scratch::new();
    let faults = Faults { prepare: Some(toning_already_at_the_probe_values), ..Faults::default() };
    let (folder, camera) = map_with(faults, REQUEST, &scratch);
    assert_eq!(writes_of(&camera, WARM_COOL)[..2], [-10, 10]);
    assert_eq!(writes_of(&camera, MAGENTA_GREEN)[..2], [10, -10]);
    assert_eq!(tests_of(&folder, "mono_wc")["A"], "mapped");
    assert!(as_before(&camera));
}

#[test]
fn tries_the_live_simulation_only_after_the_bank_alone_was_refused() {
    let scratch = Scratch::new();
    let (folder, camera) = map_with(Faults { toning_needs_live: BOTH, ..Faults::default() }, REQUEST, &scratch);
    // Each axis by itself: written for its Test C and put back before the next axis's Test A.
    assert_eq!(live_writes(&camera), [ACROS, BEFORE, ACROS, BEFORE]);
    for key in ["mono_wc", "mono_mg"] {
        let tests = tests_of(&folder, key);
        assert_eq!(
            (&tests["A"], &tests["C"], &tests["finding"]),
            (&json!("refused"), &json!("mapped"), &json!(SUPPORTS))
        );
        assert_eq!(sweep_answers(&folder, key), vec![json!("0x2001"); 3]);
        assert_eq!(skip_reason(&folder, key), None);
    }
    let probes = steps(&folder, "probe");
    let of = |test: &str| probes.iter().filter(|probe| probe["test"] == test).count();
    assert_eq!((of("A"), of("C")), (2, 2));
    assert!(as_before(&camera));
}

#[test]
fn keeps_the_axes_apart_when_only_warm_cool_needs_the_live_simulation() {
    let scratch = Scratch::new();
    let (folder, camera) = map_with(Faults { toning_needs_live: &[WARM_COOL], ..Faults::default() }, REQUEST, &scratch);
    assert_eq!(live_writes(&camera), [ACROS, BEFORE]);
    let (warm_cool, magenta_green) = (tests_of(&folder, "mono_wc"), tests_of(&folder, "mono_mg"));
    assert_eq!(
        (&warm_cool["A"], &warm_cool["C"], &warm_cool["finding"]),
        (&json!("refused"), &json!("mapped"), &json!(SUPPORTS))
    );
    assert_eq!((&magenta_green["A"], &magenta_green["finding"]), (&json!("mapped"), &json!(UNNECESSARY)));
    // Magenta–green's Test A ran with the live film simulation as it was before the map.
    let during: Vec<Value> = steps(&folder, "live")
        .into_iter()
        .filter(|step| step["key"] == "mono_mg" && step["test"] == "A")
        .map(|step| step["read"].clone())
        .collect();
    assert_eq!(during, vec![json!(BEFORE); 4]);
    assert!(as_before(&camera));
}

#[test]
fn keeps_the_axes_apart_when_only_magenta_green_needs_the_live_simulation() {
    let scratch = Scratch::new();
    let faults = Faults { toning_needs_live: &[MAGENTA_GREEN], ..Faults::default() };
    let (folder, camera) = map_with(faults, REQUEST, &scratch);
    assert_eq!(live_writes(&camera), [ACROS, BEFORE]);
    let (warm_cool, magenta_green) = (tests_of(&folder, "mono_wc"), tests_of(&folder, "mono_mg"));
    assert_eq!((&warm_cool["A"], &warm_cool["finding"]), (&json!("mapped"), &json!(UNNECESSARY)));
    assert_eq!((&magenta_green["A"], &magenta_green["C"]), (&json!("refused"), &json!("mapped")));
    assert_eq!(magenta_green["finding"], SUPPORTS);
    assert!(as_before(&camera));
}

#[test]
fn leaves_the_cause_open_when_both_tests_are_refused() {
    let scratch = Scratch::new();
    let (folder, camera) = map_with(Faults { toning_refused: BOTH, ..Faults::default() }, REQUEST, &scratch);
    assert_eq!(live_writes(&camera), [ACROS, BEFORE, ACROS, BEFORE]);
    for (key, property) in [("mono_wc", WARM_COOL), ("mono_mg", MAGENTA_GREEN)] {
        let tests = tests_of(&folder, key);
        assert_eq!(
            (&tests["A"], &tests["C"], &tests["finding"]),
            (&json!("refused"), &json!("refused"), &json!(UNRESOLVED))
        );
        // One probe write per test and nothing after a refusal.
        assert_eq!(writes_of(&camera, property).len(), 2);
        assert!(sweep_answers(&folder, key).is_empty());
        let reason = skip_reason(&folder, key).expect("the axis is recorded as skipped");
        assert!(reason.contains("0x201C"), "{reason}");
    }
    assert!(as_before(&camera));
}

#[test]
fn counts_a_refused_probe_as_refused_though_the_axis_reads_as_it_did() {
    // The axis holds 0 and reads 0 after the refusal: a reading that says nothing of the write.
    let scratch = Scratch::new();
    let (folder, _) = map_with(Faults { toning_refused: BOTH, ..Faults::default() }, REQUEST, &scratch);
    let probe = &steps(&folder, "probe")[0];
    assert_eq!(
        (&probe["rc"], &probe["read"], &probe["ok"], &probe["result"]),
        (&json!("0x201C"), &json!(0), &json!(false), &json!("refused"))
    );
    assert!(probe["restored"].is_null(), "nothing to put back after a refusal");
}

#[test]
fn records_why_the_live_simulation_wasn_t_tried() {
    let on = Request { auto_update: AutoUpdate::On, ..REQUEST };
    let cases: [(Faults, Request, &str); 2] = [
        (Faults { toning_needs_live: BOTH, ..Faults::default() }, on, "AUTO UPDATE CUSTOM SETTING isn't reported off"),
        (
            Faults { toning_refused: BOTH, no_live_simulation: true, ..Faults::default() },
            REQUEST,
            "didn't read as a value",
        ),
    ];
    for (faults, request, why) in cases {
        let scratch = Scratch::new();
        let (folder, camera) = map_with(faults, request, &scratch);
        assert!(live_writes(&camera).is_empty(), "{why}");
        let tests = tests_of(&folder, "mono_wc");
        assert_eq!((&tests["A"], &tests["C"]), (&json!("refused"), &json!("not run")), "{why}");
        assert!(tests["C_reason"].as_str().unwrap().contains(why), "{}", tests["C_reason"]);
        assert!(tests["finding"].as_str().unwrap().starts_with("inconclusive"), "{}", tests["finding"]);
        let reason = skip_reason(&folder, "mono_wc").unwrap();
        assert!(reason.contains(why), "{reason}");
    }
}

fn live_acros(body: &mut Body) {
    body.live_simulation = ACROS;
}

#[test]
fn doesn_t_repeat_the_bank_only_test_when_the_live_simulation_is_already_acros() {
    let scratch = Scratch::new();
    let faults = Faults { prepare: Some(live_acros), toning_refused: BOTH, ..Faults::default() };
    let (folder, camera) = map_with(faults, REQUEST, &scratch);
    assert!(live_writes(&camera).is_empty());
    let tests = tests_of(&folder, "mono_wc");
    assert_eq!(tests["C"], "not run");
    assert!(tests["C_reason"].as_str().unwrap().contains("already read as ACROS"), "{}", tests["C_reason"]);
}

#[test]
fn doesn_t_try_the_live_simulation_once_it_has_drifted() {
    // The camera's live film simulation follows the bank's, so it reads otherwise after Test A.
    let scratch = Scratch::new();
    let faults = Faults { live_follows_bank: true, toning_refused: BOTH, ..Faults::default() };
    let (folder, camera) = map_with(faults, REQUEST, &scratch);
    let tests = tests_of(&folder, "mono_wc");
    assert_eq!(tests["C"], "not run");
    assert!(tests["C_reason"].as_str().unwrap().contains("no longer read as it did before the map"));
    // What the camera changed by itself is still put back, and nothing else is written to it.
    assert!(live_writes(&camera).iter().all(|&written| written == BEFORE));
    assert!(as_before(&camera));
}

#[test]
fn tells_an_accepted_probe_from_one_the_file_shows() {
    let scratch = Scratch::new();
    let (folder, camera) = map_with(Faults { toning_kept_out_of_file: true, ..Faults::default() }, REQUEST, &scratch);
    assert!(live_writes(&camera).is_empty());
    let probe = &steps(&folder, "probe")[0];
    assert_eq!((&probe["rc"], &probe["read"], &probe["ok"]), (&json!("0x2001"), &json!(10), &json!(true)));
    assert_eq!(probe["bytes_changed_and_back"], 0);
    assert_eq!(probe["result"], "accepted, no change in the file");
    let tests = tests_of(&folder, "mono_wc");
    assert_eq!((&tests["A"], &tests["C"]), (&json!("accepted, no change in the file"), &json!("not run")));
    assert!(tests["finding"].as_str().unwrap().starts_with("inconclusive"), "{}", tests["finding"]);
    // The sweep still runs: its downloads are the evidence that the file doesn't move.
    assert_eq!(sweep_answers(&folder, "mono_wc"), vec![json!("0x2001"); 3]);
}

#[test]
fn records_the_session_test_as_part_of_every_test_where_the_tool_opens_sessions() {
    let scratch = Scratch::new();
    let (folder, _) = map_with(Faults::default(), REQUEST, &scratch);
    let tests = tests_of(&folder, "mono_wc");
    assert_eq!(tests["B"], "part of every test");
}

fn other_simulations(body: &mut Body) {
    body.live_simulation = 17;
    body.banks.get_mut(&3).unwrap().properties.insert(0xD192, 20);
    body.selector = 5;
}

#[test]
fn runs_both_tests_on_another_bank_with_other_simulations() {
    let request = Request { bank: 3, check_bank: Some(2), ..REQUEST };
    for (faults, wrote) in [
        (Faults { prepare: Some(other_simulations), ..Faults::default() }, vec![]),
        (
            Faults { prepare: Some(other_simulations), toning_needs_live: BOTH, ..Faults::default() },
            vec![ACROS, 17, ACROS, 17],
        ),
    ] {
        let scratch = Scratch::new();
        let (folder, camera) = map_with(faults, request, &scratch);
        assert_eq!(live_writes(&camera), wrote);
        assert_eq!(sweep_answers(&folder, "mono_mg"), vec![json!("0x2001"); 3]);
        assert!(as_before(&camera));
    }
}

#[test]
fn selects_its_bank_again_when_a_new_session_moved_the_selector() {
    let scratch = Scratch::new();
    let faults = Faults { selector_reset_by_session: Some(1), toning_needs_live: &[WARM_COOL], ..Faults::default() };
    let (folder, camera) = map_with(faults, REQUEST, &scratch);
    assert_eq!(tests_of(&folder, "mono_wc")["C"], "mapped");
    assert_eq!(tests_of(&folder, "mono_mg")["A"], "mapped");
    let record = camera.record.lock().unwrap();
    assert!(record.body.banks.iter().all(|(bank, held)| held.same_settings(&record.initial.banks[bank])));
    // No toning write reached a bank other than the map's.
    let mut selected = record.initial.selector;
    for request in &record.requests {
        match (request.operation, request.params.first().map(|&code| code as u16)) {
            (Operation::OpenSession, _) => selected = 1,
            (Operation::SetDevicePropValue, Some(0xD18C)) => {
                let bytes = request.data.as_deref().unwrap();
                selected = u16::from_le_bytes([bytes[0], bytes[1]]);
            }
            (Operation::SetDevicePropValue, Some(WARM_COOL | MAGENTA_GREEN)) => assert_eq!(selected, 7),
            _ => {}
        }
    }
}
