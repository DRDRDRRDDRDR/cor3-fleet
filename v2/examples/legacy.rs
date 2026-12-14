//! 旧快照只作历史统计。只解析分类需要的字段，输出汇总。
use fleet_core::read_map;
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashMap, fs::File, io::BufReader};

#[derive(Deserialize)]
struct Snapshot {
    tasks: HashMap<String, Row>,
}

#[derive(Deserialize)]
struct Row {
    state: String,
    task: Task,
    result: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Task {
    kind: String,
    actions: Vec<Action>,
}

#[derive(Deserialize)]
struct Action {
    #[serde(rename = "do")]
    op: String,
    name: Option<String>,
}

fn summarize(snapshot: &Snapshot) -> serde_json::Value {
    let mut done = 0;
    let mut diagnostics = 0;
    let mut truncated = 0;
    let mut locked = 0;
    let mut unlocked = 0;
    let mut unknown = 0;
    for row in snapshot.tasks.values() {
        if let Some(bar) = row.result.as_ref().and_then(|v| v.get("taskbar")) {
            match read_map(bar).locked() {
                Some(true) => locked += 1,
                Some(false) => unlocked += 1,
                None => unknown += 1,
            }
        }
        if row.task.kind != "mainline" || row.state != "done" {
            continue;
        }
        done += 1;
        if matches!(row.task.actions.as_slice(), [a] if a.op == "playbook" &&
            matches!(a.name.as_deref(), Some("mainline-status" | "mainline-diagnose")))
        {
            diagnostics += 1;
        }
        if row
            .result
            .as_ref()
            .and_then(|v| v.get("truncated"))
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            truncated += 1;
        }
    }
    json!({"retained":snapshot.tasks.len(), "mainline_done":done, "single_diagnostic":diagnostics,
        "other_done":done-diagnostics,"truncated_done":truncated, "verified_unlocks":null,
        "taskbars":{"locked":locked,"unlocked":unlocked,"unknown":unknown}})
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: legacy SNAPSHOT.json")?;
    let snapshot = serde_json::from_reader(BufReader::new(File::open(path)?))
        .map_err(|_| "invalid legacy snapshot")?;
    println!("{}", summarize(&snapshot));
    Ok(())
}
