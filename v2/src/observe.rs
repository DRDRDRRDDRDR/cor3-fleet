//! Single trusted route, dedicated diagnostic ledger, no action channel.
use fleet_core::ui::{Capture, Review};
use fleet_core::Ledger;
use serde_json::json;
use std::io::{self, BufRead, Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    extension: String,
    account: String,
}

pub fn native(origin: &str) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let root = exe
        .parent()
        .ok_or_else(|| io::Error::other("missing host directory"))?;
    let binding: Binding = serde_json::from_slice(&std::fs::read(root.join("observe.json"))?)
        .map_err(|_| io::Error::other("invalid binding"))?;
    if binding.extension.len() != 32
        || !binding
            .extension
            .bytes()
            .all(|b| (b'a'..=b'p').contains(&b))
        || origin != format!("chrome-extension://{}/", binding.extension)
    {
        return Err(io::Error::other("unexpected extension"));
    }
    run(root, &binding.account, true)
}

fn send(out: &mut impl Write, native: bool, message: serde_json::Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(&message)?;
    if native {
        out.write_all(&(bytes.len() as u32).to_ne_bytes())?;
    }
    out.write_all(&bytes)?;
    if !native {
        out.write_all(b"\n")?;
    }
    out.flush()
}

pub fn run(root: &Path, account: &str, native: bool) -> io::Result<()> {
    let mut ledger = Ledger::open_observer(root, account)?;
    let mut next = ledger.next_sequence(account)?;
    const MAX: u64 = (1 << 53) - 1;
    if next > MAX {
        return Err(io::Error::other("sequence exhausted"));
    }
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    send(
        &mut output,
        native,
        json!({"mode":"observe","account":account,"next":next}),
    )?;
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.fill_buf()?.is_empty() {
            return Ok(());
        }
        if native {
            let mut header = [0; 4];
            input.read_exact(&mut header)?;
            let size = u32::from_ne_bytes(header) as usize;
            if !(1..=65535).contains(&size) {
                return Err(io::Error::other("invalid size"));
            }
            line.resize(size, 0);
            input.read_exact(&mut line)?;
        } else {
            input.by_ref().take(65536).read_until(b'\n', &mut line)?;
        }
        if (!native && line.last() != Some(&b'\n')) || next > MAX {
            return Err(io::Error::other("invalid framing"));
        }
        let frame: Capture =
            serde_json::from_slice(&line).map_err(|_| io::Error::other("invalid capture"))?;
        if frame.seq != next {
            return Err(io::Error::other("unexpected sequence"));
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_millis() as u64;
        let Review::Reviewed {
            map_reading,
            dialogue_reading,
            ..
        } = ledger.review(account, now, frame)?
        else {
            return Err(io::Error::other("capture rejected"));
        };
        let seq = next;
        next = ledger.next_sequence(account)?;
        if next != seq + 1 {
            return Err(io::Error::other("capture not committed"));
        }
        send(
            &mut output,
            native,
            json!({"mode":"observe","seq":seq,"account":account,"map":map_reading,"dialogue":dialogue_reading}),
        )?;
    }
}
