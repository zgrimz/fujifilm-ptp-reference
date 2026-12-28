mod common;

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use common::{Scratch, files_with_a_time_of_day, identifying_files, is_date, read_json};

use desktop_mapper::bank::Snapshot;
use desktop_mapper::camera::CameraError;
use desktop_mapper::fake::{Body, Faults, SERIAL, SimulatedConnector};
use desktop_mapper::map::{self, AutoUpdate, BankState, Finished, MapStop, Request, Stopped};
use desktop_mapper::plan::Level;
use desktop_mapper::ptp::{Operation, ResponseCode};
use desktop_mapper::run_folder::FIRST_DOWNLOAD;
use desktop_mapper::transport::TransportError;
use serde_json::{Value, json};

const REQUEST: Request =
    Request { bank: 7, check_bank: Some(6), level: Level::Quick, auto_update: AutoUpdate::Off, live_at_check: None };

fn map_with(faults: Faults, request: Request, scratch: &Scratch) -> (Result<Finished, Stopped>, SimulatedConnector) {
    let connector = SimulatedConnector::new(faults);
    let stop = AtomicBool::new(false);
    let result = map::map_camera(&connector, &scratch.storage(), request, &stop, &mut |_| {});
    (result, connector)
}

fn finished(result: Result<Finished, Stopped>) -> Finished {
    result.unwrap_or_else(|stopped| panic!("map stopped: {}", stopped.stop))
}

fn stopped(result: Result<Finished, Stopped>) -> Stopped {
    match result {
        Ok(_) => panic!("map finished"),
        Err(stopped) => stopped,
    }
}

/// Whether every bank holds its settings and name from before the map, and the selector is back.
fn camera_put_back(connector: &SimulatedConnector) -> bool {
    let record = connector.record.lock().unwrap();
    let banks = record.body.banks.iter().all(|(bank, held)| held.same_settings(&record.initial.banks[bank]));
    banks && record.body.selector == record.initial.selector
}

fn steps_of(folder: &Path, kind: &str) -> Vec<Value> {
    let steps = read_json(&folder.join("steps.json"));
    steps["steps"].as_array().unwrap().iter().filter(|step| step["kind"] == kind).cloned().collect()
}

