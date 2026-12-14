use fleet_core::{read_map, Advice, Decision, Dialogue, Ledger, MapReading, Observation};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn sandbox(name: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-state");
    fs::create_dir_all(&root).unwrap();
    root.join(format!("{name}-{}-{stamp}", std::process::id()))
}

fn obs(seq: u64, locked: Option<bool>, dialogue: Option<Dialogue>) -> Observation {
    Observation {
        account: "demo-a".into(),
        seq,
        map_locked: locked,
        aurana: dialogue,
    }
}

fn run_replay(dir: &Path) -> Output {
    replay_file(dir, Path::new("fixtures/act3.jsonl"))
}

fn replay_file(dir: &Path, input: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fleet-core"))
        .arg("replay")
        .arg(dir)
        .arg(input)
        .output()
        .unwrap()
}

#[test]
fn raw_taskbar_and_object_feed_the_same_progress_check() {
    let dir = sandbox("raw");
    drop(Ledger::create(&dir).unwrap());
    let output = replay_file(&dir, Path::new("fixtures/taskbar.jsonl"));
    assert!(output.status.success());
    let rows: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["map_reading"], "locked");
    assert_eq!(rows[0]["decision"], json!({"suggest":"report_link"}));
    assert_eq!(rows[1]["map_reading"], "conflicting");
    assert_eq!(rows[1]["decision"], "missing_map");
    assert_eq!(
        rows[2]["decision"],
        json!({"verified_unlock":{"before":1,"after":3}})
    );
    let mixed = dir.join("mixed.jsonl");
    fs::write(
        &mixed,
        r#"{"seq":4,"account":"demo-c","map_locked":false,"taskbar":null}"#,
    )
    .unwrap();
    assert!(!replay_file(&dir, &mixed).status.success());
}

#[test]
fn uncertain_toolbar_never_supplies_a_lock_value() {
    let item = json!({"name":"TabBarItem-NETWORK_MAP","visible":true,"lockInside":false,
        "lockNearby":false,"ariaDisabled":false,"disabledClass":false});
    let mut bar = json!({"items":[item],"count":1});
    for field in [
        "visible",
        "lockInside",
        "lockNearby",
        "ariaDisabled",
        "disabledClass",
    ] {
        let mut missing = bar.clone();
        missing["items"][0].as_object_mut().unwrap().remove(field);
        assert_eq!(read_map(&missing), MapReading::Incomplete);
    }
    for field in ["ariaDisabled", "disabledClass", "lockNearby"] {
        let mut conflict = bar.clone();
        conflict["items"][0][field] = json!(true);
        assert_eq!(read_map(&conflict).locked(), None);
    }
    bar["items"][0]["visible"] = json!(false);
    assert_eq!(read_map(&bar), MapReading::Hidden);
    assert_eq!(
        read_map(&json!({"count":2,"items":[item,item]})),
        MapReading::Ambiguous
    );
    assert_eq!(
        read_map(&json!({"count":2,"items":[item]})),
        MapReading::Incomplete
    );
    assert_eq!(
        read_map(&json!({"count":0,"items":[]})),
        MapReading::Missing
    );
    assert_eq!(read_map(&json!("{\"items\":[")), MapReading::Incomplete);
}

fn decisions(dir: &Path) -> Vec<Decision> {
    let output = run_replay(dir);
    assert!(output.status.success(), "{:?}", output.stderr);
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| {
            let v: Value = serde_json::from_str(line).unwrap();
            serde_json::from_value(v["decision"].clone()).unwrap()
        })
        .collect()
}

#[test]
fn real_process_restart_does_not_repeat_suggestions_or_count_unlock_twice() {
    let path = sandbox("cli");
    assert!(Command::new(env!("CARGO_BIN_EXE_fleet-core"))
        .arg("init")
        .arg(&path)
        .status()
        .unwrap()
        .success());
    assert_eq!(
        decisions(&path),
        vec![
            Decision::MissingMap,
            Decision::Suggest(Advice::DiscussChris),
            Decision::AwaitChange,
            Decision::AlreadyUnlocked,
            Decision::Suggest(Advice::ReportLink),
            Decision::Suggest(Advice::AcknowledgeMap),
            Decision::VerifiedUnlock {
                before: 5,
                after: 6
            },
        ]
    );
    let bytes = fs::read(path.join("state.json")).unwrap();
    let again = decisions(&path);
    assert_eq!(again.len(), 7);
    assert!(again
        .iter()
        .all(|d| matches!(d, Decision::Stale | Decision::Duplicate)));
    assert_eq!(bytes, fs::read(path.join("state.json")).unwrap());
}

