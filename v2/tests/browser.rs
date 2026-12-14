mod support;

use fleet_core::Ledger;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use support::Page;

// Restart between frames, including immediately after each issue.
fn step(dir: &Path, account: &str, frame: &Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fleet-core"))
        .arg("step")
        .arg(dir)
        .arg(account)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{frame}").unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    let reply: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(reply["account"], account);
    assert_eq!(reply["seq"], frame["seq"]);
    reply
}

fn scenario(page: &mut Page, root: &Path, account: &str, fault: &str) -> Vec<u128> {
    let dir = root.join(format!("{account}-{fault}"));
    drop(Ledger::create(&dir).unwrap());
    page.eval(&format!("resetScene({})", json!(account)));
    let normal = fault == "normal";
    let mut durations = vec![];
    for seq in 1..=if normal { 6 } else { 3 } {
        let start = Instant::now();
        let frame = page.eval(&format!("observe({seq})"));
        assert_eq!(frame["account"], account);
        let mut result = step(&dir, account, &frame);
        let review = &result["review"];
        let expected = match seq {
            1 => json!({"prepared":"report_link"}),
            2 => json!({"issue":"report_link"}),
            3 if !normal => json!("await_evidence"),
            3 => json!({"prepared":"acknowledge_map"}),
            4 => json!({"issue":"acknowledge_map"}),
            5 => {
                assert_eq!(
                    review["decision"],
                    json!({"verified_unlock":{"before":4,"after":5}})
                );
                json!("unlock_observed")
            }
            6 => {
                assert_eq!(review["decision"], "already_unlocked");
                json!("unlock_observed")
            }
            _ => unreachable!(),
        };
        assert_eq!(review["step"], expected, "{result}");
        if seq == 2 && fault == "misroute" {
            result["account"] = json!("other");
        }
        let inject = if seq == 2 { fault } else { "none" };
        let receipt = page.eval(&format!("deliver({result},{})", json!(inject)));
        let clicks = if normal { (seq / 2).min(2) } else { 0 };
        assert_eq!(
            receipt,
            json!({"clicked":normal && matches!(seq,2|4),"clicks":clicks,"replay":false}),
            "{account} {fault} seq={seq}"
        );
        durations.push(start.elapsed().as_micros());
    }
    let bytes = fs::read(dir.join("state.json")).unwrap();
    let state: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(state["accounts"].as_object().unwrap().len(), 1);
    let track = &state["accounts"][account];
    if normal {
        assert_eq!(track["unlocked_at"], 5);
        assert!(track["pending"].is_null());
        println!("{account} {fault} clicks=2 verified_unlocks=1");
    } else {
        assert_eq!(track["pending"]["delivery"], json!({"issued":{"seq":2}}));
        assert!(track["unlocked_at"].is_null());
        println!("{account} {fault} clicks=0 verified_unlocks=0");
    }
    durations
}

#[test]
#[ignore = "launches separate local headless Chromium profiles"]
fn local_flow() {
    run_flow(1);
}

#[test]
#[ignore = "launches six local headless Chromium profiles"]
fn six_profiles() {
    run_flow(6);
}

#[test]
#[ignore = "launches eight local headless Chromium profiles"]
fn eight_profiles() {
    run_flow(8);
}

fn run_flow(count: usize) {
    const FAULTS: [&str; 7] = [
        "switch",
        "replace",
        "misroute",
        "visibility",
        "pagehide",
        "superseded",
        "expired",
    ];
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("target/flow-{}-{stamp}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let start = Instant::now();
    let mut pages = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..count)
            .map(|i| {
                let profile = root.join(format!("profile-{i}"));
                scope.spawn(move || Page::launch(profile))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    println!(
        "instances={count} startup_ms={} root={}",
        start.elapsed().as_millis(),
        root.display()
    );
    let root = root.as_path();
    let mut times = std::thread::scope(|scope| {
        let handles: Vec<_> = pages
            .iter_mut()
            .enumerate()
            .map(|(i, page)| {
                scope.spawn(move || {
                    let account = format!("demo-{i}");
                    std::iter::once("normal")
                        .chain(FAULTS)
                        .flat_map(|fault| scenario(page, root, &account, fault))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    times.sort_unstable();
    assert_eq!(times.len(), count * (6 + 3 * FAULTS.len()));
    let elapsed = start.elapsed();
    let rows: Vec<_> = pages.iter_mut().flat_map(Page::processes).collect();
    let cpu: f64 = rows.iter().map(|p| p["cpuTime"].as_f64().unwrap()).sum();
    let ids: std::collections::BTreeSet<_> =
        rows.iter().map(|p| p["id"].as_u64().unwrap()).collect();
    assert_eq!(rows.len(), ids.len());
    println!(
        "browser_processes={} cumulative_cpu_seconds={cpu:.3}",
        ids.len()
    );
    if cfg!(windows) {
        let list = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
        let cmd = format!("$ErrorActionPreference='Stop'\n(Get-Process -Id {list} | Measure-Object PrivateMemorySize64 -Sum).Sum");
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &cmd])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let bytes = String::from_utf8(output.stdout)
            .unwrap()
            .trim()
            .parse::<u64>()
            .unwrap();
        assert!(bytes > 0);
        println!("private_bytes={bytes}");
    }
    drop(pages);
    assert!(fs::read_dir(root).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("profile-")));
    println!(
        "frames={} frame_p95_us={} elapsed_ms={}",
        times.len(),
        times[(times.len() * 95).div_ceil(100) - 1],
        elapsed.as_millis()
    );
}
