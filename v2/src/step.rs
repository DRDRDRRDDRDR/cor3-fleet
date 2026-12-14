use crate::{Advice, Decision, Dialogue, Observation, Track};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Prepared,
    Issued { seq: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pending {
    pub action: Advice,
    pub prepared_at: u64,
    pub delivery: Delivery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Observe,
    Prepared(Advice),
    Issue(Advice),
    AwaitEvidence,
    UnlockObserved,
}

impl Track {
    /// 同一次快照提交中完成登记、领取或核销。只有后续独立读数可以核销。
    pub(crate) fn reconcile(&mut self, obs: &Observation, verdict: Decision, now: u64) -> Step {
        if matches!(
            verdict,
            Decision::VerifiedUnlock { .. } | Decision::AlreadyUnlocked
        ) {
            self.pending = None;
            return Step::UnlockObserved;
        }
        if let Decision::Suggest(action) = verdict {
            self.pending = Some(Pending {
                action,
                prepared_at: obs.seq,
                delivery: Delivery::Prepared,
            });
            return Step::Prepared(action);
        }
        let Some(pending) = &mut self.pending else {
            return Step::Observe;
        };
        if pending.delivery != Delivery::Prepared
            || verdict != Decision::AwaitChange
            || obs.map_locked != Some(true)
            || obs.seq <= pending.prepared_at
        {
            return Step::AwaitEvidence;
        }
        if !matches!(
            (pending.action, obs.aurana),
            (Advice::ReportLink, Some(Dialogue::LinkOption))
                | (Advice::AcknowledgeMap, Some(Dialogue::MapOption))
        ) {
            return Step::AwaitEvidence;
        }
        // A consecutive sequence ties the previous capture time to this preparation.
        let fresh = self
            .captured_ms
            .and_then(|previous| now.checked_sub(previous))
            .is_some_and(|age| age <= crate::ui::MAX_AGE_MS);
        if pending.prepared_at.checked_add(1) != Some(obs.seq) || !fresh {
            pending.prepared_at = obs.seq;
            return Step::Prepared(pending.action);
        }
        pending.delivery = Delivery::Issued { seq: obs.seq };
        Step::Issue(pending.action)
    }
}