#[test]
fn maps_the_bank_and_puts_both_banks_back() {
    let scratch = Scratch::new();
    let (result, connector) = map_with(Faults::default(), REQUEST, &scratch);
    let finished = finished(result);
    assert!(camera_put_back(&connector));
    let folder = &finished.folder;
    assert!(folder.file_name().unwrap().to_str().unwrap().starts_with("map-SIMULATED-0.00-"));
    let steps = read_json(&folder.join("steps.json"));
    let meta = &steps["meta"];
    assert_eq!(
        (&meta["bank"], &meta["bank_count"], &meta["check_bank"], &meta["sweep"]),
        (&json!(7), &json!(7), &json!(6), &json!("quick"))
    );
    assert_eq!(
        (&meta["auto_update"], &meta["completed"], &meta["simulated"]),
        (&json!("off"), &json!(true), &json!(true))
    );
    assert_eq!(steps["files"].as_array().unwrap().len(), finished.summary.downloads);
    assert_eq!(fs::read_dir(folder.join("raw")).unwrap().count(), finished.summary.downloads);
    let kinds: Vec<&str> =
        steps["steps"].as_array().unwrap().iter().map(|step| step["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds[..4], ["baseline", "noop", "noop", "reference"]);
    assert_eq!(kinds[kinds.len() - 3..], ["check_name", "final", "noop"]);
    assert!(folder.join("transcript.json").exists());
    assert!(fs::read_to_string(folder.join("PRIVATE.txt")).unwrap().contains("put your banks back"));
}

#[test]
fn records_writes_as_settings_mapper_does() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let folder = finished(result).folder;
    let writes = steps_of(&folder, "write");
    let velvia = writes.iter().find(|step| step["key"] == "film_simulation" && step["wire"] == 2).unwrap();
    let file = velvia["file"].as_u64().unwrap();
    assert_eq!(velvia["prev_file"].as_u64(), Some(file - 1));
    assert_eq!(
        (&velvia["property"], &velvia["rc"], &velvia["read"], &velvia["outcome"], &velvia["ok"]),
        (&json!("0xD192"), &json!("0x2001"), &json!(2), &json!("matched"), &json!(true))
    );
    // The simulated camera refuses DR400, as a bank below the ISO floor does.
    let dr400 = writes.iter().find(|step| step["key"] == "dynamic_range" && step["wire"] == 400);
    assert!(dr400.is_none(), "quick sweeps don't write DR400");
    let grain_off = writes.iter().find(|step| step["key"] == "grain" && step["wire"] == 1).unwrap();
    // Written after Strong, Large, grain Off reads back as 7, the Off that remembers Large.
    assert_eq!((&grain_off["read"], &grain_off["outcome"]), (&json!(7), &json!("semantic-only")));
    let reference = steps_of(&folder, "reference").into_iter().find(|step| step["key"] == "color").unwrap();
    assert_eq!(reference["preconditions"]["0xD192"]["wire"], 1);
    let names = steps_of(&folder, "name");
    assert_eq!(names.iter().map(|step| &step["outcome"]).collect::<Vec<_>>(), [&json!("matched"), &json!("matched")]);
}

#[test]
fn saves_backups_bankprobe_can_restore_only_on_this_computer() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let folder = finished(result).folder;
    let backups = scratch.storage().private_run(&folder).join("backups");
    let backup = read_json(&backups.join("C7.json"));
    assert_eq!(
        (&backup["schema_version"], &backup["namespace"], &backup["bank"], &backup["name"]),
        (&json!(2), &json!("bank"), &json!(7), &json!("OWNERS RECIPE"))
    );
    let properties = backup["props"].as_object().unwrap();
    assert_eq!(properties.len(), 23);
    assert_eq!((&properties["0xD192"], &properties["0xD19C"]), (&json!("0x000B"), &json!("0x14B4")));
    assert!(backups.join("C6.json").exists());
    assert!(!folder.join("backups").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(backups.join("C7.json")).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

/// The four bank properties an X100V answers `0x200A` for (record `docs/07-cameras.md#summary`).
fn without_four_properties(body: &mut Body) {
    body.absent.extend([0xD18E, 0xD18F, 0xD1A3, 0xD1A4]);
}

#[test]
fn maps_a_body_that_lacks_some_bank_properties() {
    let scratch = Scratch::new();
    let faults = Faults { prepare: Some(without_four_properties), ..Faults::default() };
    let (result, connector) = map_with(faults, REQUEST, &scratch);
    let finished = finished(result);
    assert!(camera_put_back(&connector));
    let writes = connector.record.lock().unwrap().writes();
    assert!(writes.iter().all(|(code, _)| ![0xD18E, 0xD18F, 0xD1A3, 0xD1A4].contains(code)));
    let backup = read_json(&scratch.storage().private_run(&finished.folder).join("backups").join("C7.json"));
    assert_eq!((&backup["props"]["0xD18E"], &backup["props"]["0xD192"]), (&Value::Null, &json!("0x000B")));
    assert_eq!(backup["refused"]["0xD1A4"], json!("0x200A"));
    let snapshot = Snapshot::from_backup(&backup).unwrap();
    assert_eq!((snapshot.absent, snapshot.properties.len()), (vec![0xD18E, 0xD18F, 0xD1A3, 0xD1A4], 19));
}

#[test]
fn stops_when_asked_and_puts_the_bank_back() {
    let scratch = Scratch::new();
    let connector = SimulatedConnector::new(Faults::default());
    let stop = AtomicBool::new(false);
    let mut progress = |progress: map::Progress| {
        if progress.writes >= 10 {
            stop.store(true, Ordering::Relaxed);
        }
    };
    let result = map::map_camera(&connector, &scratch.storage(), REQUEST, &stop, &mut progress);
    let stopped = stopped(result);
    assert!(matches!(stopped.stop, MapStop::Requested));
    assert_eq!(stopped.banks, BankState::PutBack);
    assert_eq!(stopped.advice(), None);
    assert!(camera_put_back(&connector));
    let meta = read_json(&stopped.folder.unwrap().join("steps.json"))["meta"].clone();
    assert_eq!((&meta["completed"], &meta["stopped_reason"]), (&json!(false), &json!("You stopped the map.")));
}

#[test]
fn sends_nothing_more_after_a_write_goes_unanswered() {
    let scratch = Scratch::new();
    let (result, connector) = map_with(Faults::default(), REQUEST, &scratch);
    finished(result);
    let requests = connector.record.lock().unwrap().requests.clone();
    let write = requests
        .iter()
        .position(|request| request.operation == Operation::SetDevicePropValue && request.params == [0xD192])
        .unwrap();
    let faults = Faults { disconnect_at: Some(write), ..Faults::default() };
    let second = Scratch::new();
    let (result, connector) = map_with(faults, REQUEST, &second);
    let stopped = stopped(result);
    assert!(matches!(
        stopped.stop,
        MapStop::Camera(CameraError::Transport(Operation::SetDevicePropValue, TransportError::Disconnected))
    ));
    assert_eq!(stopped.banks, BankState::Unknown(vec![7, 6]));
    let advice = stopped.advice().unwrap();
    assert!(advice.starts_with("Don't map again until C7 and C6 are put back"), "{advice}");
    assert!(!advice.contains("try again"), "{advice}");
    assert_eq!(connector.record.lock().unwrap().requests.len(), write);
    assert!(stopped.folder.unwrap().join("transcript.json").exists());
}

#[test]
fn stops_with_the_bank_named_when_the_camera_refuses_a_setting_back() {
    let scratch = Scratch::new();
    // The quick film simulation sweep writes five values; putting the original back is the sixth.
    let faults = Faults { refuse_writes_after: Some((0xD192, 5)), ..Faults::default() };
    let (result, _) = map_with(faults, REQUEST, &scratch);
    let stopped = stopped(result);
    assert!(matches!(
        stopped.stop,
        MapStop::RestoreRefused { code: 0xD192, response: ResponseCode::INVALID_DEVICE_PROP_VALUE }
    ));
    assert_eq!(stopped.banks, BankState::NotPutBack(vec![7]));
    assert!(stopped.advice().unwrap().starts_with("Don't map again until C7 is put back"));
}

fn dynamic_range_400(body: &mut Body) {
    body.banks.get_mut(&7).unwrap().properties.insert(0xD190, 400);
}

#[test]
fn skips_dynamic_range_when_the_bank_holds_a_value_the_camera_refuses() {
    let scratch = Scratch::new();
    let faults = Faults { prepare: Some(dynamic_range_400), ..Faults::default() };
    let (result, connector) = map_with(faults, REQUEST, &scratch);
    let finished = finished(result);
    assert!(camera_put_back(&connector));
    let skip = steps_of(&finished.folder, "skip").into_iter().find(|step| step["key"] == "dynamic_range").unwrap();
    assert_eq!(skip["reason"], "held value refused: 0x201C Invalid DeviceProp Value");
}

fn grain_off_large(body: &mut Body) {
    body.banks.get_mut(&7).unwrap().properties.insert(0xD195, 7);
}

#[test]
fn skips_grain_off_with_a_remembered_size() {
    let scratch = Scratch::new();
    let faults = Faults { prepare: Some(grain_off_large), ..Faults::default() };
    let (result, connector) = map_with(faults, REQUEST, &scratch);
    let finished = finished(result);
    assert!(camera_put_back(&connector));
    assert!(steps_of(&finished.folder, "write").iter().all(|step| step["key"] != "grain"));
    assert!(finished.summary.skipped.iter().any(|(what, _)| what == "grain"));
}

#[test]
fn refuses_a_bank_the_camera_doesnt_have_before_writing_to_any() {
    let scratch = Scratch::new();
    let (result, connector) = map_with(Faults::default(), Request { bank: 9, ..REQUEST }, &scratch);
    let stopped = stopped(result);
    assert!(matches!(stopped.stop, MapStop::BankOutOfRange { bank: 9, banks: 7 }));
    assert_eq!((stopped.folder, stopped.banks), (None, BankState::Untouched));
    let record = connector.record.lock().unwrap();
    assert!(record.writes().iter().all(|(code, _)| *code == 0xD18C));
    assert_eq!(record.body.selector, record.initial.selector);
}

fn an_x100vi(body: &mut Body) {
    body.model = "X100VI";
}

#[test]
fn maps_a_body_the_record_doesnt_rule_out() {
    let scratch = Scratch::new();
    let faults = Faults { prepare: Some(an_x100vi), ..Faults::default() };
    let (result, connector) = map_with(faults, REQUEST, &scratch);
    let finished = finished(result);
    assert!(camera_put_back(&connector));
    assert_eq!(finished.summary.model, "X100VI");
    assert_eq!(read_json(&finished.folder.join("steps.json"))["meta"]["model"], json!("X100VI"));
}

fn an_x_t3(body: &mut Body) {
    body.model = "X-T3";
}

#[test]
fn refuses_a_body_the_record_finds_no_bank_path_on_before_sending_a_write() {
    let scratch = Scratch::new();
    let faults = Faults { prepare: Some(an_x_t3), ..Faults::default() };
    let (result, connector) = map_with(faults, REQUEST, &scratch);
    let stopped = stopped(result);
    assert!(matches!(&stopped.stop, MapStop::NoBankPath(model) if model == "X-T3"));
    assert!(stopped.advice().unwrap().contains("survey"));
    assert_eq!((stopped.folder, stopped.banks), (None, BankState::Untouched));
    assert!(connector.record.lock().unwrap().writes().is_empty());
}

/// Whether the map stopped before it made a run folder or sent the camera a write.
fn stopped_before_any_write(stopped: &Stopped, connector: &SimulatedConnector) -> bool {
    stopped.folder.is_none()
        && stopped.banks == BankState::Untouched
        && connector.record.lock().unwrap().writes().is_empty()
}

#[test]
fn refuses_a_camera_that_reports_no_serial_before_sending_a_write() {
    let faults = Faults { no_serial: true, ..Faults::default() };
    let checked = SimulatedConnector::new(faults);
    assert!(matches!(map::check_camera(&checked), Err(MapStop::NoSerial)));
    assert!(checked.record.lock().unwrap().writes().is_empty());
    let (result, connector) = map_with(faults, REQUEST, &Scratch::new());
    let stopped = stopped(result);
    assert!(matches!(stopped.stop, MapStop::NoSerial));
    assert!(stopped.advice().unwrap().contains("survey"));
    assert!(stopped_before_any_write(&stopped, &connector));
}

#[test]
fn refuses_to_map_when_this_computer_s_key_can_t_be_read_or_made() {
    // A folder where the key file goes, so the key can be neither read nor written; then a key of
    // another length, which is damaged.
    let damage: [fn(&Path); 2] = [
        |private| fs::create_dir_all(private.join("serial-hash.key")).unwrap(),
        |private| {
            fs::create_dir_all(private).unwrap();
            fs::write(private.join("serial-hash.key"), b"too short").unwrap();
        },
    ];
    for damage in damage {
        let scratch = Scratch::new();
        damage(&scratch.private());
        let (result, connector) = map_with(Faults::default(), REQUEST, &scratch);
        let stopped = stopped(result);
        assert!(matches!(stopped.stop, MapStop::NoKey(_)), "{}", stopped.stop);
        assert!(stopped_before_any_write(&stopped, &connector));
    }
}

fn four_banks(body: &mut Body) {
    body.banks.retain(|&bank, _| bank <= 4);
}

#[test]
fn checks_a_body_with_four_banks_and_maps_its_last() {
    let faults = Faults { prepare: Some(four_banks), ..Faults::default() };
    let checked = map::check_camera(&SimulatedConnector::new(faults)).unwrap();
    assert_eq!((checked.banks, checked.iso_floor), (4, Some(500)));
    let scratch = Scratch::new();
    let request = Request { bank: 4, check_bank: Some(3), ..REQUEST };
    let (result, connector) = map_with(faults, request, &scratch);
    let finished = finished(result);
    assert!(camera_put_back(&connector));
    assert_eq!(read_json(&finished.folder.join("steps.json"))["meta"]["bank_count"], json!(4));
}

#[test]
fn refuses_a_body_whose_bank_doesnt_answer_a_setting_and_puts_the_selector_back() {
    let scratch = Scratch::new();
    let faults = Faults { refuse_reads_of: Some(0xD196), ..Faults::default() };
    let (result, connector) = map_with(faults, REQUEST, &scratch);
    let stopped = stopped(result);
    assert!(matches!(stopped.stop, MapStop::BankNotRead { bank: 1, code: 0xD196 }));
    assert_eq!((stopped.folder, stopped.banks), (None, BankState::Untouched));
    let record = connector.record.lock().unwrap();
    assert!(record.writes().iter().all(|(code, _)| *code == 0xD18C));
    assert_eq!(record.body.selector, record.initial.selector);
}

#[test]
fn never_writes_the_serial_number_outside_raw() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let folder = finished(result).folder;
    let serial_hex: String = SERIAL.bytes().map(|byte| format!("{byte:02x}")).collect();
    for name in ["steps.json", "transcript.json", "PRIVATE.txt"] {
        let text = fs::read_to_string(folder.join(name)).unwrap();
        assert!(!text.contains(SERIAL) && !text.contains(&serial_hex), "{name}");
    }
}

#[test]
fn records_the_serial_hash_under_this_computer_s_key() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let folder = finished(result).folder;
    let meta = read_json(&folder.join("steps.json"))["meta"].clone();
    assert_eq!(meta["serial_hash_scheme"], "hmac-sha256");
    assert_eq!(meta["serial_hash"].as_str().unwrap().len(), 16);
    assert_eq!(read_json(&folder.join("transcript.json"))["meta"]["serial_hash"], meta["serial_hash"]);
    let (again, _) = map_with(Faults::default(), REQUEST, &scratch);
    assert_eq!(read_json(&finished(again).folder.join("steps.json"))["meta"]["serial_hash"], meta["serial_hash"]);
}

