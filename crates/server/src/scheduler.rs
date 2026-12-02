//! 定时调度器：不依赖模型，按固定间隔给每个自动运行的账号下发任务。
//!
//! 这是"自动刷"的执行器。总管（planner）负责动脑子决定做什么，
//! 调度器负责在没人管的时候保证基础循环一直转：
//! 读状态、保活、让扩展接单解任务、刷新市场、卖货、收远征。
//!
//! 设计上刻意简单：没有 cron 表达式，只有"每隔多少秒一次"。
//! 每条任务用 `账号-工作流-时间槽` 作 id，天然幂等，重复 tick 不会重复下发。

use std::sync::Arc;

use cor3_common::{Action, Task, TaskKind};

use crate::AppState;

/// 一条周期性工作流。
pub struct Job {
    /// 短名，进任务 id，只能用小写和连字符。
    pub name: &'static str,
    /// 间隔秒数。
    pub every_secs: i64,
    pub kind: TaskKind,
    pub actions: Vec<Action>,
    /// 这条工作流要等上一条跑完多久才允许再发，避免堆任务。
    pub min_gap_secs: i64,
}

/// 默认计划。改这里就能调节奏，不用改代码别处。
pub fn default_jobs() -> Vec<Job> {
    vec![
        // 每 10 分钟读一次余额与名望，留一张截图。纯只读。
        Job {
            name: "monitor",
            every_secs: 600,
            kind: TaskKind::Observe,
            actions: vec![
                Action::ObserveStatus,
                Action::ObserveShot {
                    tag: Some("periodic".into()),
                },
            ],
            min_gap_secs: 240,
        },
        // 每 15 分钟保活，防挂机被踢下线。
        Job {
            name: "keep-alive",
            every_secs: 900,
            kind: TaskKind::Daily,
            actions: vec![Action::ExtTrigger {
                kind: "keep_alive".into(),
            }],
            min_gap_secs: 300,
        },
        // 每 30 分钟让扩展跑一轮：读市场、接单、解任务。
        // 这一步是收益的主体。
        Job {
            name: "auto-jobs",
            every_secs: 1800,
            kind: TaskKind::Daily,
            actions: vec![
                Action::ExtTrigger {
                    kind: "auto_jobs".into(),
                },
                Action::Wait { ms: 8000 },
                Action::ObserveStatus,
            ],
            min_gap_secs: 900,
        },
        // 每 2 小时刷新四个市场的数据，供扩展选任务用。
        Job {
            name: "refresh-markets",
            every_secs: 7200,
            kind: TaskKind::Market,
            actions: vec![
                Action::ExtTrigger {
                    kind: "refresh_markets".into(),
                },
                Action::Wait { ms: 20000 },
            ],
            min_gap_secs: 3600,
        },
        // 每 2 小时收一次远征和佣兵。
        Job {
            name: "collect-all",
            every_secs: 7200,
            kind: TaskKind::Daily,
            actions: vec![
                Action::ExtTrigger {
                    kind: "collect_all".into(),
                },
                Action::Wait { ms: 6000 },
            ],
            min_gap_secs: 1800,
        },
        // 每 6 小时卖一次值钱物品。
        Job {
            name: "valuable-seller",
            every_secs: 21600,
            kind: TaskKind::Market,
            actions: vec![
                Action::ExtTrigger {
                    kind: "valuable_seller".into(),
                },
                Action::Wait { ms: 30000 },
            ],
            min_gap_secs: 7200,
        },
    ]
}

/// 跑一轮调度。返回本轮新下发的任务数。
///
/// 只在账号 `mode=automation`、未冻结、未 blocked 时下发。
/// 同一账号同一时刻只保留一个未完成任务，避免把浏览器排队堵死。
pub fn tick(st: &Arc<AppState>, now: i64) -> usize {
    tick_with(st, now, &default_jobs())
}

pub fn tick_with(st: &Arc<AppState>, now: i64, jobs: &[Job]) -> usize {
    // 先回收卡住的任务，否则一个断线的任务会把账号永久堵住
    let reaped = st.store.reap_stuck(now, 900);
    if reaped > 0 {
        tracing::warn!(count = reaped, "回收了超时任务");
    }

    let mut created = 0;

    // 账号快照：只挑真正该干活的那几个
    let mut targets: Vec<String> = Vec::new();
    for a in st.store.all_accounts() {
        if a.read_only {
            continue;
        }
        if a.mode != "automation" {
            continue;
        }
        if a.state == "blocked" {
            continue;
        }
        targets.push(a.alias);
    }
    targets.sort();

    let existing: Vec<String> = st
        .store
        .tasks()
        .iter()
        .map(|t| t.task.id.clone())
        .collect();

    for job in jobs {
        let slot = now / job.every_secs.max(1);
        for alias in &targets {
            let id = format!("{alias}-{}-{slot}", job.name);
            if existing.iter().any(|x| x == &id) {
                continue;
            }
            // 该账号还有没跑完的任务，这一轮跳过，下轮再说
            if st.store.has_pending_for(alias) {
                continue;
            }
            // 距离上一条同类任务太近也跳过
            if let Some(last) = st
                .store
                .tasks()
                .iter()
                .filter(|t| t.task.account == *alias && t.task.id.contains(job.name))
                .map(|t| t.created_at)
                .max()
            {
                if now - last < job.min_gap_secs {
                    continue;
                }
            }

            let task = Task {
                id: id.clone(),
                request_key: id.clone(),
                account: alias.clone(),
                kind: job.kind.clone(),
                actions: job.actions.clone(),
                expect: None,
                max_actions: 20,
            };
            st.store.enqueue(task, now);
            created += 1;
        }
    }
    created
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_plan_has_no_refresh_actions() {
        for j in default_jobs() {
            for a in &j.actions {
                match a {
                    // 调度器只允许触发白名单里的扩展工作流
                    Action::ExtTrigger { kind } => {
                        assert!(Action::EXT_TRIGGERS.contains(&kind.as_str()))
                    }
                    Action::ObserveStatus | Action::ObserveShot { .. } | Action::Wait { .. } => {}
                    other => panic!("调度器不该下发 {}", other.name()),
                }
            }
        }
    }
}
