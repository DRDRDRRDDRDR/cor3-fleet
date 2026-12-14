//! One bounded event at a time. Routes come from the trusted collector, never the page.
use fleet_core::{ui::Capture, valid_account, Ledger};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, BufRead, Read, Write};
use std::path::Path;

const MAX_LINE: u64 = 65_536;
const MAX_SEQ: u64 = (1 << 53) - 1;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    route: String,
    frame: Capture,
}

type Lanes<'a> = BTreeMap<&'a str, Option<Ledger>>;

fn dispatch(lanes: &mut Lanes<'_>, bytes: &[u8]) -> Value {
    let Ok(Event { route, frame }) = serde_json::from_slice(bytes) else {
        return json!({"error":"invalid_event"});
    };
    let Some(lane) = lanes.get_mut(route.as_str()) else {
        return json!({"error":"unknown_route"});
    };
    let seq = frame.seq;
    if !(1..=MAX_SEQ).contains(&seq) {
        return json!({"error":"invalid_sequence"});
    }
    if let Some(ledger) = lane {
        match ledger.step(&route, frame) {
            Ok(review) => return json!({"account":route, "seq":seq, "review":review}),
            // Do not retry a failed commit on a later frame in this process.
            Err(_) => *lane = None,
        }
    }
    json!({"account":route,"seq":seq,"error":"lane_unavailable"})
}

pub fn run(root: &Path, accounts: &[OsString]) -> io::Result<()> {
    let mut lanes = Lanes::new();
    for arg in accounts {
        let id = arg.to_str().unwrap_or_default();
        if !valid_account(id) || lanes.insert(id, None).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid or repeated route",
            ));
        }
    }
    let mut next = BTreeMap::new();
    for (&id, lane) in &mut lanes {
        *lane = Ledger::open_lane(root, id).ok();
        let seq = lane
            .as_ref()
            .and_then(|l| l.next_sequence(id).ok())
            .filter(|n| *n <= MAX_SEQ);
        if seq.is_none() {
            *lane = None;
        }
        next.insert(id, seq);
    }
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    writeln!(output, "{}", json!({"next":next}))?;
    output.flush()?;
    if lanes.values().all(Option::is_none) {
        return Err(io::Error::other("no active lanes"));
    }
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if input
            .by_ref()
            .take(MAX_LINE)
            .read_until(b'\n', &mut bytes)?
            == 0
        {
            return Ok(());
        }
        let response = if bytes.last() == Some(&b'\n') {
            dispatch(&mut lanes, &bytes)
        } else {
            // Discard the entire tail, even if a suffix looks like a valid command.
            input.skip_until(b'\n')?;
            json!({"error":"bad_length"})
        };
        writeln!(output, "{response}")?;
        output.flush()?;
    }
}