#[test]
fn missing_and_conflicting_observations_do_not_unlock() {
    let mut ledger = Ledger::create(sandbox("gaps")).unwrap();
    assert_eq!(
        ledger.ingest(&obs(2, Some(true), None)).unwrap(),
        Decision::MissingDialogue
    );
    assert_eq!(
        ledger.ingest(&obs(1, Some(false), None)).unwrap(),
        Decision::Stale
    );
    assert_eq!(
        ledger.ingest(&obs(2, Some(false), None)).unwrap(),
        Decision::ConflictingSequence
    );
    assert_eq!(
        ledger
            .ingest(&obs(3, None, Some(Dialogue::LinkOption)))
            .unwrap(),
        Decision::MissingMap
    );
    assert_eq!(
        ledger.ingest(&obs(4, Some(false), None)).unwrap(),
        Decision::VerifiedUnlock {
            before: 2,
            after: 4
        }
    );
    assert_eq!(
        ledger
            .ingest(&obs(5, Some(true), Some(Dialogue::ChrisOption)))
            .unwrap(),
        Decision::Regressed
    );
    assert_eq!(
        ledger.ingest(&obs(6, Some(false), None)).unwrap(),
        Decision::AlreadyUnlocked
    );
}

#[test]
fn eight_accounts_keep_independent_suggestions_across_restarts() {
    let path = sandbox("accounts");
    let mut ledger = Ledger::create(&path).unwrap();
    for i in 1..=8 {
        let mut input = obs(1, Some(true), Some(Dialogue::LinkOption));
        input.account = format!("demo-{i}");
        assert_eq!(
            ledger.ingest(&input).unwrap(),
            Decision::Suggest(Advice::ReportLink)
        );
    }
    drop(ledger);
    let mut ledger = Ledger::open(&path).unwrap();
    for i in 1..=8 {
        let mut input = obs(2, Some(true), Some(Dialogue::LinkOption));
        input.account = format!("demo-{i}");
        assert_eq!(ledger.ingest(&input).unwrap(), Decision::AwaitChange);
        input.seq += 1;
        input.aurana = Some(Dialogue::ChrisOption);
        assert_eq!(ledger.ingest(&input).unwrap(), Decision::Regressed);
    }
}

#[test]
fn concurrent_writer_and_reinitialization_are_excluded() {
    let path = sandbox("lock");
    let ledger = Ledger::create(&path).unwrap();
    let contender = run_replay(&path);
    assert!(!contender.status.success());
    assert!(contender.stdout.is_empty());
    drop(ledger);
    assert!(Ledger::create(&path).is_err());
    assert!(run_replay(&path).status.success());
}

#[test]
fn interrupted_write_resumes_from_last_commit() {
    let path = sandbox("pending");
    let mut ledger = Ledger::create(&path).unwrap();
    let mut input = obs(1, Some(true), Some(Dialogue::LinkOption));
    assert_eq!(
        ledger.ingest(&input).unwrap(),
        Decision::Suggest(Advice::ReportLink)
    );
    drop(ledger);
    fs::write(path.join("state.0.pending"), b"{\"version\":").unwrap();
    input.seq = 2;
    assert_eq!(
        Ledger::open(&path).unwrap().ingest(&input).unwrap(),
        Decision::AwaitChange
    );
    assert_eq!(
        Ledger::open(&path).unwrap().ingest(&input).unwrap(),
        Decision::Duplicate
    );
}