/// The offsets `meta`'s spans under `key` cover.
fn offsets(meta: &serde_json::Value, key: &str) -> Vec<usize> {
    let offset = |value: &serde_json::Value| usize::from_str_radix(&value.as_str().unwrap()[2..], 16).unwrap();
    let spans = meta[key].as_array().unwrap();
    spans.iter().flat_map(|span| offset(&span[0])..offset(&span[1])).collect()
}

#[test]
fn writes_no_settings_file_holding_what_identifies_the_camera() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let folder = finished(result).folder;
    assert_eq!(identifying_files(&folder.join("raw")), []);
    let first = fs::read(folder.join("raw").join("0000.bin")).unwrap();
    assert_eq!(&first[..0x10], b"FUJIFILMX-BACKUP");
}

#[test]
fn gives_every_file_a_byte_the_map_changed_as_the_first_download_held_it() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let folder = finished(result).folder;
    let first = fs::read(scratch.storage().private_run(&folder).join(FIRST_DOWNLOAD)).unwrap();
    let meta = read_json(&folder.join("steps.json"))["meta"].clone();
    let withheld = offsets(&meta, "withheld");
    let revealed: Vec<usize> = (0xA4..first.len()).filter(|offset| !withheld.contains(offset)).collect();
    assert!(revealed.iter().any(|&offset| first[offset] != 0));
    let written = fs::read(folder.join("raw").join("0000.bin")).unwrap();
    assert!(revealed.iter().all(|&offset| written[offset] == first[offset]));
    let names = offsets(&meta, "withheld_names");
    let edited: Vec<usize> = meta["withheld_edited"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|block| offsets(&json!({"spans": block}), "spans"))
        .collect();
    let filled = |offset: &usize| names.contains(offset) || edited.contains(offset);
    assert!(withheld.iter().filter(|offset| !filled(offset)).all(|&offset| written[offset] == 0));
}

