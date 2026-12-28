mod common;

use std::fs;

use common::{Scratch, identifying_files, read_json};

use desktop_mapper::camera::CameraError;
use desktop_mapper::fake::{self, Faults, SimulatedConnector};
use desktop_mapper::ptp::{Operation, ResponseCode};
use desktop_mapper::run_folder::Storage;
use desktop_mapper::survey::{self, Finished, Stage, Stopped, SurveyError};
use desktop_mapper::transport::TransportError;
use serde_json::{Value, json};

fn survey_with(faults: Faults, scratch: &Scratch) -> (Result<Finished, Stopped>, SimulatedConnector, Vec<Stage>) {
    let connector = SimulatedConnector::new(faults);
    let mut stages = Vec::new();
    let result = survey::survey_camera(&connector, &scratch.storage(), &mut |stage| stages.push(stage));
    (result, connector, stages)
}

fn operations(connector: &SimulatedConnector) -> Vec<Operation> {
    connector.record.lock().unwrap().requests.iter().map(|request| request.operation).collect()
}

#[test]
fn writes_the_run_folder_settings_mapper_reads() {
    let scratch = Scratch::new();
    let (result, _, _) = survey_with(Faults::default(), &scratch);
    let finished = result.unwrap_or_else(|stopped| panic!("survey stopped: {}", stopped.error));
    let folder = &finished.folder;
    let name = folder.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("survey-SIMULATED-0.00-"), "{name}");
    for raw in ["0000.bin", "0001.bin", "0002.bin"] {
        assert_eq!(fs::read(folder.join("raw").join(raw)).unwrap().len(), fake::FILE_SIZE);
    }
    assert!(folder.join("PRIVATE.txt").exists());
    let steps = read_json(&folder.join("steps.json"));
    let mut meta = steps["meta"].clone();
    let hash = meta.as_object_mut().unwrap().remove("serial_hash").unwrap();
    assert_eq!(hash.as_str().unwrap().len(), 16);
    // The bytes that change with every download are more than one download may reveal.
    assert_eq!(
        meta,
        json!({"model": "SIMULATED", "firmware": "0.00", "session_mode": "session", "serial_hash_scheme": "hmac-sha256",
               "withheld": [["0x34", "0x98"], ["0x9C", "0xA0"], ["0xA4", "0x1137C"]], "withheld_names": [],
               "withheld_edited": [[["0xF6BC", "0xF6C6"]], [["0xF71E", "0xF72A"]]]})
    );
    assert_eq!(
        steps["files"][1],
        json!({"id": 1, "purpose": "survey 2", "size": 70_524, "object_format": 0x5000,
                      "object_size": 70_524, "size_matches_object_info": true, "withheld_changes": 22})
    );
    assert_eq!(steps["files"][2].get("withheld_changes"), None);
    assert_eq!(
        steps["steps"],
        json!([{"kind": "baseline", "file": 0, "idx": 0},
                      {"kind": "noop", "file": 1, "prev_file": 0, "idx": 1},
                      {"kind": "noop", "file": 2, "prev_file": 1, "idx": 2}])
    );
}

#[test]
fn reports_the_header_and_the_bytes_that_changed_on_their_own() {
    let scratch = Scratch::new();
    let (result, _, _) = survey_with(Faults::default(), &scratch);
    let finished = result.unwrap_or_else(|stopped| panic!("survey stopped: {}", stopped.error));
    let mut report = read_json(&finished.folder.join("survey.json"));
    // The serial hash's value depends on this computer's key; the hash tests below cover it.
    report["camera"].as_object_mut().unwrap().remove("serial_hash");
    assert_eq!(
        report,
        json!({
            "tool": "desktop-mapper", "tool_version": env!("CARGO_PKG_VERSION"),
            "transport": "simulated", "simulated": true,
            "camera": {"model": "SIMULATED", "firmware": "0.00", "session_mode": "session",
                       "serial_hash_scheme": "hmac-sha256"},
            "file": {"size": 70_524, "magic_ok": true, "version": "0100", "model_field": "SIMULATED",
                     "payload_start": "0xA8", "payload_length": "0x112D4", "header_consistent": true,
                     "object_format": "0x5000", "size_matches_object_info": true},
            "volatile": {"ranges": [["0xF6BC", "0xF6C6"], ["0xF71E", "0xF72A"]], "learned_from_pairs": 2},
            "sizes_seen": [70_524],
        })
    );
}

#[test]
fn sends_only_reads_and_renews_the_session_before_the_third_download() {
    let scratch = Scratch::new();
    let (result, connector, stages) = survey_with(Faults::default(), &scratch);
    assert!(result.is_ok());
    use Operation::*;
    assert_eq!(
        operations(&connector),
        vec![
            GetDeviceInfo,
            OpenSession,
            GetObjectInfo,
            GetObject,
            GetObjectInfo,
            GetObject,
            CloseSession,
            GetDeviceInfo,
            OpenSession,
            GetObjectInfo,
            GetObject,
        ]
    );
    assert_eq!(
        stages,
        vec![
            Stage::Connecting,
            Stage::Downloading(1),
            Stage::Downloading(2),
            Stage::RenewingSession,
            Stage::Downloading(3)
        ]
    );
}

