//! Test-only transport. Start our own blank browser and talk only to its loopback port.
use serde_json::{json, Value};
use std::fs;
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};
use tungstenite::{client, Message, WebSocket};

struct Process {
    child: Child,
    profile: PathBuf,
}

impl Drop for Process {
    fn drop(&mut self) {
        let start = Instant::now();
        while matches!(self.child.try_wait(), Ok(None)) && start.elapsed().as_secs() < 5 {
            sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Err(err) = fs::remove_dir_all(&self.profile) {
            eprintln!("profile cleanup {:?}: {err}", self.profile);
        }
    }
}

pub struct Page {
    socket: WebSocket<TcpStream>,
    _process: Process,
    id: u64,
    session: Value,
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = self
            .socket
            .send(Message::text(r#"{"id":99999,"method":"Browser.close"}"#));
    }
}

impl Page {
    pub fn launch(profile: PathBuf) -> Self {
        let exe = std::env::var_os("FLEET_BROWSER").unwrap_or_else(|| {
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".into()
        });
        fs::create_dir(&profile).unwrap();
        let child = Command::new(exe)
            .args([
                "--headless",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--disable-extensions",
                "--disable-background-networking",
                "--host-resolver-rules=MAP * ~NOTFOUND",
                "--window-size=1000,800",
                "--remote-debugging-port=0",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut process = Process { child, profile };
        let start = Instant::now();
        let endpoint = process.profile.join("DevToolsActivePort");
        let (port, path) = loop {
            if let Ok(text) = fs::read_to_string(&endpoint) {
                let mut lines = text.lines();
                if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                    assert!(path.starts_with("/devtools/browser/"));
                    break (port.parse::<u16>().unwrap(), path.to_owned());
                }
            }
            assert!(
                process.child.try_wait().unwrap().is_none(),
                "browser exited during launch"
            );
            assert!(start.elapsed().as_secs() < 30, "browser startup timeout");
            sleep(Duration::from_millis(50));
        };
        let timeout = Duration::from_secs(10);
        let stream = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), timeout).unwrap();
        stream.set_read_timeout(Some(timeout)).unwrap();
        stream.set_write_timeout(Some(timeout)).unwrap();
        stream.set_nodelay(true).unwrap();
        let (socket, _) = client(format!("ws://127.0.0.1:{port}{path}"), stream).unwrap();
        let mut page = Self {
            socket,
            _process: process,
            id: 0,
            session: Value::Null,
        };
        let target = page.call("Target.createTarget", json!({"url":"about:blank"}));
        page.session = page.call(
            "Target.attachToTarget",
            json!({"targetId":target["targetId"],"flatten":true}),
        )["sessionId"]
            .take();
        assert!(page.session.is_string());
        page.call("Page.bringToFront", json!({}));
        assert_eq!(page.eval("location.href"), "about:blank");
        page.eval(concat!(
            include_str!("../../browser/capture.js"),
            "\n",
            include_str!("../../browser/guard.js"),
            "\n",
            include_str!("../../browser/watch.js"),
            "\n",
            include_str!("../../browser/flow.js")
        ));
        page
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let mut msg = json!({"id": self.id,"method":method,"params":params});
        if !self.session.is_null() && method != "SystemInfo.getProcessInfo" {
            msg["sessionId"] = self.session.clone();
        }
        self.socket.send(Message::text(msg.to_string())).unwrap();
        loop {
            let Message::Text(text) = self.socket.read().unwrap() else {
                continue;
            };
            let mut response: Value = serde_json::from_str(&text).unwrap();
            if response["id"] == self.id {
                assert!(response["error"].is_null(), "{method}: {response}");
                return response["result"].take();
            }
        }
    }

    pub fn eval(&mut self, source: &str) -> Value {
        let mut result = self.call(
            "Runtime.evaluate",
            json!({"expression":source,"returnByValue":true,"awaitPromise":true}),
        );
        assert!(result["exceptionDetails"].is_null(), "{result}");
        result["result"]["value"].take()
    }

    pub fn processes(&mut self) -> Vec<Value> {
        let result = self.call("SystemInfo.getProcessInfo", json!({}));
        let rows = result["processInfo"].as_array().unwrap();
        assert!(rows.iter().any(|p| p["id"] == self._process.child.id()));
        rows.clone()
    }
}