#[test]
fn writes_a_bank_name_the_map_wrote_over_as_filler_with_its_byte_sum() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let folder = finished(result).folder;
    let meta = read_json(&folder.join("steps.json"))["meta"].clone();
    let names = meta["withheld_names"].as_array().unwrap();
    assert_eq!(names.len(), 2);
    let c7 = offsets(&json!({"spans": [names[0].clone()]}), "spans");
    assert_eq!(c7.len(), "OWNERS RECIPE".len());
    let first = fs::read(folder.join("raw").join("0000.bin")).unwrap();
    let filler: Vec<u8> = c7.iter().map(|&offset| first[offset]).collect();
    let sum = |bytes: &[u8]| bytes.iter().map(|&byte| u32::from(byte)).sum::<u32>();
    assert_eq!(sum(&filler), sum(b"OWNERS RECIPE"));
    assert_ne!(filler, b"OWNERS RECIPE");
}

#[test]
fn keeps_the_true_first_download_only_in_the_private_folder() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let folder = finished(result).folder;
    let kept = scratch.storage().private_run(&folder).join(FIRST_DOWNLOAD);
    assert!(fs::read(&kept).unwrap().windows(SERIAL.len()).any(|window| window == SERIAL.as_bytes()));
    assert!(!kept.starts_with(&folder));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&kept).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn keeps_the_owner_s_bank_names_out_of_the_transcript_and_its_own_in() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let folder = finished(result).folder;
    assert_eq!(identifying_files(&folder.join("transcript.json")), []);
    let transcript = read_json(&folder.join("transcript.json"));
    let names: Vec<&serde_json::Value> = transcript["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|transaction| transaction["params"][0] == "0xD18D")
        .collect();
    let probe: String =
        desktop_mapper::ptp::encode_string("MAPPER-A").iter().map(|byte| format!("{byte:02x}")).collect();
    assert!(names.iter().any(|transaction| transaction["data_out"] == probe.as_str()));
    assert!(names.iter().any(|transaction| transaction["data_in"] == probe.as_str()));
    assert!(names.iter().any(|transaction| transaction["data_in_withheld"].is_u64()));
    assert!(names.iter().any(|transaction| transaction["data_out_withheld"].is_u64()));
}

