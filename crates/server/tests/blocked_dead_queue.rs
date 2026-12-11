//! `blocked` 账号死任务的回收守卫。
//!
//! ## 这条守的是哪次故障（2026-12-11 实测）
//!
//! 买软件时反复出现「任务排队十几分钟不动，账号一直 blocked」。
//!
//! 追下来是**两层互相等待**：
//!
//! ```text
//! 第一层（领取侧）
//!   claim_for_node 的候选条件有 a.state != "blocked"
//!   → 账号 blocked 之后，它名下的 queued 任务永远领不到
//!   → 但 cancel_queued 要等 1800 秒才回收
//!   → 期间队列里躺着注定跑不了的任务
//!
//! 第二层（解封侧）
//!   agent::tick 里有 if has_pending_for(alias) { continue; }
//!   而 has_pending_for 把 queued 也算成「还有活」
//!   → 账号想解封，要先证明自己没活干
//!   → 可它的活永远不会被领取，所以「没活干」永远不成立
//!   → 永久卡死
//! ```
//!
//! 实测证据：`buy5` 在队列里躺了 1391 秒，seq1 一直 blocked。
//!
//! ## 修法
//!
//! 加 `cancel_queued_of_blocked`：发现 blocked 账号名下的 queued 任务
//! 就地作废，不等 1800 秒超时。两处调用：
//!
//! 1. `scheduler::tick_with` —— 每轮派活前清一遍
//! 2. `agent::tick` —— **在 `has_pending_for` 判断之前**清一遍
//!
//! 第 2 处的顺序是关键：先清再判，否则第二层死锁还在。
//!
//! ## 为什么不清掉之后顺手解封
//!
//! 解封是人的决定。自动解封会让账号立刻撞回同一堵墙 ——
//! 那正是 `no_progress` 门槛想防的事。这里只清垃圾，不动账号状态。

use std::path::Path;

fn repo_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("两级父目录")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    let p = repo_root().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

/// 回收函数必须存在，且只碰 `queued`，不碰 `running`。
///
/// 碰 `running` 会出大问题：那条任务正在节点上执行，
/// 就地作废会让它执行完回执时找不到自己，状态彻底乱掉。
#[test]
fn purge_only_touches_queued_tasks() {
    let store = read("crates/server/src/store.rs");

    let Some(at) = store.find("pub fn cancel_queued_of_blocked") else {
        panic!("找不到 cancel_queued_of_blocked —— 死任务回收没落地");
    };
    let tail = &store[at..];
    let end = tail.find("\n    /// 全部账号").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("TaskState::Queued.as_str()"),
        "只能回收 queued 的任务。\n\
         回收 running 会让正在执行的任务回执时找不到自己，状态彻底乱掉。"
    );
    assert!(
        !body.contains("TaskState::Running.as_str()"),
        "不许碰 running —— 那条任务正在节点上跑，作废它等于制造孤儿回执。"
    );
    assert!(
        body.contains(r#"a.state == "blocked""#),
        "只针对 blocked 账号。\n\
         对其他状态清任务会把正常排队的活误杀。"
    );
    assert!(
        body.contains("Cancelled"),
        "回收后的状态必须是 cancelled（从未下发，不算失败，不进 no_progress 计数）。\n\
         记成 failed 会把这个号的 no_progress 推高，越修越死。"
    );
}

/// 不许顺手解封。
///
/// 账号被 block 意味着连续失败到 G9 门槛。自动解封会让它立刻再撞同一堵墙，
/// 而 `no_progress` 计数已经被清零 —— 等于把护栏关掉。
#[test]
fn purge_does_not_unblock() {
    let store = read("crates/server/src/store.rs");
    let Some(at) = store.find("pub fn cancel_queued_of_blocked") else {
        panic!("找不到 cancel_queued_of_blocked");
    };
    let tail = &store[at..];
    let end = tail.find("\n    /// 全部账号").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        !body.contains(r#"a.state = "idle""#) && !body.contains(r#"a.state = "running""#),
        "回收函数不许改账号状态。\n\
         解封是人的决定 —— 自动解封会让账号立刻撞回同一堵墙，\n\
         而 no_progress 已清零，等于把 G9 护栏关掉。"
    );
}

