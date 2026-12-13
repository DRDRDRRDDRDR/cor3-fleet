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
use serde_json::{json, Value};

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
    /// 这条任务跑完应该看到什么。写法和总管那套一样（`{"anyOf":[…]}`），
    /// 落库时由 `eval_expect` 拿前后读数比一遍，结果写进 `result.expectMet`。
    ///
    /// 只给「动作里真能读到数」的工作流写。调度器是收益主体（一天几百条任务），
    /// 但它们以前清一色 `expect: None`，于是概览里的「expect 采纳」永远是 0——
    /// 那个 0 看起来像「模型不听话」，实际是这些任务压根不是模型建的。
    ///
    /// 反过来，给读不到数的工作流硬塞一条预期，就是造一批永远 `met: null` 的假判定：
    /// 既不会告警（判不出来不计数），又把采纳率抬上去，让人误以为这套判定在工作。
    /// 判定能不能成立，取决于动作里有没有 `observe_status`，不取决于想不想看。
    pub expect: Option<Value>,
}

/// 默认计划。改这里就能调节奏，不用改代码别处。
///
/// ## 2026-12-09 按用户要求大幅缩减
///
/// 用户原话：**「不要在任何支线任务上浪费时间」**、**「进度的推进按照网上剧情
/// 作为判断依据而不是 cr 点」**。
///
/// 原来这里有六条，其中四条是纯刷收益的支线：
/// `valuable-seller`（卖贵重物品）、`collect-all`（收远征佣兵）、
/// `refresh-markets`（刷市场）、`auto-jobs`（扩展接单解任务）。
///
/// 它们的问题不是没用，而是**会把账号占住**：一条 `auto-jobs` 跑 9 秒，
/// 期间同一账号接不了主线任务（`claim_for_node` 同一账号最多一个 running）。
/// 六个号每 30 分钟被这些工作流轮一遍，主线永远抢不到空档。
///
/// 现在只留两条：
/// - `keep-alive`：防挂机被踢。这是基础设施，不做主线也必须有。
/// - `monitor`：纯只读读数 + 截图。给总管和人工提供「剧情到哪了」的证据。
///
/// **主线派活交给总管**（`planner`），因为主线需要看剧情状态做判断，
/// 不是「每 N 秒发一次固定动作」能表达的。
///
/// 如果哪天真的要刷钱（比如主线明确卡在缺装备），
/// 用 `COR3_SCHEDULER_INCLUDE_SIDE` 把支线加回来，见下方 `side_jobs()`。
pub fn default_jobs() -> Vec<Job> {
    let mut jobs = vec![
        // 每 15 分钟保活，防挂机被踢下线。
        //
        // 不带 expect：保活的成功标准是「没被踢」，不是余额涨。
        // 它连 `observe_status` 都没有（161 条回执零 `credits`），写预期只能写出一条
        // 永远判不出来的东西；而「被踢下线」本来就表现为任务 `unknown`，空转告警会管。
        Job {
            name: "keep-alive",
            every_secs: 900,
            kind: TaskKind::Daily,
            actions: vec![Action::ExtTrigger {
                kind: "keep_alive".into(),
            }],
            min_gap_secs: 240,
            expect: None,
        },
        // 每 10 分钟读一次余额与名望，留一张截图。纯只读。
        //
        // 不带 expect：它自己就是读数的那一步，判「余额有没有涨」等于拿这次读数和
        // 上次读数比，只能得出「这十分钟没人动账」——那不是预期，是同义反复。
        //
        // ## 2026-12-12 改：10 分钟 → 60 分钟
        //
        // 实测数据：`observe` 工作流跑了 **224 次**（成功 194），
        // 而 `mainline` 只有 103 次。**观察占的流量是主线的两倍。**
        //
        // 而每一次观察都只是「读余额 + 截图」，不推进任何东西。
        // 它挤占的是节点上唯一的执行槽位 —— 六个号共用两台节点、
        // 每台节点串行跑任务，一条 monitor 占住槽位的每一秒，
        // 主线任务就在队列里等着。
        //
        // 10 分钟一次的频率来自「想知道号还活着」，而那个需求
        // `keep-alive` 已经覆盖了（它每 15 分钟一次，专门防挂机被踢）。
        // 余额变化是给人看的，一小时一次完全够。
        //
        // 判据是**槽位时间该花在哪**：主线推进一次 = 一格进度，
        // 观察一次 = 零格。前者优先。
        Job {
            name: "monitor",
            every_secs: 3600,
            kind: TaskKind::Observe,
            actions: vec![
                Action::ObserveStatus,
                Action::ObserveShot {
                    tag: Some("periodic".into()),
                },
            ],
            min_gap_secs: 600,
            expect: None,
        },
    ];
    // 顺序即优先级：先试间隔长的重任务，最后才轮到高频的监控。
    jobs.sort_by_key(|j| std::cmp::Reverse(j.every_secs));
    jobs
}

/// 主线推进工作流。**默认不启用**，要 `COR3_SCHEDULER_INCLUDE_MAINLINE=on`。
///
/// ## 为什么默认关
///
/// 主线动作**会改剧情状态**，而且有些是不可逆的：
/// 买东西扣钱、装软件占算力、hack 失败扣押金、跟 NPC 说的话改剧情走向。
/// 无人值守地批量跑，一次错的判定可能就是六个号一起走错。
///
/// ## 但它必须存在
///
/// `default_jobs` 里只有 keep-alive 和 monitor —— 两条纯维护任务。
/// 也就是说调度器**从来不推主线**：六个号余额在涨、
/// 而 `system-flow-progress` 从 2026-11-10 起一步没动。
///
/// 这是那个「零个推主线的脚本」缺口的调度侧镜像：
/// 脚本写好了没人派，等于没写。
///
/// ## 它做什么
///
/// 每 30 分钟跑一次 `mainline-status`（纯只读诊断）：
///
///   get.map / get.login.status / loadout / 界面读数 / 截图
///
/// 它**不改任何游戏状态**，所以哪怕判定错了也只是白跑一次。
/// 真正的推进动作由人看着面板决定，或者由总管在有把握时派。
///
/// 为什么不直接派 `mainline-hack`：那个会花钱、会扣押金、会改剧情。
/// 先让诊断跑起来，等面板能稳定显示「每号卡在哪」之后再谈自动推进。
pub fn mainline_jobs() -> Vec<Job> {
    vec![
        // 每 30 分钟诊断一次。纯只读，可以在六个号上放心跑。
        //
        // 不带 expect：它自己不产生「应该变好」的指标，
        // 强行写一条只会得到永远判不出来的东西。
        // 它的价值是**回执里的数据**，那些数据由面板读取。
        Job {
            name: "mainline-status",
            every_secs: 1800,
            kind: TaskKind::Mainline,
            actions: vec![Action::Playbook {
                name: "mainline-status".into(),
                args: Value::Null,
            }],
            min_gap_secs: 900,
            expect: None,
        },
    ]
}