#[test]
fn says_when_a_map_ran_by_its_date_alone() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let folder = finished(result).folder;
    for file in ["steps.json", "transcript.json"] {
        let meta = read_json(&folder.join(file))["meta"].clone();
        assert!(is_date(&meta["started"]) && is_date(&meta["finished"]), "{file}: {meta:#}");
    }
    assert_eq!(files_with_a_time_of_day(&folder), Vec::<std::path::PathBuf>::new());
}

/// The transcript's transactions on the 23 bank settings, each with the bank its own selector
/// transactions put the camera on: the last `0xD18C` the camera took or answered since the session
/// opened, if any.
fn bank_setting_transactions(folder: &Path) -> Vec<(Option<u16>, Value)> {
    let transcript = read_json(&folder.join("transcript.json"));
    let mut selected = None;
    let mut settings = Vec::new();
    for transaction in transcript["transactions"].as_array().unwrap() {
        let code = transaction["params"][0].as_str().map(|code| u16::from_str_radix(&code[2..], 16).unwrap());
        let data = match transaction["operation"].as_str().unwrap() {
            "SetDevicePropValue" => &transaction["data_out"],
            _ => &transaction["data_in"],
        };
        match code {
            _ if transaction["operation"] == "OpenSession" => selected = None,
            Some(0xD18C) if transaction["response"] == "0x2001 OK" => {
                selected = Some(u16::from_str_radix(&data.as_str().unwrap()[..2], 16).unwrap());
            }
            Some(0xD18E..=0xD1A4) => settings.push((selected, transaction.clone())),
            _ => {}
        }
    }
    settings
}