/// 调度器每轮要清一遍。
#[test]
fn scheduler_purges_dead_queue() {
    let sched = read("crates/server/src/scheduler.rs");
    assert!(
        sched.contains("cancel_queued_of_blocked"),
        "scheduler::tick_with 必须清 blocked 账号的死任务。\n\
         不清的话它们要等 1800 秒超时，期间队列看着有活、实际全空转。"
    );
}

/// **最关键的一条：agent 必须在 `has_pending_for` 之前清。**
///
/// 顺序错了第二层死锁还在：
///   账号想解封 → 要证明没活干 → 可死任务让它「有活干」→ 永远解不开
///
/// ## 为什么要把注释剥掉再查
///
/// 第一版直接 `find("has_pending_for(&alias)")`，结果命中的是
/// **说明这条死锁的注释**（注释里引用了那行代码），于是
/// 「清理位置 < 判断位置」恒成立地对不上 —— 断言红而代码完全正确。
///
/// 这个仓库里这是第四次踩「扫描器扫到自己」：断言要查某段代码时，
/// 那段代码会出现在注释、文档、甚至测试自身里。
/// 判据固定为：**剥掉 `//` 和 `///` 行再查**。
#[test]
fn agent_purges_before_checking_pending() {
    let agent = read("crates/server/src/agent.rs");
    // 剥注释：只留真正的代码行。
    let code: String = agent
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            !t.starts_with("//")
        })
        .collect::<Vec<_>>()
        .join("\n");

    let Some(purge_at) = code.find("cancel_queued_of_blocked") else {
        panic!(
            "agent::tick 里没有清死任务 —— 第二层死锁还在。\n\
             账号 blocked 后，它名下的 queued 任务永远不会被领取，\n\
             而 has_pending_for 把它们算成「还有活」，于是永远不解封。"
        );
    };
    let Some(pending_at) = code.find("has_pending_for(&alias)") else {
        panic!("找不到 has_pending_for 判断");
    };

    assert!(
        purge_at < pending_at,
        "清理必须排在 `has_pending_for` 判断**之前**（当前 {purge_at} vs {pending_at}）。\n\
         顺序反了等于没修：判「它在不在工作」时死任务还在，永远判成「在工作」。"
    );
}

/// 反证：这个死锁真的存在过 —— 两条约束都写在源码里。
///
/// 如果哪天有人「顺手」把 `claim_for_node` 的 blocked 过滤去掉，
/// 上面那些修复就失去意义（死任务其实能领到了）。那时应该一起删掉。
#[test]
fn the_deadlock_premises_are_still_true() {
    let store = read("crates/server/src/store.rs");

    // 前提一：blocked 账号领不到任务
    let Some(at) = store.find("pub fn claim_for_node") else {
        panic!("找不到 claim_for_node");
    };
    let tail = &store[at..];
    let end = tail.find("\n    pub fn ").unwrap_or(tail.len());
    let body = &tail[..end];
    assert!(
        body.contains(r#"a.state != "blocked""#),
        "前提变了：claim_for_node 不再过滤 blocked。\n\
         如果死任务其实能被领到，那 cancel_queued_of_blocked 就该删掉，\n\
         而不是留着一个基于过时前提的清理逻辑。"
    );

    // 前提二：has_pending_for 把 queued 也算成有活
    let Some(at) = store.find("pub fn has_pending_for") else {
        panic!("找不到 has_pending_for");
    };
    let tail = &store[at..];
    let end = tail.find("\n    // ---- ").unwrap_or(tail.len());
    let body = &tail[..end];
    assert!(
        body.contains(r#""queued""#),
        "前提变了：has_pending_for 不再把 queued 算成有活。\n\
         那第二层死锁的机制变了，上面 agent 那条顺序守卫要重新审视。"
    );
}
