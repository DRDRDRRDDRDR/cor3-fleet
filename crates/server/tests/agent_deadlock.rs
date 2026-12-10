//! 执行 agent 的死锁守卫：blocked 超过时间窗也必须能解开。
//!
//! ## 这个死锁长什么样
//!
//! 原来的 `tick` 只处理**最近 `window_secs` 秒内**结束的失败任务
//! （默认 900 秒）。那个设计是为了避免一开机就把历史失败全捞出来
//! 重新解封 —— 会把「有人手动停掉的号」也放跑。
//!
//! 但它有个致命后果：
//!
//! ```text
//! 账号失败 → blocked → 不再派活 → 没有新任务
//!        → 没有新失败记录 → recent_failed_tasks 永远空
//!        → agent 永远看不到它 → 永久 blocked
//! ```
//!
//! 2026-12-11 实测：seq1 / seq4 / seq6 三个号的最后失败在 12-10，
//! 而窗口是 900 秒。它们卡了一整夜，面板上显示成一片「—」。
//!
//! ## 修法
//!
//! 两个来源合并：
//! 1. 窗口内的失败任务（原有）
//! 2. **已经 blocked 的账号，回溯它最后一条失败**（新增）
//!
//! 第二条不会误放「手动停掉」的号，因为手动停是 `frozen` 不是 `blocked`，
//! 而且真正需要人处理的账号级失败仍然被同一个分类器拦住。
//!
//! ## 这组测试守什么
//!
//! 1. `tick` 必须遍历 blocked 账号（不能只看时间窗）
//! 2. `last_failure_of` 必须**不看时间窗**
//! 3. 反证：真的至少有两条来源，否则改了个寂寞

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

/// `tick` 必须遍历 blocked 账号，不能只靠时间窗。
#[test]
fn tick_scans_blocked_accounts_not_only_the_time_window() {
    let src = read("crates/server/src/agent.rs");
    let Some(at) = src.find("pub fn tick(") else {
        panic!("找不到 agent::tick");
    };
    // 取到函数体结束（下一个顶层 fn）
    let tail = &src[at..];
    let end = tail
        .find("\nfn ")
        .or_else(|| tail.find("\npub fn "))
        .unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("recent_failed_tasks"),
        "原有来源（窗口内的失败任务）必须保留 —— 它负责及时处理刚发生的失败"
    );
    assert!(
        body.contains("st.store.accounts()"),
        "必须遍历全部账号找出 blocked 的。\n\
         只看时间窗会自锁：blocked 的号不再派活 → 没有新失败 → 永远看不到它。"
    );
    assert!(
        body.contains("last_failure_of"),
        "必须回溯 blocked 账号的最后一条失败。\n\
         这是破死锁的唯一入口 —— 没有它，超过窗口宽度的 blocked 号永远解不开。"
    );

    // 两处都要有，缺一个就是半修
    let has_window = body.contains("recent_failed_tasks");
    let has_backfill = body.contains("last_failure_of");
    assert!(
        has_window && has_backfill,
        "两个来源必须都在：window={has_window} backfill={has_backfill}"
    );
}

/// `last_failure_of` 不许看时间窗。
///
/// 这是整个修法的核心：如果它也按 `finished_at >= since` 过滤，
/// 那就和 `recent_failed_tasks` 一模一样，死锁照旧。
#[test]
fn last_failure_of_ignores_the_time_window() {
    let src = read("crates/server/src/store.rs");
    let Some(at) = src.find("pub fn last_failure_of(") else {
        panic!("找不到 last_failure_of");
    };
    let tail = &src[at..];
    let end = tail.find("\n    pub fn ").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        !body.contains(">= since"),
        "last_failure_of 不许按时间过滤。\n\
         它的全部意义就是「不看时间窗」—— 加了过滤就等于又变回 recent_failed_tasks。\n\
         实际：\n{body}"
    );
    assert!(
        body.contains("max_by_key"),
        "必须取最后一条（按时间倒序取最大）。\n\
         取最早那条会拿到很久以前的失败，判出来的类型可能和现状无关。"
    );
}

/// 反证：两个来源真的都在，且 `last_failure_of` 真的没过滤。
///
/// 这条会去数源码里出现次数 —— 如果哪天有人把回溯那一段删掉，
/// 或者给 `last_failure_of` 加了时间过滤，这条会红。
#[test]
fn the_deadlock_fix_is_not_half_done() {
    let agent = read("crates/server/src/agent.rs");
    let store = read("crates/server/src/store.rs");

    // agent 里：accounts() 与 last_failure_of 必须同时出现在 tick 附近
    let tick_at = agent.find("pub fn tick(").expect("找不到 tick");
    let tick_seg: String = agent[tick_at..].chars().take(2600).collect();
    assert!(
        tick_seg.contains("accounts()") && tick_seg.contains("last_failure_of"),
        "tick 里必须同时有 accounts() 与 last_failure_of。\n\
         缺一个就是半修 —— 死锁会以另一种形式回来。\n\
         实际：\n{tick_seg}"
    );

    // store 里：这个函数存在且不看时间
    assert!(
        store.contains("pub fn last_failure_of"),
        "store 必须有 last_failure_of"
    );
    let at = store.find("pub fn last_failure_of").unwrap();
    let seg: String = store[at..].chars().take(900).collect();
    assert!(
        !seg.contains(">= since"),
        "last_failure_of 里出现了时间过滤，死锁会复现。\n实际：\n{seg}"
    );
}