#[test]
fn closes_a_session_an_earlier_run_left_open() {
    let scratch = Scratch::new();
    let (result, connector, _) = survey_with(Faults { session_left_open: true, ..Faults::default() }, &scratch);
    assert!(result.is_ok());
    assert_eq!(
        operations(&connector)[..4],
        [Operation::GetDeviceInfo, Operation::OpenSession, Operation::CloseSession, Operation::OpenSession]
    );
}

#[test]
fn stops_with_mode_advice_when_the_settings_file_is_refused() {
    let scratch = Scratch::new();
    let (result, _, _) = survey_with(Faults { refuse_settings_file: true, ..Faults::default() }, &scratch);
    let Err(stopped) = result else { panic!("survey finished") };
    assert!(matches!(
        stopped.error,
        SurveyError::Camera(CameraError::Refused(Operation::GetObjectInfo, ResponseCode(0x2002)))
    ));
    assert!(stopped.error.advice().unwrap().contains("USB RAW CONV./BACKUP RESTORE"));
    let folder = stopped.folder.expect("the folder exists once the camera answered");
    assert_eq!(fs::read_dir(folder.join("raw")).unwrap().count(), 0);
}

#[test]
fn stops_when_another_camera_answers_the_new_session() {
    let scratch = Scratch::new();
    let faults = Faults { another_camera_after_close: true, ..Faults::default() };
    let (result, connector, _) = survey_with(faults, &scratch);
    let Err(stopped) = result else { panic!("survey finished") };
    assert!(matches!(stopped.error, SurveyError::Camera(CameraError::DifferentCamera)));
    assert_eq!(operations(&connector).last(), Some(&Operation::OpenSession));
    let steps = read_json(&stopped.folder.unwrap().join("steps.json"));
    assert_eq!(steps["files"].as_array().unwrap().len(), 2);
}

#[test]
fn stops_when_the_camera_drops_off_the_bus() {
    let scratch = Scratch::new();
    let (result, _, _) = survey_with(Faults { disconnect_at: Some(5), ..Faults::default() }, &scratch);
    let Err(stopped) = result else { panic!("survey finished") };
    assert!(matches!(
        stopped.error,
        SurveyError::Camera(CameraError::Transport(Operation::GetObject, TransportError::Disconnected))
    ));
}

#[test]
fn never_writes_the_serial_number() {
    let scratch = Scratch::new();
    let (result, _, _) = survey_with(Faults::default(), &scratch);
    let folder = result.unwrap_or_else(|stopped| panic!("survey stopped: {}", stopped.error)).folder;
    for name in ["steps.json", "survey.json", "PRIVATE.txt"] {
        assert!(!fs::read_to_string(folder.join(name)).unwrap().contains("SIM-0001"), "{name}");
    }
}

fn serial_hash(storage: &Storage, faults: Faults) -> Value {
    let connector = SimulatedConnector::new(faults);
    let finished =
        survey::survey_camera(&connector, storage, &mut |_| {}).unwrap_or_else(|stopped| panic!("{}", stopped.error));
    let steps = read_json(&finished.folder.join("steps.json"));
    assert_eq!(read_json(&finished.folder.join("survey.json"))["camera"]["serial_hash"], steps["meta"]["serial_hash"]);
    steps["meta"]["serial_hash"].clone()
}

#[test]
fn records_a_serial_hash_that_is_stable_on_one_computer_and_differs_on_another() {
    let (one, other) = (Scratch::new(), Scratch::new());
    let first = serial_hash(&one.storage(), Faults::default());
    assert!(first.is_string());
    assert_eq!(serial_hash(&one.storage(), Faults::default()), first);
    let elsewhere = Storage { runs: one.0.clone(), private: other.private() };
    assert_ne!(serial_hash(&elsewhere, Faults::default()), first);
}

#[test]
fn records_no_serial_hash_for_a_camera_that_reports_no_serial() {
    let scratch = Scratch::new();
    assert_eq!(serial_hash(&scratch.storage(), Faults { no_serial: true, ..Faults::default() }), Value::Null);
}

#[test]
fn writes_no_settings_file_holding_what_identifies_the_camera() {
    let scratch = Scratch::new();
    let (result, _, _) = survey_with(Faults::default(), &scratch);
    let folder = result.unwrap_or_else(|stopped| panic!("{}", stopped.error)).folder;
    assert_eq!(identifying_files(&folder.join("raw")), []);
    assert!(!scratch.private().join("runs").exists());
}
