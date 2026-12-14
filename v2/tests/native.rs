use fleet_core::Ledger;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn packet(frame: Value) -> Vec<u8> {
    let data = serde_json::to_vec(&frame).unwrap();
    let mut bytes = (data.len() as u32).to_ne_bytes().to_vec();
    bytes.extend(data);
    bytes
}

#[test]
fn native_binding_and_resume() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("observer-{stamp}"));
    fs::create_dir(&root).unwrap();
    let exe = root.join("host.exe");
    fs::copy(env!("CARGO_BIN_EXE_fleet-core"), &exe).unwrap();
    let extension = "a".repeat(32);
    fs::write(
        root.join("observe.json"),
        json!({"extension":extension,"account":"demo"}).to_string(),
    )
    .unwrap();
    Ledger::create(root.join("observe-demo")).unwrap();
    let invoke = |id: &str, input: &[u8], ok: bool| {
        let mut child = Command::new(&exe)
            .arg(format!("chrome-extension://{id}/"))
            .arg("--parent-window=0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let result = child.wait_with_output().unwrap();
        assert_eq!(
            result.status.success(),
            ok,
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut bytes = result.stdout.as_slice();
        let mut replies = Vec::<Value>::new();
        while !bytes.is_empty() {
            let mut header = [0; 4];
            bytes.read_exact(&mut header).unwrap();
            let n = u32::from_ne_bytes(header) as usize;
            replies.push(serde_json::from_slice(&bytes[..n]).unwrap());
            bytes = &bytes[n..];
        }
        replies
    };
    assert!(invoke(&"b".repeat(32), &[], false).is_empty());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let frame = |account: &str, seq: u64| {
        packet(
            json!({"seq":seq,"account":account,"captured_ms":now-100+u128::from(seq),"taskbar":{"count":0,"items":[]},"conversation":null}),
        )
    };
    let rows = invoke(
        &extension,
        &[frame("demo", 1), frame("demo", 2)].concat(),
        true,
    );
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["next"], 1);
    for (i, row) in rows.iter().enumerate().skip(1) {
        assert_eq!(
            row,
            &json!({"mode":"observe","seq":i,"account":"demo","map":"missing","dialogue":"missing"})
        );
    }
    for bad in [
        frame("other", 3),
        frame("demo", 4),
        65536u32.to_ne_bytes().to_vec(),
        vec![1, 0],
    ] {
        let rows = invoke(&extension, &bad, false);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["next"], 3);
    }
    assert_eq!(invoke(&extension, &[], true)[0]["next"], 3);
    println!("native committed=2 next=3 wrong_origin=blocked invalid_frames=4 eof=clean");
}
