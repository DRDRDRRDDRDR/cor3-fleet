use fleet_core::{read_map, Dialogue, Ledger, MapReading, Observation};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};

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
        _ => return Err("usage: fleet-core init DIR | replay DIR INPUT.jsonl | replay-ui DIR ACCOUNT INPUT.jsonl".into()),
    }
    Ok(())
}
