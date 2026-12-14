use fleet_core::{ui::Review, Advice, Ledger, Step};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const ACCOUNT: &str = "demo-ui";

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("step-failure-{}-{id}", std::process::id());
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
            match Ledger::create(&dir) {
                Ok(_) => return Self(dir),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create {dir:?}: {e}"),
            }
        }
    }

    fn state(&self) -> Vec<u8> {
        fs::read(self.0.join("state.json")).unwrap()
    }

    fn worker(&self) -> std::process::Child {
        Command::new(env!("CARGO_BIN_EXE_fleet-core"))
            .arg("step")
            .arg(&self.0)
            .arg(ACCOUNT)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn run(&self, input: &[u8]) -> Output {
        let mut child = self.worker();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    }

    // 在账本已打开后占住替换目标。文件覆盖目录在 Windows 和 Unix 上都会失败。
    fn fail_replace(&self, attempt: impl FnOnce()) {
        let state = self.0.join("state.json");
        let saved = self.0.join("prepared.json");
        let before = self.state();
        fs::rename(&state, &saved).unwrap();
        fs::create_dir(&state).unwrap();
        attempt();
        fs::remove_dir(&state).unwrap();
        fs::rename(saved, state).unwrap();
        assert_eq!(self.state(), before);

        // 确认第二帧已经生成领取快照，排除过期、解析错误等提前退出。
        let pending = fs::read(self.0.join("state.0.pending")).unwrap();
        let snapshot: Value = serde_json::from_slice(&pending).unwrap();
        assert_eq!(
            snapshot["accounts"][ACCOUNT]["pending"]["delivery"],
            json!({"issued":{"seq":2}})
        );
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn frame(seq: u64) -> Value {
    let row = include_str!("../fixtures/ui.jsonl").lines().next().unwrap();
    let mut frame = serde_json::from_str::<Value>(row).unwrap()["frame"].take();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    // 同一时钟刻度内发出的三帧也有递增且不晚于当前时间的采集时间。
    frame["captured_ms"] = json!(now.as_millis() as u64 - 3 + seq);
    frame["seq"] = json!(seq);
    frame
}

fn assert_silent_failure(output: &Output) {
    assert!(!output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
}

fn assert_bad_frame(input: &[u8], reason: &str) {
    let dir = Sandbox::new();
    let before = dir.state();
    let output = dir.run(input);
    assert_silent_failure(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(reason), "{stderr}");
    assert_eq!(dir.state(), before);
    let ledger = Ledger::open(&dir.0).unwrap();
    assert_eq!(ledger.next_sequence(ACCOUNT).unwrap(), 1);
}

#[test]
fn step_rejects_a_valid_frame_one_byte_over_limit() {
    let mut input = serde_json::to_vec(&frame(1)).unwrap();
    input.resize(65_536, b' ');
    input.push(b'\n');
    assert_bad_frame(&input, "bad frame length");
}

#[test]
fn step_rejects_valid_json_without_final_newline() {
    assert_bad_frame(&serde_json::to_vec(&frame(1)).unwrap(), "bad frame length");
}

#[test]
fn step_rejects_malformed_json_and_invalid_capture() {
    assert_bad_frame(b"{\n", "invalid capture");
    assert_bad_frame(b"{}\n", "invalid capture");
}

#[test]
fn failed_replace_emits_nothing_and_restart_can_issue_once() {
    let dir = Sandbox::new();
    let mut child = dir.worker();
    writeln!(child.stdin.as_mut().unwrap(), "{}", frame(1)).unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    let prepared: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        prepared["review"]["step"],
        json!({"prepared":"report_link"})
    );

    let second = format!("{}\n", frame(2));
    dir.fail_replace(|| {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(second.as_bytes())
            .unwrap();
        assert_silent_failure(&child.wait_with_output().unwrap());
    });

    let retry = |input: &str, seq: u64, expected: Value| {
        let output = dir.run(input.as_bytes());
        assert!(output.status.success(), "{output:?}");
        let row: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(row["seq"], seq);
        assert_eq!(row["review"]["step"], expected);
    };
    retry(&second, 2, json!({"issue":"report_link"}));
    retry(&format!("{}\n", frame(3)), 3, json!("await_evidence"));
}

#[test]
fn failed_replace_leaves_the_same_ledger_ready_to_retry() {
    let dir = Sandbox::new();
    let mut ledger = Ledger::open(&dir.0).unwrap();
    let submit =
        |ledger: &mut Ledger, input| ledger.step(ACCOUNT, serde_json::from_value(input).unwrap());
    assert!(matches!(
        submit(&mut ledger, frame(1)).unwrap(),
        Review::Reviewed {
            step: Step::Prepared(Advice::ReportLink),
            ..
        }
    ));
    let second = frame(2);
    dir.fail_replace(|| {
        submit(&mut ledger, second.clone()).unwrap_err();
        assert_eq!(ledger.next_sequence(ACCOUNT).unwrap(), 2);
    });
    assert!(matches!(
        submit(&mut ledger, second).unwrap(),
        Review::Reviewed {
            step: Step::Issue(Advice::ReportLink),
            ..
        }
    ));
    drop(ledger);
    let mut reopened = Ledger::open(&dir.0).unwrap();
    assert!(matches!(
        submit(&mut reopened, frame(3)).unwrap(),
        Review::Reviewed {
            step: Step::AwaitEvidence,
            ..
        }
    ));
}