/// 纯刷收益的支线工作流。**默认不启用。**
///
/// 2026-12-09 按用户要求从默认计划里摘出来：
/// 「不要在任何支线任务上浪费时间」。
///
/// 留着它们是因为「主线明确卡在缺钱」时确实需要 ——
/// 但那种时候应该由人决定开，不是每 30 分钟自动跑。
/// 用 `COR3_SCHEDULER_INCLUDE_SIDE=on` 启用。
///
/// 启用前请想清楚：这些工作流会占住账号，
/// 一条 `auto-jobs` 跑 9 秒，期间同一账号接不了主线任务。
pub fn side_jobs() -> Vec<Job> {
    vec![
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
                // 卖完读一次余额：这是这条工作流唯一能判的产出。
                // 以前它跑完的回执里连 `credits` 都没有，想判也无从判起。
                Action::ObserveStatus,
            ],
            min_gap_secs: 7200,
            expect: Some(json!({"anyOf": [{"metric": "credits", "op": ">", "than": "before"}]})),
        },
        // 每 2 小时收一次远征和佣兵。
        //
        // 不带 expect：**还不知道收远征到底给不给余额**（生产快照里 21 条 collect-all
        // 全是 `{"steps":2,"url":"..."}`，连 `credits` 字段都没有）。写一条
        // `credits > before` 只会得到 21 条 `met: null`——判不出来也不告警，
        // 正是「看着在工作、其实永远不响」那种。
        //
        // 但**必须补一条 `ObserveStatus`**：它是纯读（读右上角账号面板，不改任何状态），
        // 加上之后回执就带 `credits`，账本按 delta 记一笔。
        // 没有这个读数，「收远征给不给余额」这个问题永远答不上来——不是没人去看，
        // 是看了也没数据。先让证据能积累，看到真实 delta 再决定要不要配 expect。
        Job {
            name: "collect-all",
            every_secs: 7200,
            kind: TaskKind::Daily,
            actions: vec![
                Action::ExtTrigger {
                    kind: "collect_all".into(),
                },
                Action::Wait { ms: 6000 },
                // 收完读一次余额：这是唯一能让「给不给余额」变成可判定事实的动作。
                Action::ObserveStatus,
            ],
            min_gap_secs: 1800,
            expect: None,
        },
        // 每 2 小时刷新四个市场的数据，供扩展选任务用。
        Job {
            name: "refresh-markets",
            every_secs: 7200,
            kind: TaskKind::Market,
            actions: vec![Action::ExtTrigger {
                kind: "refresh_markets".into(),
            }],
            min_gap_secs: 1800,
            expect: None,
        },
        // 每 30 分钟让扩展跑一轮：读市场、接单、解任务。收益主体。
        Job {
            name: "auto-jobs",
            every_secs: 1800,
            kind: TaskKind::Daily,
            actions: vec![
                Action::ExtTrigger {
                    kind: "auto_jobs".into(),
                },
                // 扩展跑完由节点补一次读数：回执必须带 credits，
                // 否则账本记不上，「到底赚了多少」永远答不上来。
                // 生产快照 81/81 条回执都带 credits，靠的就是这一步。
                Action::ObserveStatus,
            ],
            min_gap_secs: 600,
            expect: Some(json!({"anyOf": [{"metric": "credits", "op": ">", "than": "before"}]})),
        },
    ]
}

/// 「按设计就不带预期」的工作流名：计划里 `expect: None` 的那几条。
///
/// 给 `expect.missing` 告警做排除用。这份名单必须从计划本身推导、不能另抄一份：
/// 将来给某条工作流补上预期，告警就自动开始管它；抄一份漏掉一条，
/// 那条工作流就会从上线第一天起天天报「忘了写预期」，报到没人再看。
pub fn workflows_without_expect(jobs: &[Job]) -> std::collections::BTreeSet<String> {
    jobs.iter()
        .filter(|j| j.expect.is_none())
        .map(|j| j.name.to_string())
        .collect()
}

/// 跑一轮调度。返回本轮新下发的任务数。
///
/// 只在账号 `mode=automation`、未冻结、未 blocked 时下发。
/// 同一账号同一时刻只保留一个未完成任务，避免把浏览器排队堵死。
pub fn tick(st: &Arc<AppState>, now: i64) -> usize {
    let mut jobs = default_jobs();
    // 主线诊断默认不开：用户明确要求「不要让主线在无人看着时自己往前走」。
    // 打开后每 30 分钟跑一次 mainline-status（纯只读），
    // 让面板能持续看到每号卡在哪。
    if std::env::var("COR3_SCHEDULER_INCLUDE_MAINLINE").as_deref() == Ok("on") {
        jobs.extend(mainline_jobs());
    }
    // 支线默认不开：用户明确要求「不要在任何支线任务上浪费时间」。
    // 只有当人确认「主线卡在缺钱/缺装备」时才用这个开关加回来。
    if std::env::var("COR3_SCHEDULER_INCLUDE_SIDE").as_deref() == Ok("on") {
        jobs.extend(side_jobs());
    }
    // 加过任何一类之后都要重排：主线 1800 秒、支线 valuable-seller 是 21600，
    // 不重排的话它们会被排到最后，永远抢不过高频的 monitor。
    jobs.sort_by_key(|j| std::cmp::Reverse(j.every_secs));
    tick_with(st, now, &jobs)
}

