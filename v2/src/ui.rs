//! 离线复核来自同一次界面采集的证据。只存归一化结果和采集时间。
use crate::{read_map, Decision, Dialogue, Ledger, MapReading, Observation, Step};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io;

pub(crate) const MAX_AGE_MS: u64 = 5_000;
const LINK_QUESTION: &str = "Did you check that link that was in the file?";
const LINK_REPLY: &str = "Yes, it leads to some sort of a server but seems to be corrupt";
const MAP_REPLY: &str = "I'll take a look and see what I can find.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    account: String,
    pub seq: u64,
    captured_ms: u64,
    taskbar: Value,
    conversation: Option<Conversation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Conversation {
    contact: String,
    foreground: bool,
    last_incoming: String,
    replies: Vec<Reply>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    component: String,
    visible: bool,
    enabled: bool,
    text: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogueReading {
    Missing,
    Background,
    OtherContact,
    Ambiguous,
    Unavailable,
    UnknownOption,
    ContextMismatch,
    Matched(Dialogue),
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn dialogue(chat: Option<&Conversation>) -> DialogueReading {
    use DialogueReading::*;
    let Some(chat) = chat else { return Missing };
    if !chat.foreground {
        return Background;
    }
    if chat.contact.trim() != "Aurana" {
        return OtherContact;
    }
    let reply = match chat.replies.as_slice() {
        [] => return Missing,
        [reply] => reply,
        _ => return Ambiguous,
    };
    if !reply.visible || !reply.enabled || reply.component != "ChamferedButton" {
        return Unavailable;
    }
    let incoming = words(&chat.last_incoming);
    match words(&reply.text).as_str() {
        LINK_REPLY if incoming == LINK_QUESTION => Matched(Dialogue::LinkOption),
        MAP_REPLY
            if incoming.contains("I'm adding a NETWORK MAP to your system.")
                && incoming.contains("RM7-E1L2CT") =>
        {
            Matched(Dialogue::MapOption)
        }
        LINK_REPLY | MAP_REPLY => ContextMismatch,
        _ => UnknownOption,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case", tag = "status")]
pub enum Review {
    WrongAccount,
    InvalidTime,
    Expired,
    Reviewed {
        map_reading: MapReading,
        dialogue_reading: DialogueReading,
        decision: Decision,
        step: Step,
    },
}

impl Ledger {
    /// 期望账号和接收时间由采集端提供，离线回放使用记录的接收时间。
    pub fn review(
        &mut self,
        expected: &str,
        received_ms: u64,
        frame: Capture,
    ) -> io::Result<Review> {
        self.check_capture(expected, received_ms, frame, false)
    }

    /// 本机采集入口使用系统时钟，回放文件没有领取点击的权限。
    pub fn step(&mut self, expected: &str, frame: Capture) -> io::Result<Review> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_millis() as u64;
        self.check_capture(expected, now, frame, true)
    }

    fn check_capture(
        &mut self,
        expected: &str,
        received_ms: u64,
        frame: Capture,
        execute: bool,
    ) -> io::Result<Review> {
        if frame.account != expected {
            return Ok(Review::WrongAccount);
        }
        if frame.captured_ms == 0 || received_ms < frame.captured_ms {
            return Ok(Review::InvalidTime);
        }
        if received_ms - frame.captured_ms > MAX_AGE_MS {
            return Ok(Review::Expired);
        }
        let map_reading = read_map(&frame.taskbar);
        let dialogue_reading = dialogue(frame.conversation.as_ref());
        let obs = Observation {
            account: frame.account,
            seq: frame.seq,
            map_locked: map_reading.locked(),
            aurana: match dialogue_reading {
                DialogueReading::Matched(option) => Some(option),
                _ => None,
            },
        };
        let (decision, step) = self.store(
            &obs,
            Some(frame.captured_ms),
            execute.then_some(received_ms),
        )?;
        Ok(Review::Reviewed {
            map_reading,
            dialogue_reading,
            decision,
            step,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Advice::ReportLink;

    #[test]
    fn both_captures_must_be_fresh_at_receipt_even_after_restart() {
        let row = include_str!("../fixtures/ui.jsonl").lines().next().unwrap();
        let mut frame: Value = serde_json::from_str::<Value>(row).unwrap()["frame"].take();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::create_dir_all(&root).unwrap();
        for age in [5000, 5001, 60_000] {
            let dir = root.join(format!("pair-{}-{stamp}-{age}", std::process::id()));
            drop(Ledger::create(&dir).unwrap());
            let mut submit = |seq: u64, captured: u64, now: u64| {
                frame["seq"] = seq.into();
                frame["captured_ms"] = captured.into();
                let capture = serde_json::from_value(frame.clone()).unwrap();
                let review = Ledger::open(&dir)
                    .unwrap()
                    .check_capture("demo-ui", now, capture, true)
                    .unwrap();
                match review {
                    Review::Reviewed { step, .. } => step,
                    other => panic!("unexpected review: {other:?}"),
                }
            };
            assert_eq!(submit(1, 10_000, 10_000), Step::Prepared(ReportLink));
            let now = 10_000 + age;
            let next = submit(2, now - 100, now);
            if age == 5000 {
                assert_eq!(next, Step::Issue(ReportLink));
            } else {
                assert_eq!(next, Step::Prepared(ReportLink));
                assert_eq!(submit(3, now, now), Step::Issue(ReportLink));
            }
            assert_eq!(submit(4, now + 60_000, now + 60_000), Step::AwaitEvidence);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}