#[test]
fn damaged_committed_state_never_reinitializes() {
    let path = sandbox("corrupt");
    drop(Ledger::create(&path).unwrap());
    let state = path.join("state.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    v["checksum"] = "wrong".into();
    fs::write(&state, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(Ledger::open(&path).is_err());
    fs::write(&state, b"{").unwrap();
    assert!(Ledger::open(&path).is_err());
    assert_eq!(fs::read(&state).unwrap(), b"{");
}

#[test]
fn invalid_keys_and_legacy_receipts_cannot_trigger_advice() {
    let mut ledger = Ledger::create(sandbox("bad-input")).unwrap();
    let mut input = obs(0, Some(true), Some(Dialogue::LinkOption));
    assert!(ledger.ingest(&input).is_err());
    input.seq = 1;
    input.account = " demo-a".into();
    assert!(ledger.ingest(&input).is_err());
    let legacy = r#"{"account":"demo-a","seq":1,"state":"done","credits":5600}"#;
    assert!(serde_json::from_str::<Observation>(legacy).is_err());
}

fn ui_rows() -> Vec<Value> {
    include_str!("../fixtures/ui.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

fn replay_ui(dir: &Path, rows: &[Value]) -> Vec<Value> {
    let input = dir.join("ui.jsonl");
    fs::write(
        &input,
        rows.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_fleet-core"))
        .arg("replay-ui")
        .arg(dir)
        .arg("demo-ui")
        .arg(input)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    let reviews: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap()["review"].take())
        .collect();
    assert_eq!(rows.len(), reviews.len());
    reviews
}

#[test]
fn mismatched_and_retimestamped_frames_leave_no_trace_after_restart() {
    let dir = sandbox("ui-restart");
    drop(Ledger::create(&dir).unwrap());
    let mut rows = ui_rows();
    let state = dir.join("state.json");
    assert_eq!(
        replay_ui(&dir, &rows[..1])[0]["decision"],
        json!({"suggest":"report_link"})
    );
    let before = fs::read(&state).unwrap();
    let rejected = replay_ui(&dir, &rows[1..4]);
    assert_eq!(rejected[0]["status"], "wrong_account");
    assert_eq!(rejected[1]["status"], "expired");
    assert_eq!(rejected[2]["decision"], "stale_capture");
    assert_eq!(before, fs::read(&state).unwrap());
    assert_eq!(
        replay_ui(&dir, &rows[4..5])[0]["decision"],
        json!({"suggest":"acknowledge_map"})
    );
    let mut repeat = rows[4].clone();
    repeat["frame"]["seq"] = json!(3);
    repeat["frame"]["captured_ms"] = json!(12005);
    assert_eq!(replay_ui(&dir, &[repeat])[0]["decision"], "await_change");
    let mut old = rows[0].clone();
    old["frame"]["seq"] = json!(4);
    old["frame"]["captured_ms"] = json!(12010);
    old["received_ms"] = json!(12020);
    assert_eq!(replay_ui(&dir, &[old])[0]["decision"], "regressed");
    rows[5]["frame"]["seq"] = json!(5);
    assert_eq!(
        replay_ui(&dir, &rows[5..])[0]["decision"],
        json!({"verified_unlock":{"before":4,"after":5}})
    );
    let snapshot = fs::read_to_string(&state).unwrap();
    assert!(!snapshot.contains("NETWORK MAP"));
    assert!(!snapshot.contains("Aurana"));
    let mut ledger = Ledger::open(&dir).unwrap();
    let mut fake = obs(500, Some(false), None);
    fake.account = "demo-ui".into();
    assert!(ledger.ingest(&fake).is_err());
    assert_eq!(snapshot, fs::read_to_string(&state).unwrap());
}

#[test]
fn only_the_current_reply_in_the_right_conversation_is_actionable() {
    let dir = sandbox("ui-context");
    drop(Ledger::create(&dir).unwrap());
    let rows = ui_rows();
    let mut variants = vec![rows[4].clone(); 9];
    let reply = rows[4]["frame"]["conversation"]["replies"][0].clone();
    for (i, row) in variants.iter_mut().enumerate() {
        row["frame"]["seq"] = json!(i + 1);
        row["frame"]["captured_ms"] = json!(12000 + i);
        let chat = &mut row["frame"]["conversation"];
        match i {
            0 => chat["contact"] = json!("Chris"),
            1 => chat["foreground"] = json!(false),
            2 => chat["replies"] = json!([reply, reply]),
            3 => chat["replies"][0]["component"] = json!("Message"),
            4 => chat["replies"][0]["visible"] = json!(false),
            5 => chat["replies"][0]["enabled"] = json!(false),
            6 => chat["last_incoming"] = json!("You have been granted access to Network Map."),
            7 => chat["replies"][0]["text"] = json!("Chris"),
            _ => {}
        }
    }
    let reviews = replay_ui(&dir, &variants);
    let reasons = [
        "other_contact",
        "background",
        "ambiguous",
        "unavailable",
        "unavailable",
        "unavailable",
        "context_mismatch",
        "unknown_option",
    ];
    for (review, reason) in reviews.iter().zip(reasons) {
        assert_eq!(review["dialogue_reading"], reason);
        assert_eq!(review["decision"], "missing_dialogue");
    }
    assert_eq!(reviews[8]["decision"], json!({"suggest":"acknowledge_map"}));
}

#[test]
fn invalid_clocks_do_not_consume_a_sequence() {
    let dir = sandbox("ui-clock");
    drop(Ledger::create(&dir).unwrap());
    let mut row = ui_rows().remove(0);
    let mut rows = vec![];
    for received in [9999, 15001, 15000] {
        row["received_ms"] = json!(received);
        rows.push(row.clone());
    }
    let reviews = replay_ui(&dir, &rows);
    assert_eq!(reviews[0]["status"], "invalid_time");
    assert_eq!(reviews[1]["status"], "expired");
    assert_eq!(reviews[2]["decision"], json!({"suggest":"report_link"}));
}
