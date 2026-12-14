mod support;
mod worker;

use fleet_core::{read_map, Ledger, MapReading};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use support::Page;
use worker::Worker;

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

fn scenario(
    page: &mut Page,
    root: &Path,
    account: &str,
    fault: &str,
    worker: Option<&Mutex<Worker>>,
) -> Vec<(u128, u128)> {
    let dir = root.join(format!("account-{account}"));
    page.eval(&format!("resetScene({})", json!(account)));
    let normal = fault == "normal";
    let mut durations = vec![];
    for seq in 1..=if normal { 6 } else { 3 } {
        let start = Instant::now();
        let frame = page.eval(&format!("observe({seq})"));
        assert_eq!(frame["account"], account);
        let dispatch = Instant::now();
        let mut result = match worker {
            Some(w) => w.lock().unwrap().step(account, &frame),
            None => step(&dir, account, &frame),
        };
        let dispatch_us = dispatch.elapsed().as_micros();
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
        durations.push((start.elapsed().as_micros(), dispatch_us));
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

fn read_only_flow(page: &mut Page, root: &Path) {
    let dir = root.join("observe-demo");
    Ledger::create(&dir).unwrap();
    let (mut worker, ready) = Worker::launch("observe", root, &["demo"]);
    assert_eq!(ready, json!({"mode":"observe","account":"demo","next":1}));
    page.eval(&format!("startPort({ready})"));
    for (seq, map) in [(1, "locked"), (2, "unlocked")] {
        let frame = page.eval("receiveFrame()");
        let reply = worker.send(&frame.to_string());
        assert_eq!(reply["seq"], seq);
        assert_eq!(reply["map"], map);
        assert!(reply.get("review").is_none() && reply.get("step").is_none());
        page.eval(&format!("answerFrame({reply})"));
        if seq == 1 {
            page.eval("document.querySelector('i').remove()");
        }
    }
    assert_eq!(
        page.eval("finishPort(false)"),
        json!({"sent":2,"errors":0,"clicks":0})
    );
    drop(worker);
    let (_worker, ready) = Worker::launch("observe", root, &["demo"]);
    assert_eq!(ready["next"], 3);
    for fault in ["action", "disconnect", "timeout", "misroute"] {
        let timeout = if fault == "timeout" { 100 } else { 5000 };
        page.eval(&format!("startPort({ready},{timeout})"));
        assert_eq!(page.eval("receiveFrame()")["seq"], 3);
        match fault {
            "action" => page.eval("answerFrame({account:'demo',seq:3,review:{step:{issue:'report_link'}}})"),
            "disconnect" => page.eval("answerFrame({error:'disconnect'})"),
            "misroute" => page.eval("answerFrame({mode:'observe',account:'other',seq:3,map:'locked',dialogue:'missing'})"),
            _ => Value::Null,
        };
        assert_eq!(
            page.eval("finishPort(true)"),
            json!({"sent":1,"errors":1,"clicks":0})
        );
        println!("observe {fault} stopped=true clicks=0");
    }
    let text = fs::read_to_string(dir.join("state.json")).unwrap();
    assert!(!text.contains("Did you check") && !text.contains("corrupt"));
    println!("observe committed=2 restart_next=3 action_rejected=true clicks=0");
}

fn observe_map_flow(page: &mut Page) {
    for fault in [
        "normal",
        "attribute",
        "baseline",
        "timeout",
        "transient",
        "chat-switch",
        "parent-lock",
        "parent-transient",
        "switch-back",
        "replace",
        "visibility",
        "pagehide",
        "disabled",
        "duplicate",
    ] {
        let result = page.eval(&format!("observeMapScene({})", json!(fault)));
        if fault == "parent-lock" {
            let bar = page.eval("fleetCapture({}, 1).taskbar");
            assert_eq!(read_map(&bar), MapReading::Conflicting);
        }
        let frames = result["frames"].as_array().unwrap();
        let expected = match fault {
            "normal" | "attribute" => json!(true),
            "baseline" => json!(false),
            _ => Value::Null,
        };
        assert_eq!(result["clicks"], 0);
        assert_eq!(result["timedOut"], fault == "timeout", "{fault} {result}");
        assert_eq!(result["unlockObserved"], expected, "{fault} {result}");
        let count = match fault {
            "normal" | "attribute" => 3,
            "transient" | "parent-transient" => 2,
            _ => 1,
        };
        assert_eq!(frames.len(), count, "{fault} {result}");
        assert_eq!(frames[0]["mapLocked"], fault != "baseline");
        for pair in frames.windows(2) {
            let ms = |frame: &Value| frame["captured_ms"].as_u64().unwrap();
            assert!(ms(&pair[1]) > ms(&pair[0]));
            assert_eq!(pair[1]["sameAccount"], true);
            assert_eq!(pair[1]["mapLocked"], false);
        }
        println!("observe_map {fault} frames={count} unlock={expected} clicks=0");
    }
}

fn watch_flow(pages: &mut [Page], root: &Path, ids: &[&str]) {
    let cases = ["normal", "stop", "pagehide", "misroute", "repeat"];
    let rounds: &[&str] = if pages.len() == 1 {
        &cases
    } else {
        &["normal", "mixed"]
    };
    for &round in rounds {
        let dir = root.join(format!("watch-{round}"));
        fs::create_dir(&dir).unwrap();
        for id in ids {
            Ledger::create(dir.join(format!("account-{id}"))).unwrap();
        }
        let (worker, ready) = Worker::start(&dir, ids);
        let worker = &Mutex::new(worker);
        let dir = dir.as_path();
        std::thread::scope(|scope| {
            for (i, (page, &id)) in pages.iter_mut().zip(ids).enumerate() {
                assert_eq!(ready["next"][id], 1);
                let fault = if round == "mixed" {
                    cases[i % cases.len()]
                } else {
                    round
                };
                scope.spawn(move || watch_lane(page, dir, id, fault, worker));
            }
        });
    }
}

fn watch_lane(page: &mut Page, dir: &Path, id: &str, fault: &str, worker: &Mutex<Worker>) {
    page.eval(&format!("startWatch({})", json!(id)));
    let normal = fault == "normal";
    let sent = if normal { 5 } else { 2 };
    for seq in 1..=sent {
        let frame = page.eval("receiveFrame()");
        assert_eq!(frame["seq"], seq);
        assert_eq!(frame["account"], id);
        let reply = worker.lock().unwrap().step(id, &frame);
        let review = &reply["review"];
        if seq == 2 {
            assert_eq!(review["step"], json!({"issue":"report_link"}));
        }
        if seq == 5 {
            assert_eq!(
                review["decision"],
                json!({"verified_unlock":{"before":4,"after":5}})
            );
        }
        let inject = if seq == 2 { fault } else { "none" };
        page.eval(&format!("answerFrame({reply},{})", json!(inject)));
    }
    let result = page.eval("finishWatch()");
    let bytes = fs::read(dir.join(format!("account-{id}/state.json"))).unwrap();
    let state: Value = serde_json::from_slice(&bytes).unwrap();
    let accounts = state["accounts"].as_object().unwrap();
    assert_eq!(accounts.len(), 1);
    let track = &accounts[id];
    if normal {
        assert_eq!(track["unlocked_at"], 5);
        assert!(track["pending"].is_null());
    } else {
        assert!(track["unlocked_at"].is_null());
        assert_eq!(track["pending"]["delivery"], json!({"issued":{"seq":2}}));
    }
    println!("watch {id} {fault} {result}");
    assert_eq!(
        result,
        json!({"sent":sent,"clicks":if normal {2} else {0},"errors":u8::from(fault == "misroute")})
    );
}

fn run_flow(count: usize) {
    const SCENES: [&str; 8] = [
        "normal",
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
    let names: Vec<_> = (0..count).map(|i| format!("demo-{i}")).collect();
    let ids: Vec<_> = names.iter().map(String::as_str).collect();
    if count == 1 {
        observe_map_flow(&mut pages[0]);
        read_only_flow(&mut pages[0], root);
    }
    watch_flow(&mut pages, root, &ids);
    for mode in ["restart", "fleet"] {
        let mode_start = Instant::now();
        let mut times = Vec::new();
        println!("mode={mode} instances={count}");
        for fault in SCENES {
            let dir = root.join(format!("{mode}-{fault}"));
            fs::create_dir(&dir).unwrap();
            for id in &ids {
                Ledger::create(dir.join(format!("account-{id}"))).unwrap();
            }
            let worker = (mode == "fleet").then(|| {
                let (worker, ready) = Worker::start(&dir, &ids);
                for &id in &ids {
                    assert_eq!(ready["next"][id], 1);
                }
                Mutex::new(worker)
            });
            let dir = dir.as_path();
            let worker = worker.as_ref();
            std::thread::scope(|scope| {
                let handles: Vec<_> = pages
                    .iter_mut()
                    .zip(&ids)
                    .map(|(page, &id)| scope.spawn(move || scenario(page, dir, id, fault, worker)))
                    .collect();
                for h in handles {
                    times.extend(h.join().unwrap());
                }
            });
        }
        assert_eq!(times.len(), count * 27);
        let p95 = (times.len() * 95).div_ceil(100) - 1;
        times.sort_unstable();
        let frame = times[p95].0;
        times.sort_unstable_by_key(|t| t.1);
        println!("mode={mode} instances={count} frames={} frame_p95_us={frame} dispatch_p95_us={} elapsed_ms={}",
                 times.len(), times[p95].1, mode_start.elapsed().as_millis());
    }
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
        let (sampled, bytes) = private_memory(&list);
        assert!(sampled >= count && sampled <= ids.len() && bytes > 0);
        // Ensure every browser root is still alive after the sample.
        for page in &mut pages {
            page.processes();
        }
        if sampled == ids.len() {
            println!("private_bytes={bytes} sampled={sampled}");
        } else {
            println!(
                "partial_private_bytes={bytes} sampled={sampled} missing={}",
                ids.len() - sampled
            );
        }
    }
    drop(pages);
    assert!(fs::read_dir(root).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("profile-")));
}

fn private_memory(list: &str) -> (usize, u64) {
    let cmd = format!(
        r#"
$ErrorActionPreference='Stop'
$sizes = @(foreach ($id in @({list})) {{
    try {{
        $p = Get-Process -Id $id
        $size = $p.PrivateMemorySize64
        if ($size -gt 0) {{ $size }}
    }} catch {{
        if ($_.FullyQualifiedErrorId -notlike 'NoProcessFoundForGivenId,*') {{ throw }}
    }}
}})
@($sizes.Count, [long]($sizes | Measure-Object -Sum).Sum) | ConvertTo-Json -Compress
"#
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &cmd])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[cfg(windows)]
#[test]
fn exited_process_is_missing_from_memory_sample() {
    let mut child = Command::new("cmd.exe")
        .args(["/d", "/c", "exit 0"])
        .spawn()
        .unwrap();
    let id = child.id();
    assert!(child.wait().unwrap().success());
    let (sampled, bytes) = private_memory(&format!("{},{id}", std::process::id()));
    assert_eq!(sampled, 1);
    assert!(bytes > 0);
}
