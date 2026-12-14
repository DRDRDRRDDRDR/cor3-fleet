use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

pub struct Worker {
    child: Child,
    reader: BufReader<ChildStdout>,
}

impl Worker {
    pub fn start(root: &Path, accounts: &[&str]) -> (Self, Value) {
        Self::launch("fleet", root, accounts)
    }

    pub fn launch(mode: &str, root: &Path, accounts: &[&str]) -> (Self, Value) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_fleet-core"))
            .arg(mode)
            .arg(root)
            .args(accounts)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let mut worker = Self { child, reader };
        let ready = worker.read();
        (worker, ready)
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        assert!(self.reader.read_line(&mut line).unwrap() > 0);
        serde_json::from_str(&line).unwrap()
    }

    pub fn send(&mut self, line: &str) -> Value {
        writeln!(self.child.stdin.as_mut().unwrap(), "{line}").unwrap();
        self.read()
    }

    pub fn step(&mut self, id: &str, frame: &Value) -> Value {
        let reply = self.send(&json!({"route":id,"frame":frame}).to_string());
        assert_eq!(reply["account"], id, "{reply}");
        assert_eq!(reply["seq"], frame["seq"]);
        reply
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
