//! 本地决策。只有新观测推动状态，时间流逝和执行回执都不触发重试。
mod disk;
mod step;
pub use step::{Delivery, Pending, Step};
mod taskbar;
pub mod ui;
pub use disk::{valid_account, Ledger};
pub use taskbar::{read_map, MapReading};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialogue {
    ChrisOption,
    LinkOption,
    MapOption,
}

/// 每个账号独立的采集序号。缺失读数必须传 null 或省略。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub account: String,
    pub seq: u64,
    pub map_locked: Option<bool>,
    pub aurana: Option<Dialogue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Advice {
    DiscussChris,
    ReportLink,
    AcknowledgeMap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Suggest(Advice),
    MissingMap,
    MissingDialogue,
    AwaitChange,
    Stale,
    Duplicate,
    ConflictingSequence,
    StaleCapture,
    Regressed,
    AlreadyUnlocked,
    VerifiedUnlock { before: u64, after: u64 },
}

/// 只保留最新输入、首次建议的序号和解锁前后证据。与截图、长文本分开。
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Track {
    latest: Option<Observation>,
    discussed_at: Option<u64>,
    reported_at: Option<u64>,
    locked_at: Option<u64>,
    unlocked_at: Option<u64>,
    // 缺省时保持早期 v1 快照的序列化形式和校验值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acknowledged_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    captured_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<Pending>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    live: bool,
}

impl Track {
    fn advance(&mut self, obs: &Observation) -> Decision {
        if let Some(last) = &self.latest {
            if obs.seq < last.seq {
                return Decision::Stale;
            }
            if obs.seq == last.seq {
                return if obs == last {
                    Decision::Duplicate
                } else {
                    Decision::ConflictingSequence
                };
            }
        }
        self.latest = Some(obs.clone());
        match obs.map_locked {
            None => return Decision::MissingMap,
            Some(false) => {
                if self.unlocked_at.is_some() {
                    return Decision::AlreadyUnlocked;
                }
                self.unlocked_at = Some(obs.seq);
                return match self.locked_at {
                    Some(before) => Decision::VerifiedUnlock {
                        before,
                        after: obs.seq,
                    },
                    None => Decision::AlreadyUnlocked,
                };
            }
            Some(true) if self.unlocked_at.is_some() => return Decision::Regressed,
            Some(true) => self.locked_at = Some(obs.seq),
        }

        // 最后一句确认与解锁是两次独立观测，余额变化不参与判断。
        match obs.aurana {
            None => Decision::MissingDialogue,
            Some(Dialogue::ChrisOption | Dialogue::LinkOption)
                if self.acknowledged_at.is_some() =>
            {
                Decision::Regressed
            }
            Some(Dialogue::ChrisOption) if self.reported_at.is_some() => Decision::Regressed,
            Some(Dialogue::ChrisOption) if self.discussed_at.is_none() => {
                self.discussed_at = Some(obs.seq);
                Decision::Suggest(Advice::DiscussChris)
            }
            Some(Dialogue::LinkOption) if self.reported_at.is_none() => {
                self.reported_at = Some(obs.seq);
                Decision::Suggest(Advice::ReportLink)
            }
            Some(Dialogue::MapOption) if self.acknowledged_at.is_none() => {
                self.acknowledged_at = Some(obs.seq);
                Decision::Suggest(Advice::AcknowledgeMap)
            }
            _ => Decision::AwaitChange,
        }
    }
}