/// 队列里的任务最多待多久。超过就作废，不再补跑。
///
/// 节点离线一小时再回来，把一小时的「刷新市场」全补一遍没有意义：
/// 数据是过期的，还会把账号堵在队列里，耽误当下的活。
const STALE_QUEUE_SECS: i64 = 1800;

pub fn tick_with(st: &Arc<AppState>, now: i64, jobs: &[Job]) -> usize {
    // 先回收卡住的任务，否则一个断线的任务会把账号永久堵住
    let reaped = st.store.reap_stuck(now, 900);
    if reaped > 0 {
        tracing::warn!(count = reaped, "回收了超时任务");
    }

    // 全局暂停时不派活。之前照发的后果是：暂停期间队列越攒越长，
    // 人一恢复，六个账号十几个任务同时涌出去，护栏和超时一起炸。
    if st.store.paused() {
        tracing::debug!("全局暂停中，本轮不派任务");
        return 0;
    }

    // 节点长时间没来领的任务就地作废，别在恢复后补跑过期数据
    let expired = st
        .store
        .cancel_queued(now, STALE_QUEUE_SECS, "排队超时，节点长时间未领取");
    if expired > 0 {
        tracing::warn!(count = expired, "撤销了过期排队任务");
    }

    // **blocked 账号名下的排队任务立即作废。**
    //
    // 那些任务是确定性死任务：`claim_for_node` 要求账号
    // `state != "blocked"`，所以它们一条都领不到。
    // 但 `cancel_queued` 要等 1800 秒才回收 —— 期间队列看着有活、
    // 实际全在空转，排查时还以为「节点不干活」。
    //
    // 2026-12-11 实测：`buy5` 躺了 1391 秒，seq1 一直 blocked。
    //
    // 不动账号状态：解封是人的决定，自动解封会让它立刻撞回同一堵墙。
    let dead = st.store.cancel_queued_of_blocked(now);
    if dead > 0 {
        tracing::warn!(count = dead, "清了 blocked 账号名下注定领不到的排队任务");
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

    let existing: Vec<String> = st.store.tasks().iter().map(|t| t.task.id.clone()).collect();

    // 卡住的工作流本轮不发。连续三条没成还按原间隔发，只是换个方式烧账号：
    // 页面没变、接口没变，重试第三次和第一次是同一个结果。修好之前让位。
    let stalled = st.store.stalled_workflows();

    for job in jobs {
        let slot = now / job.every_secs.max(1);
        for alias in &targets {
            if let Some(s) = stalled
                .iter()
                .find(|s| &s.account == alias && s.workflow == job.name)
            {
                // 每天每账号每工作流只落一条事件，别把事件表刷满
                if st.store.report_stall_once(s, now) {
                    tracing::warn!(
                        account = %alias,
                        workflow = job.name,
                        streak = s.streak,
                        "工作流连续失败，暂停下发"
                    );
                }
                continue;
            }
            let id = format!("{alias}-{}-{slot}", job.name);
            if existing.iter().any(|x| x == &id) {
                continue;
            }
            // 该账号还有没跑完的任务，这一轮跳过，下轮再说
            if st.store.has_pending_for(alias) {
                continue;
            }
            // **主线优先：该账号有主线任务在排队/执行时，调度器一律让位。**
            //
            // 2026-12-09 实测的冲突（改过一次才找准位置）：
            // - 第一次把判据加在这里，测试红不了 —— 因为 `has_pending_for`
            //   已经把「有任务在跑」的情况挡住了，而主线在排队时它同样返回 true。
            //   所以真正需要的是**领取顺序**（已在 store::claim_for_node 里修）。
            // - 但那条修完之后仍有残留：调度器每 30 秒就新建一条 monitor，
            //   于是账号的空闲窗口永远被新任务填上，主线排进去也要等它跑完。
            //
            // 这里补的是「别在主线排队时继续塞新活」：
            // 有 mainline 任务（不论 queued 还是 running）就整个跳过这个账号。
            //
            // 判据用 kind 而不是 id 前缀：id 里带工作流名，改个名字就失效。
            if st.store.tasks().iter().any(|t| {
                t.task.account == *alias
                    && t.task.kind == cor3_common::TaskKind::Mainline
                    && (t.state == "queued" || t.state == "running")
            }) {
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
                kind: job.kind,
                actions: job.actions.clone(),
                expect: job.expect.clone(),
                max_actions: 20,
            };
            st.store.enqueue(task, now);
            created += 1;
        }
    }

    // 跳过要自己吭声。任务状态是 `done`、收益也照记，但脚本里带 `${参数}` 的那几步
    // 因为参数没填上整步跳过了——面板上看是绿的，实际什么都没做。
    // 连着三轮都在跳，就不再是「脚本本来这么设计」，是总管一直没把参数给对。
    // 只落事件（每脚本每天一条），不改任何任务状态：跳过不是失败。
    for book in st.store.skipping_books() {
        if st.store.report_skipping_once(&book, now) {
            tracing::warn!(
                playbook = %book.name,
                streak = book.streak,
                skipped = book.skipped,
                accounts = ?book.accounts,
                "脚本连续跳过，参数可能一直没给对"
            );
        }
    }

    // 「未达标」也得吭声：任务 `done`、收益照记、脚本也真跑了，只是**没达到任务自己声明的那条线**
    // （余额没涨、进度没动）。这类任务在面板上是绿的，在空转与跳过的告警里也不会出现，
    // 因为判定刻意不改任务状态。连着三条同样的预期都没达到，要么这条工作流不产出，
    // 要么那个预期本身写错了——两种都得有人看一眼。只落事件，不停发、不改状态。
    for u in st.store.unmet_workflows() {
        if st.store.report_unmet_once(&u, now) {
            tracing::warn!(
                account = %u.account,
                workflow = %u.workflow,
                streak = u.streak,
                metrics = ?u.metrics,
                "连续未达标，检查这条工作流的产出或那个预期是否写错"
            );
        }
    }

    // 比「未达标」更靠前的一步：任务连 `expect` 都没带。
    //
    // 上面那条告警的前提是任务声明了预期；模型要是干脆不写了，那条告警永远不会响，
    // 面板上「未达标 0」跟「一切正常」长得一模一样，而 `expect` 判定整条链路在空转。
    // 所以这里单独报「明明读得到数却没声明预期」的。
    //
    // 排除「按设计就不带预期」的工作流（调度器自己那四条 `expect: None`）：
    // `monitor` 每十分钟一条、自己就是读数那一步，把它算进来等于装一个天天响的警报器。
    // 这份名单由 `default_jobs()` 声明，不靠名字猜——改调度器时名单自动跟着变。
    let silent = workflows_without_expect(jobs);
    let reads_status = crate::playbooks_reading_status(&st.playbook_dir);
    for m in st.store.missing_expects(&reads_status, &silent) {
        if st.store.report_missing_once(&m, now) {
            tracing::warn!(
                account = %m.account,
                workflow = %m.workflow,
                streak = m.streak,
                reads = ?m.reads,
                "连续几条判得动却没带 expect，检查提示词第 7 条是否还被采纳"
            );
        }
    }

    created
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::LlmClient;
    use crate::store::{AccountRow, StatusReading, Store};
    // 生产代码已经不用 `json!` 了（默认计划砍到只剩 keep-alive 与 monitor，
    // 两条都 `expect: None`），但测试里还要造数据。
    use serde_json::json;

    fn app(name: &str) -> Arc<AppState> {
        let p = std::env::temp_dir().join(format!("cor3-sched-{name}.json"));
        let _ = std::fs::remove_file(&p);
        let store = Store::open(p).expect("状态库");
        let dir = std::env::temp_dir().join(format!("cor3-sched-{name}-pb"));
        AppState::new(
            store,
            LlmClient::new("http://127.0.0.1:1/v1", None),
            "admin-token",
            "code",
            "test-model",
            Vec::new(),
            dir.clone(),
            dir,
            None,
        )
    }

    fn account(alias: &str) -> AccountRow {
        AccountRow {
            alias: alias.into(),
            node_id: "node-a".into(),
            env_id: format!("env-{alias}"),
            read_only: false,
            mode: "automation".into(),
            state: "idle".into(),
            last_status: None,
            last_task_at: None,
            no_progress: 0,
        }
    }

    fn one_job() -> Vec<Job> {
        vec![Job {
            name: "monitor",
            every_secs: 600,
            kind: TaskKind::Observe,
            actions: vec![Action::ObserveStatus],
            min_gap_secs: 0,
            expect: None,
        }]
    }

    fn states(st: &Arc<AppState>) -> Vec<String> {
        st.store.tasks().into_iter().map(|t| t.state).collect()
    }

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

    /// 预期只能写在「读得到数」的工作流上。
    ///
    /// 这条守卫是给未来的自己留的：想加一条 `credits > before` 太容易了，
    /// 而少写一个 `observe_status` 的后果是那批任务永远 `met: null`——
    /// 既不告警也不进未达标，采纳率还照涨，面板上看起来「这套判定在工作」。
    /// 生产快照（533 条任务）就是这么骗人的：采纳 0/533，因为它们压根没有 expect。
    #[test]
    fn expect_only_where_status_is_read() {
        // 默认计划和支线都要查：两条清单里凡带 expect 的，必须读得到数。
        for j in default_jobs().into_iter().chain(side_jobs()) {
            if j.expect.is_none() {
                continue;
            }
            assert!(
                j.actions.iter().any(|a| matches!(a, Action::ObserveStatus)),
                "{} 带了 expect 却读不到信用点，判定永远是 null",
                j.name
            );
        }
        // 2026-12-09：默认计划砍到只剩 keep-alive 与 monitor，
        // 两条都按设计不带预期（前者成功标准是「没被踢」，后者自己就是读数那一步）。
        // 所以不再要求 with_expect > 0；但仍然要求「凡带预期的必须读得到数」，
        // 那条是上面那个循环。
        //
        // 支线（卖货/收远征/刷市场/接单）已挪到 side_jobs()，默认不启用。
        // 它们里面唯一配了 expect 的是 valuable-seller，下面这条守它别退化。
        let side = side_jobs();
        let seller = side
            .iter()
            .find(|j| j.name == "valuable-seller")
            .expect("valuable-seller 必须在 side_jobs 里");
        assert!(
            seller.expect.is_some(),
            "valuable-seller 是唯一判得动的支线，它的 expect 不该被摘掉"
        );
        assert!(
            seller
                .actions
                .iter()
                .any(|a| matches!(a, Action::ObserveStatus)),
            "带了 expect 就必须读得到信用点，否则判定永远是 null"
        );
    }

    /// 会产生余额变化的工作流，即使暂时不配 expect，也**必须**读一次余额。
    ///
    /// 这和上一条是两件事：上一条管「别写判不出来的预期」，这条管「别让问题永远无法回答」。
    /// 2026-12-07 之前 `collect-all` 只有 `ExtTrigger + Wait`，回执里没有 `credits`，
    /// 账本一条都记不上——于是「收远征到底给不给余额」这个问题悬了很久，
    /// 不是没人去看，是**看了也没有数据**。生产快照里 21 条 collect-all 全是
    /// `{"steps":2,"url":"..."}`，就是这个原因。
    ///
    /// `refresh-markets` 与 `keep-alive` 不在这条约束里：前者产出是「扩展能不能挑到单」，
    /// 后者是防挂机心跳，两者都不让余额变化，硬读只会制造噪音。
    #[test]
    fn balance_changing_jobs_must_read_balance() {
        // 注意：`j.name` 是 `String`。第一版写 `*n == j.name`（`&&str` 对 `String`）
        // 会因为类型不匹配永远不等——四个 job 全被跳过，测试"绿"了却什么都没检查。
        // 现在直接写 `j.name == "..."`：`String` 与 `&str` 有 PartialEq，最省事，
        // 也避开了 `&*j.name`（clippy 报 explicit_auto_deref）与 `as_str()`
        // （这个 toolchain 上撞 unstable 的 str_as_str）两个坑。
        for j in default_jobs().into_iter().chain(side_jobs()) {
            let needs_read = j.name == "valuable-seller"
                || j.name == "collect-all"
                || j.name == "auto-jobs"
                || j.name == "monitor";
            if !needs_read {
                continue;
            }
            assert!(
                j.actions.iter().any(|a| matches!(a, Action::ObserveStatus)),
                "{} 会让余额变化，但没有 observe_status：回执不带 credits，账本记不上，\
                 「它到底赚没赚」永远答不上来",
                j.name
            );
        }
        // 反向确认：collect-all 现在有读数了，但仍然不该配 expect——
        // 还不知道收远征给不给余额，配了只会造出一批 met: null
        let collect = side_jobs()
            .into_iter()
            .find(|j| j.name == "collect-all")
            .expect("collect-all 在 side_jobs 里（2026-12-09 从默认计划摘出）");
        assert!(
            collect.expect.is_none(),
            "collect-all 还没在真号上确认过给不给余额，先别配 expect"
        );
        assert!(
            collect
                .actions
                .iter()
                .any(|a| matches!(a, Action::ObserveStatus)),
            "collect-all 必须先积累读数证据"
        );

        // 冒烟证据：把每个 job 的动作序列打出来，跑 `-- --nocapture` 时能直接核对。
        // 这比另起一个真服务器更可靠——调度器下发的就是这份 `actions`，没有别处参与拼接。
        for j in default_jobs() {
            let seq: Vec<String> = j
                .actions
                .iter()
                .map(|a| match a {
                    Action::ExtTrigger { kind } => format!("ext_trigger({kind})"),
                    Action::ObserveStatus => "observe_status".into(),
                    Action::ObserveShot { tag } => {
                        format!("observe_shot({})", tag.clone().unwrap_or_default())
                    }
                    Action::Wait { ms } => format!("wait({ms})"),
                    other => other.name().to_string(),
                })
                .collect();
            println!(
                "[job] {:<16} expect={:<5} {}",
                j.name,
                if j.expect.is_some() { "yes" } else { "no" },
                seq.join(" -> ")
            );
        }
    }

    /// 调度器写的预期要能被总管那套规则原样收下。
    ///
    /// 两边是同一份判定（`eval_expect`），但入口不同：总管那条走 `sanitize_expect` 过一遍，
    /// 调度器这条直接进库。要是写了个 `sanitize_expect` 会丢掉的东西（比如 `than:"previous"`），
    /// 它会一直躺在库里判不出来——而手工下发同一条任务时又会被静默丢掉，
    /// 同一个想法两种表现，查起来最费时间。
    #[test]
    fn scheduled_expect_matches_the_planner_rules() {
        for j in default_jobs() {
            let Some(e) = j.expect.as_ref() else { continue };
            assert_eq!(
                crate::planner::sanitize_expect(e).as_ref(),
                Some(e),
                "{} 的预期过不了总管那套校验，说明两份规则已经分叉",
                j.name
            );
        }
    }

    /// 从 tick 建出来的任务要真的带上预期，并且回执落库时判得出来。
    #[test]
    fn scheduled_task_carries_expect_and_gets_judged() {
        let st = app("sched-expect");
        let mut a = account("seq1");
        // 必须有前值：`than: "before"` 没有可比的前值时只会判成 null
        a.last_status = Some(StatusReading {
            credits: 5000,
            renown: 3.0,
            raw: String::new(),
            at: 100,
        });
        st.store.upsert_account(a);

        let now = chrono::Utc::now().timestamp();
        // 默认计划只剩 keep-alive 与 monitor，没有会改余额的工作流了。
        // 这个测试要验的是「调度器建的任务带 expect 且被判定」，
        // 所以显式用 side_jobs 里的 valuable-seller 造数据。
        let one = side_jobs()
            .into_iter()
            .filter(|j| j.name == "valuable-seller")
            .collect::<Vec<_>>();
        assert_eq!(tick_with(&st, now, &one), 1, "一个号同时只留一条任务");
        let t = st.store.tasks().remove(0);
        assert_eq!(t.task.id, format!("seq1-valuable-seller-{}", now / 21600));
        assert!(t.task.expect.is_some(), "调度器建的任务也要带预期");

        st.store.finish_task(
            &t.task.id.clone(),
            cor3_common::TaskState::Done,
            json!({"credits": 5300}),
            vec![],
            now + 5,
        );
        let got = st.store.tasks().remove(0);
        assert_eq!(
            got.result["expectMet"]["met"],
            json!(true),
            "卖完余额涨了：{}",
            got.result
        );
        assert_eq!(got.state, "done", "判定只记录，不改任务状态");

        let ex = st.store.overview()["expects"].clone();
        assert_eq!(ex["adoption"]["checked"], 1, "带预期的任务要算进采纳：{ex}");
        assert_eq!(ex["today"]["met"], 1, "达标也要计数：{ex}");
    }

    /// 卖完余额没涨要判成未达标（而不是「判不出来」）。
    #[test]
    fn scheduled_sell_that_earns_nothing_is_unmet() {
        let st = app("sched-unmet");
        let mut a = account("seq1");
        a.last_status = Some(StatusReading {
            credits: 5000,
            renown: 3.0,
            raw: String::new(),
            at: 100,
        });
        st.store.upsert_account(a);

        let now = chrono::Utc::now().timestamp();
        let one = side_jobs()
            .into_iter()
            .filter(|j| j.name == "valuable-seller")
            .collect::<Vec<_>>();
        assert_eq!(tick_with(&st, now, &one), 1);
        let id = st.store.tasks().remove(0).task.id;
        st.store.finish_task(
            &id,
            cor3_common::TaskState::Done,
            json!({"credits": 5000}),
            vec![],
            now + 5,
        );
        let got = st.store.tasks().remove(0);
        assert_eq!(got.result["expectMet"]["met"], json!(false));
        assert_eq!(
            got.result["expectMet"]["details"][0]["metric"],
            json!("credits")
        );
        // 只记录：账号照旧 idle，工作流照常发
        assert_eq!(st.store.account("seq1").unwrap().state, "idle");
        assert!(st.store.stalled_workflows().is_empty());
    }

    #[test]
    fn paused_scheduler_dispatches_nothing() {
        let st = app("paused");
        st.store.upsert_account(account("seq1"));
        st.store.set_paused(true, "测试");

        assert_eq!(tick_with(&st, 1_000, &one_job()), 0);
        assert!(st.store.tasks().is_empty(), "暂停期间不该留下任何任务");

        // 恢复后只按当前时间槽发一条，不会把暂停期间的补回来
        st.store.set_paused(false, "恢复");
        assert_eq!(tick_with(&st, 1_000, &one_job()), 1);
        assert_eq!(states(&st), vec!["queued".to_string()]);
    }

    #[test]
    fn stale_queued_tasks_are_cancelled_not_run() {
        let st = app("stale");
        st.store.upsert_account(account("seq1"));
        st.store.enqueue(
            Task {
                id: "seq1-monitor-0".into(),
                request_key: "seq1/monitor/0".into(),
                account: "seq1".into(),
                kind: TaskKind::Observe,
                actions: vec![Action::ObserveStatus],
                expect: None,
                max_actions: 20,
            },
            0,
        );

        // 过了排队上限才轮到调度器：旧任务作废，本轮按新时间槽重新排
        let created = tick_with(&st, STALE_QUEUE_SECS + 10, &one_job());
        assert_eq!(created, 1);
        let rows = st.store.tasks();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].state, "cancelled");
        assert_eq!(rows[1].state, "queued");
    }

    /// 落三条已失败的 monitor 任务，让这条工作流进入「卡住」。
    fn three_failures(st: &Arc<AppState>) {
        for i in 0..3 {
            let id = format!("seq1-monitor-{}", i + 1);
            st.store.enqueue(
                Task {
                    id: id.clone(),
                    request_key: id.clone(),
                    account: "seq1".into(),
                    kind: TaskKind::Observe,
                    actions: vec![Action::ObserveStatus],
                    expect: None,
                    max_actions: 20,
                },
                100 + i,
            );
            st.store.finish_task(
                &id,
                cor3_common::TaskState::Failed,
                serde_json::json!({}),
                vec![],
                200 + i,
            );
        }
    }

    /// 三条失败会把账号推进 blocked（G9），这里只测调度器对工作流的判断，
    /// 所以先把账号放回 idle——否则测的是 G9 而不是空转告警。
    fn back_to_idle(st: &Arc<AppState>) {
        let mut a = st
            .store
            .all_accounts()
            .into_iter()
            .find(|a| a.alias == "seq1")
            .expect("账号");
        a.state = "idle".into();
        a.no_progress = 0;
        st.store.upsert_account(a);
    }

    fn stall_events(st: &Arc<AppState>) -> usize {
        st.store.overview()["events"]
            .as_array()
            .map(|v| v.iter().filter(|e| e["kind"] == "workflow.stalled").count())
            .unwrap_or(0)
    }

    #[test]
    fn stalled_workflow_is_skipped_but_others_still_run() {
        let st = app("stalled");
        st.store.upsert_account(account("seq1"));
        three_failures(&st);
        back_to_idle(&st);

        let jobs = vec![
            Job {
                name: "monitor",
                every_secs: 600,
                kind: TaskKind::Observe,
                actions: vec![Action::ObserveStatus],
                min_gap_secs: 0,
                expect: None,
            },
            Job {
                name: "keep-alive",
                every_secs: 900,
                kind: TaskKind::Daily,
                actions: vec![Action::ExtTrigger {
                    kind: "keep_alive".into(),
                }],
                min_gap_secs: 0,
                expect: None,
            },
        ];

        let created = tick_with(&st, 10_000, &jobs);
        assert_eq!(created, 1, "monitor 卡住了，只该发保活");
        let queued: Vec<String> = st
            .store
            .tasks()
            .into_iter()
            .filter(|t| t.state == "queued")
            .map(|t| t.task.id)
            .collect();
        assert_eq!(queued, vec!["seq1-keep-alive-11".to_string()]);
        assert!(st
            .store
            .stalled_workflows()
            .iter()
            .any(|s| s.workflow == "monitor"));
        assert_eq!(stall_events(&st), 1, "卡住要落一条事件，人得能看见");

        // 下一轮：monitor 还是不发（只发下一个时间槽的保活），事件也不重复写
        let created = tick_with(&st, 20_000, &jobs);
        assert_eq!(created, 1, "只发保活");
        assert!(
            !st.store
                .tasks()
                .iter()
                .any(|t| t.task.id == "seq1-monitor-33"),
            "卡住的 monitor 换到下一个时间槽也不该发"
        );
        assert_eq!(stall_events(&st), 1);
    }

    #[test]
    fn recovered_workflow_resumes_on_next_slot() {
        let st = app("recovered");
        st.store.upsert_account(account("seq1"));
        three_failures(&st);
        back_to_idle(&st);
        assert_eq!(tick_with(&st, 10_000, &one_job()), 0);

        // 人修好之后，手工跑成功一条 —— 连续清零，下一轮照常发
        let id = "seq1-monitor-9";
        st.store.enqueue(
            Task {
                id: id.into(),
                request_key: id.into(),
                account: "seq1".into(),
                kind: TaskKind::Observe,
                actions: vec![Action::ObserveStatus],
                expect: None,
                max_actions: 20,
            },
            11_000,
        );
        st.store.finish_task(
            id,
            cor3_common::TaskState::Done,
            serde_json::json!({"credits": 7000}),
            vec![],
            11_100,
        );
        assert!(st.store.stalled_workflows().is_empty());
        assert_eq!(tick_with(&st, 12_000, &one_job()), 1);
    }

    fn skip_events(st: &Arc<AppState>) -> usize {
        st.store.overview()["events"]
            .as_array()
            .map(|v| {
                v.iter()
                    .filter(|e| e["kind"] == "playbook.skipping")
                    .count()
            })
            .unwrap_or(0)
    }

    /// 落三条「脚本跳步」的成功任务：`market-refresh` 每次都跳 2 步。
    fn three_skipping_jobs(st: &Arc<AppState>) {
        for i in 0..3 {
            let id = format!("seq1-auto-jobs-{}", i + 1);
            st.store.enqueue(
                Task {
                    id: id.clone(),
                    request_key: id.clone(),
                    account: "seq1".into(),
                    kind: TaskKind::Daily,
                    actions: vec![Action::ObserveStatus],
                    expect: None,
                    max_actions: 20,
                },
                100 + i,
            );
            st.store.finish_task(
                &id,
                cor3_common::TaskState::Done,
                serde_json::json!({
                    "playbooks": [{"name": "market-refresh", "ran": 2, "skipped": 2}],
                    "skippedSteps": 2,
                }),
                vec![],
                200 + i,
            );
        }
        back_to_idle(st);
    }

    #[test]
    fn scheduler_reports_a_script_that_keeps_skipping() {
        let st = app("skipping");
        st.store.upsert_account(account("seq1"));
        three_skipping_jobs(&st);

        assert_eq!(skip_events(&st), 0, "三轮之前不能凭空报警");
        tick_with(&st, 10_000, &one_job());
        assert_eq!(skip_events(&st), 1, "连着三轮都在跳要落一条事件");

        // 下一轮不重复写：一天一个脚本一条，否则事件表全是同一条
        tick_with(&st, 20_000, &one_job());
        assert_eq!(skip_events(&st), 1);

        let ev = st.store.overview()["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == "playbook.skipping")
            .cloned()
            .unwrap();
        assert_eq!(ev["details"]["playbook"], "market-refresh");
        assert_eq!(ev["details"]["streak"], 3);
        assert_eq!(ev["details"]["skippedSteps"], 6);
        // 跳过不改任务状态：那三条仍然是 done
        assert_eq!(
            st.store
                .tasks()
                .iter()
                .filter(|t| t.state == "done")
                .count(),
            3
        );
    }

    fn unmet_events(st: &Arc<AppState>) -> usize {
        st.store.overview()["events"]
            .as_array()
            .map(|v| v.iter().filter(|e| e["kind"] == "expect.unmet").count())
            .unwrap_or(0)
    }

    /// 落三条「预期没达到」的成功任务：余额一直没涨（expect 要求 > 10000）。
    fn three_unmet_jobs(st: &Arc<AppState>) {
        for i in 0..3 {
            let id = format!("seq1-refresh-markets-{}", i + 1);
            st.store.enqueue(
                Task {
                    id: id.clone(),
                    request_key: id.clone(),
                    account: "seq1".into(),
                    kind: TaskKind::Market,
                    actions: vec![Action::ObserveStatus],
                    expect: Some(serde_json::json!({
                        "anyOf": [{"metric": "credits", "op": ">", "than": 10000}]
                    })),
                    max_actions: 20,
                },
                100 + i,
            );
            st.store.finish_task(
                &id,
                cor3_common::TaskState::Done,
                serde_json::json!({"credits": 9000}),
                vec![],
                200 + i,
            );
        }
        back_to_idle(st);
    }

    /// 未达标要从 tick 里走进事件表，而且**不许停发**。
    ///
    /// 空转是「任务失败」，会停发那条工作流；未达标不是失败——任务成功、收益照记，
    /// 只是没达到它自己声明的那条线。用一次没达到预期停掉一条工作流，等于把功能关死。
    #[test]
    fn scheduler_reports_expect_that_keeps_missing() {
        let st = app("unmet");
        st.store.upsert_account(account("seq1"));
        three_unmet_jobs(&st);
        assert_eq!(unmet_events(&st), 0, "还没跑 tick，不该凭空报警");

        tick_with(&st, 10_000, &one_job());
        assert_eq!(unmet_events(&st), 1, "连着三条未达标要落一条事件");

        // 同一账号 × 同一工作流每天一条，下一轮不重复写
        tick_with(&st, 20_000, &one_job());
        assert_eq!(unmet_events(&st), 1);

        let ev = st.store.overview()["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == "expect.unmet")
            .cloned()
            .unwrap();
        assert_eq!(ev["account"], "seq1");
        assert_eq!(ev["details"]["workflow"], "refresh-markets");
        assert_eq!(ev["details"]["streak"], 3);
        assert_eq!(ev["details"]["metrics"], serde_json::json!(["credits"]));
        assert_eq!(ev["details"]["lastTask"], "seq1-refresh-markets-3");

        // 改状态会被连带进 G9 与空转停发；这里只许告警
        assert_eq!(st.store.account("seq1").unwrap().state, "idle");
        assert_eq!(st.store.account("seq1").unwrap().no_progress, 0);
        assert!(st.store.stalled_workflows().is_empty());

        // 而且这条工作流照常发：空转那条会跳过，未达标不跳
        let wf = vec![Job {
            name: "refresh-markets",
            every_secs: 60,
            kind: TaskKind::Market,
            actions: vec![Action::ObserveStatus],
            min_gap_secs: 0,
            expect: None,
        }];
        assert_eq!(tick_with(&st, 30_000, &wf), 1, "未达标只告警，不许停发");
    }

    /// 排除名单必须从计划本身推导：给了预期的那两条不许被排除，
    /// 不给预期的那几条必须都在。手抄一份漏一条，那条工作流会天天报「忘了写预期」。
    ///
    /// 2026-12-09：默认计划砍到只剩 keep-alive 与 monitor，
    /// 原来那四条支线挪到 `side_jobs()`。所以这里同时检查两个清单。
    #[test]
    fn workflows_without_expect_follows_the_plan() {
        let silent = workflows_without_expect(&default_jobs());
        for name in ["monitor", "keep-alive"] {
            assert!(
                silent.contains(name),
                "{name} 按设计不带预期，得排除：{silent:?}"
            );
        }
        // 支线里不带预期的
        let side_silent = workflows_without_expect(&side_jobs());
        for name in ["refresh-markets", "collect-all"] {
            assert!(
                side_silent.contains(name),
                "{name} 按设计不带预期，得排除：{side_silent:?}"
            );
        }
        // 支线里带预期的两条不许被排除
        for name in ["valuable-seller", "auto-jobs"] {
            assert!(
                !side_silent.contains(name),
                "{name} 有预期，不该进排除名单：{side_silent:?}"
            );
        }
    }

    fn missing_events(st: &Arc<AppState>) -> usize {
        st.store.overview()["events"]
            .as_array()
            .map(|v| v.iter().filter(|e| e["kind"] == "expect.missing").count())
            .unwrap_or(0)
    }

    /// 三条「判得动、却连 expect 都没带」的成功任务：工作流 `daily`。
    fn three_missing_jobs(st: &Arc<AppState>) {
        for i in 0..3 {
            let id = format!("seq1-daily-{}", i + 1);
            st.store.enqueue(
                Task {
                    id: id.clone(),
                    request_key: id.clone(),
                    account: "seq1".into(),
                    kind: TaskKind::Daily,
                    actions: vec![Action::ObserveStatus],
                    expect: None,
                    max_actions: 20,
                },
                100 + i,
            );
            st.store.finish_task(
                &id,
                cor3_common::TaskState::Done,
                serde_json::json!({"credits": 1}),
                vec![],
                200 + i,
            );
        }
        back_to_idle(st);
    }

    /// 缺预期要从 tick 里走进事件表，而且**不许停发、不许改状态**。
    ///
    /// 它是「未达标」的前提条件：模型不写 expect，未达标那条告警永远不会响，
    /// 面板上「未达标 0」看着跟「一切正常」一样——那才是最坏的情况。
    #[test]
    fn scheduler_reports_expect_that_is_never_written() {
        let st = app("missing");
        st.store.upsert_account(account("seq1"));
        three_missing_jobs(&st);
        assert_eq!(missing_events(&st), 0, "还没跑 tick，不该凭空报警");

        tick_with(&st, 10_000, &one_job());
        assert_eq!(
            missing_events(&st),
            1,
            "连着三条判得动却没带 expect 要落一条事件"
        );

        tick_with(&st, 20_000, &one_job());
        assert_eq!(missing_events(&st), 1, "同一账号 × 同一工作流每天一条");

        let ev = st.store.overview()["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == "expect.missing")
            .cloned()
            .unwrap();
        assert_eq!(ev["account"], "seq1");
        assert_eq!(ev["details"]["workflow"], "daily");
        assert_eq!(ev["details"]["streak"], 3);
        assert_eq!(
            ev["details"]["reads"],
            serde_json::json!(["observe_status"])
        );
        assert_eq!(ev["details"]["lastTask"], "seq1-daily-3");

        // 只告警：任务还是 done、账号还是 idle、这条工作流照发
        assert_eq!(
            st.store
                .tasks()
                .iter()
                .filter(|t| t.state == "done")
                .count(),
            3
        );
        assert_eq!(st.store.account("seq1").unwrap().state, "idle");
        assert_eq!(st.store.account("seq1").unwrap().no_progress, 0);
        assert!(st.store.stalled_workflows().is_empty());
        let wf = vec![Job {
            name: "daily",
            every_secs: 60,
            kind: TaskKind::Daily,
            actions: vec![Action::ObserveStatus],
            min_gap_secs: 0,
            expect: None,
        }];
        assert_eq!(tick_with(&st, 30_000, &wf), 1, "缺预期只告警，不许停发");
    }

    /// `monitor` 那种「按设计就不带预期」的工作流不许报——它每十分钟一条，
    /// **观察类工作流不许比保活更频繁。**
    ///
    /// ## 这条守的是哪次「跑了 6 小时主线没动」（2026-12-12 实测）
    ///
    /// 面板的工作流统计：
    ///
    /// ```text
    /// observe    224 次（成功 194，89%）
    /// mainline   103 次（成功  49，49%）
    /// ```
    ///
    /// **观察占的流量是主线的两倍。** 而每次观察只是
    /// 「读余额 + 截图」，不推进任何东西。
    ///
    /// 代价：每台节点串行跑任务，一条 monitor 占住槽位的每一秒，
    /// 主线任务就在队列里等。六个号共用两台节点，这个挤占被放大六倍。
    ///
    /// `monitor` 原来是 600 秒（10 分钟）。那个频率来自
    /// 「想知道号还活着」—— 而那个需求 `keep-alive` 已经覆盖
    /// （15 分钟一次，专门防挂机被踢）。
    ///
    /// 判据：**槽位时间该花在推进上，不是花在读数上。**
    /// 观察一次 = 零格进度，主线一次 = 一格。
    #[test]
    fn observe_jobs_are_not_more_frequent_than_keepalive() {
        let jobs = default_jobs();
        let keep = jobs
            .iter()
            .find(|j| j.name == "keep-alive")
            .expect("必须有 keep-alive");
        let mon = jobs
            .iter()
            .find(|j| j.name == "monitor")
            .expect("必须有 monitor");

        assert!(
            mon.every_secs >= keep.every_secs,
            "monitor 的间隔（{}s）比 keep-alive（{}s）还短 —— 那会让观察\n\
             挤占节点槽位，主线在队列里等。\n\
             实测过一次：observe 224 次、mainline 103 次，观察是主线的两倍。",
            mon.every_secs,
            keep.every_secs
        );
        assert!(
            mon.every_secs >= 3600,
            "monitor 至少一小时一次。余额变化是给人看的，\n\
             而「号还活着」由 keep-alive 负责（更频繁）。\n\
             实际：{}s",
            mon.every_secs
        );
    }

    /// 报一次就天天报，等于把这条告警做成噪音。
    #[test]
    fn monitor_never_reports_a_missing_expect() {
        let st = app("missing-monitor");
        st.store.upsert_account(account("seq1"));
        for i in 0..4 {
            let id = format!("seq1-monitor-{}", i + 1);
            st.store.enqueue(
                Task {
                    id: id.clone(),
                    request_key: id.clone(),
                    account: "seq1".into(),
                    kind: TaskKind::Observe,
                    actions: vec![Action::ObserveStatus],
                    expect: None,
                    max_actions: 20,
                },
                100 + i,
            );
            st.store.finish_task(
                &id,
                cor3_common::TaskState::Done,
                serde_json::json!({"credits": 1}),
                vec![],
                200 + i,
            );
        }
        back_to_idle(&st);

        tick_with(&st, 10_000, &one_job());
        assert_eq!(
            missing_events(&st),
            0,
            "monitor 自己就是读数那一步，按设计不带预期"
        );
    }
}