#[test]
fn keeps_the_settings_of_no_bank_but_the_mapped_one_in_the_transcript() {
    let scratch = Scratch::new();
    let (result, _) = map_with(Faults::default(), REQUEST, &scratch);
    let settings = bank_setting_transactions(&finished(result).folder);
    let value_kept =
        |transaction: &Value| transaction.get("data_in").is_some() || transaction.get("data_out").is_some();
    let under = |bank: u16| settings.iter().filter(move |(selected, _)| *selected == Some(bank)).map(|(_, each)| each);
    for bank in 1..REQUEST.bank {
        assert!(under(bank).count() >= 23, "C{bank} was read");
        assert!(under(bank).all(|each| !value_kept(each) && each["data_in_withheld"] == 2), "C{bank}");
    }
    assert!(settings.iter().all(|(selected, each)| *selected == Some(REQUEST.bank) || !value_kept(each)));
    // The walk reads the mapped bank too, before the map has checked that the camera has it.
    assert_eq!(under(REQUEST.bank).filter(|each| !value_kept(each)).count(), 23);
    let written = || settings.iter().filter(|(_, each)| each["operation"] == "SetDevicePropValue");
    assert!(written().count() > 23);
    assert!(written().all(|(selected, each)| *selected == Some(REQUEST.bank) && each["data_out"].is_string()));
}
