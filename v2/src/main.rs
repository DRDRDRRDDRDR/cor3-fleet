mod fleet;
mod observe;

use fleet_core::{read_map, Dialogue, Ledger, MapReading, Observation};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordedCapture {
    received_ms: u64,
    frame: fleet_core::ui::Capture,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    account: String,
    seq: u64,
    taskbar: Value,
    aurana: Option<Dialogue>,
}

// 两种格式互斥，避免上游预填的布尔值覆盖任务栏中的矛盾证据。
#[derive(Deserialize)]
#[serde(untagged)]
enum Input {
    Frame(Frame),
    Normalized(Observation),
}

impl Input {
    fn normalize(self) -> (Observation, Option<MapReading>) {
        match self {
            Self::Normalized(obs) => (obs, None),
            Self::Frame(frame) => {
                let reading = read_map(&frame.taskbar);
                (
                    Observation {
                        account: frame.account,
                        seq: frame.seq,
                        map_locked: reading.locked(),
                        aurana: frame.aurana,
                    },
                    Some(reading),
                )
            }
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [origin, rest @ ..] if origin.to_str().is_some_and(|s| s.starts_with("chrome-extension://")) && rest.len() <= 1 => {
            observe::native(origin.to_str().unwrap())?;
        }
        [cmd, dir] if cmd == "init" => {
            Ledger::create(dir)?;
        }
        [cmd, dir, input] if cmd == "replay" => {
            let mut ledger = Ledger::open(dir)?;
            let mut out = io::stdout().lock();
            for (index, line) in BufReader::new(File::open(input)?).lines().enumerate() {
                let input: Input = serde_json::from_str(&line?)
                    .map_err(|_| format!("invalid observation on line {}", index + 1))?;
                let (obs, reading) = input.normalize();
                let decision = ledger.ingest(&obs)?;
                let result = json!({"account": obs.account, "seq": obs.seq, "map_reading":reading, "decision": decision});
                writeln!(out, "{result}")?;
            }
        }
        [cmd, dir, expected, input] if cmd == "replay-ui" => {
            let expected = expected.to_str().ok_or("invalid account")?;
            let mut ledger = Ledger::open(dir)?;
            let mut out = io::stdout().lock();
            for (index, line) in BufReader::new(File::open(input)?).lines().enumerate() {
                let row: RecordedCapture = serde_json::from_str(&line?)
                    .map_err(|_| format!("invalid capture on line {}", index + 1))?;
                let seq = row.frame.seq;
                let review = ledger.review(expected, row.received_ms, row.frame)?;
                writeln!(out, "{}", json!({"seq":seq, "review":review}))?;
            }
        }
        [cmd, root, expected] if cmd == "observe" => {
            observe::run(root.as_ref(), expected.to_str().ok_or("invalid account")?,false)?;
        }
        [cmd, dir, expected] if cmd == "step" => {
            let expected = expected.to_str().ok_or("invalid account")?;
            let mut ledger = Ledger::open(dir)?;
            let mut input = io::stdin().lock();
            let mut out = io::stdout().lock();
            loop {
                let mut line = String::new();
                if input.by_ref().take(65537).read_line(&mut line)? == 0 {
                    break;
                }
                if line.len() > 65536 || !line.ends_with('\n') {
                    return Err("bad frame length".into());
                }
                let frame: fleet_core::ui::Capture =
                    serde_json::from_str(&line).map_err(|_| "invalid capture")?;
                let seq = frame.seq;
                let review = ledger.step(expected, frame)?;
                let result = json!({"account":expected, "seq":seq, "review":review});
                writeln!(out, "{result}")?;
                out.flush()?;
            }
        }
        [cmd, root, accounts @ ..] if cmd == "fleet" && !accounts.is_empty() => {
            fleet::run(root.as_ref(), accounts)?;
        }
        _ => return Err("usage: fleet-core init DIR | replay DIR INPUT.jsonl | replay-ui DIR ACCOUNT INPUT.jsonl | observe ROOT ACCOUNT | step DIR ACCOUNT | fleet ROOT ACCOUNT...".into()),
    }
    Ok(())
}
