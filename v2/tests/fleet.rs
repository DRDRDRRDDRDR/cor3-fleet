mod worker;

use fleet_core::Ledger;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use worker::Worker;

fn sandbox(name: &str, ids: &[&str]) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fleet-{name}-{stamp}"));
    fs::create_dir(&root).unwrap();
    for id in ids {
        Ledger::create(root.join(format!("account-{id}"))).unwrap();
    }
    root
}

fn capture(id: &str, seq: u64) -> Value {
    let line = include_str!("../fixtures/ui.jsonl").lines().next().unwrap();
    let mut frame = serde_json::from_str::<Value>(line).unwrap()["frame"].take();
    frame["account"] = json!(id);
    frame["seq"] = json!(seq);
    frame["captured_ms"] = json!(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis()
            - 100
            + u128::from(seq)
    );
    frame
}

#[test]
fn interleaved_accounts_resume_after_process_kill_without_reissuing() {
    let root = sandbox("resume", &["a", "b"]);
    let (mut worker, ready) = Worker::start(&root, &["a", "b"]);
    assert_eq!(ready, json!({"next":{"a":1,"b":1}}));
    for id in ["a", "b"] {
        assert_eq!(
            worker.step(id, &capture(id, 1))["review"]["step"],
            json!({"prepared":"report_link"})
        );
    }
    let before = fs::read(root.join("account-b/state.json")).unwrap();
    assert_eq!(
        worker.step("b", &capture("a", 2))["review"],
        json!({"status":"wrong_account"})
    );
    assert_eq!(
        worker.step("a", &capture("a", 2))["review"]["step"],
        json!({"issue":"report_link"})
    );
    drop(worker);
    assert_eq!(fs::read(root.join("account-b/state.json")).unwrap(), before);
    let (mut worker, ready) = Worker::start(&root, &["b", "a"]);
    assert_eq!(ready, json!({"next":{"a":3,"b":2}}));
    assert_eq!(
        worker.step("a", &capture("a", 2))["review"]["step"],
        "observe"
    );
    assert_eq!(
        worker.step("a", &capture("a", 3))["review"]["step"],
        "await_evidence"
    );
    assert_eq!(
        worker.step("b", &capture("b", 3))["review"]["step"],
        json!({"prepared":"report_link"})
    );
    assert_eq!(
        worker.step("b", &capture("b", 4))["review"]["step"],
        json!({"issue":"report_link"})
    );
}

#[test]
fn broken_locked_missing_and_wrong_owner_lanes_are_isolated() {
    let root = sandbox("open", &["good", "busy", "broken", "other"]);
    let _held = Ledger::open(root.join("account-busy")).unwrap();
    fs::write(root.join("account-broken/state.json"), b"bad").unwrap();
    Ledger::open(root.join("account-other"))
        .unwrap()
        .step("good", serde_json::from_value(capture("good", 1)).unwrap())
        .unwrap();
    let (mut worker, ready) = Worker::start(&root, &["good", "busy", "broken", "missing", "other"]);
    assert_eq!(
        ready,
        json!({"next":{"good":1,"busy":null,"broken":null,"missing":null,"other":null}})
    );
    for id in ["busy", "broken", "missing", "other"] {
        assert_eq!(
            worker.step(id, &capture(id, 1)),
            json!({"account":id,"seq":1,"error":"lane_unavailable"})
        );
    }
    assert!(!root.join("account-missing").exists());
    assert_eq!(
        fs::read(root.join("account-broken/state.json")).unwrap(),
        b"bad"
    );
    assert_eq!(
        worker.step("good", &capture("good", 1))["review"]["step"],
        json!({"prepared":"report_link"})
    );
}

#[test]
fn failed_commit_stops_only_the_affected_lane() {
    let root = sandbox("commit", &["a", "b"]);
    let (mut worker, _) = Worker::start(&root, &["a", "b"]);
    for id in ["a", "b"] {
        assert_eq!(
            worker.step(id, &capture(id, 1))["review"]["step"],
            json!({"prepared":"report_link"})
        );
    }
    let state = root.join("account-a/state.json");
    let saved = state.with_extension("saved");
    fs::rename(&state, &saved).unwrap();
    fs::create_dir(&state).unwrap();
    assert_eq!(
        worker.step("a", &capture("a", 2)),
        json!({"account":"a","seq":2,"error":"lane_unavailable"})
    );
    fs::remove_dir(&state).unwrap();
    fs::rename(saved, state).unwrap();
    assert_eq!(
        worker.step("a", &capture("a", 3))["error"],
        "lane_unavailable"
    );
    assert_eq!(
        worker.step("b", &capture("b", 2))["review"]["step"],
        json!({"issue":"report_link"})
    );
    drop(worker);
    let (_worker, ready) = Worker::start(&root, &["a", "b"]);
    assert_eq!(ready, json!({"next":{"a":2,"b":3}}));
}

#[test]
fn malformed_input_and_oversize_tail_never_reach_a_lane() {
    let root = sandbox("frames", &["a"]);
    let (mut worker, _) = Worker::start(&root, &["a"]);
    let event = json!({"route":"a","frame":capture("a",1)});
    assert_eq!(
        worker.send(&format!("{}{event}", " ".repeat(65_536))),
        json!({"error":"bad_length"})
    );
    assert_eq!(worker.send("{"), json!({"error":"invalid_event"}));
    let mut bad = event.clone();
    bad["route"] = json!("x");
    assert_eq!(
        worker.send(&bad.to_string()),
        json!({"error":"unknown_route"})
    );
    for seq in [0, 1_u64 << 53] {
        let mut bad = event.clone();
        bad["frame"]["seq"] = json!(seq);
        assert_eq!(
            worker.send(&bad.to_string()),
            json!({"error":"invalid_sequence"})
        );
    }
    assert_eq!(
        worker.send(&event.to_string())["review"]["step"],
        json!({"prepared":"report_link"})
    );
}

#[test]
fn replay_only_and_truncated_input_leave_snapshots_intact() {
    let root = sandbox("input", &["a", "b"]);
    let replay = root.join("account-a");
    let frame = capture("a", 1);
    Ledger::open(&replay)
        .unwrap()
        .review(
            "a",
            frame["captured_ms"].as_u64().unwrap(),
            serde_json::from_value(frame).unwrap(),
        )
        .unwrap();
    let a = replay.join("state.json");
    let b = root.join("account-b/state.json");
    let snapshots = [fs::read(&a).unwrap(), fs::read(&b).unwrap()];
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fleet-core"));
    cmd.arg("fleet").arg(&root).arg("a");
    let stopped = cmd.output().unwrap();
    assert!(!stopped.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&stopped.stdout).unwrap(),
        json!({"next":{"a":null}})
    );
    let mut child = cmd
        .arg("b")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let event = json!({"route":"b","frame":capture("b",1)});
    write!(child.stdin.take().unwrap(), "{event}").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let lines: Vec<Value> = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        lines,
        [
            json!({"next":{"a":null,"b":1}}),
            json!({"error":"bad_length"})
        ]
    );
    assert_eq!([fs::read(a).unwrap(), fs::read(b).unwrap()], snapshots);
}

#[test]
fn invalid_and_repeated_routes_fail_before_startup() {
    let root = sandbox("route", &["a"]);
    for id in ["a", "../other", "x/y", "X", "a.b", ""] {
        let output = Command::new(env!("CARGO_BIN_EXE_fleet-core"))
            .arg("fleet")
            .arg(&root)
            .args(["a", id])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
}
