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

/// **不能按「任务状态」过滤候选。**
///
/// ## 这条守的是哪个 bug（2026-12-11 实测，死锁的第三层）
///
/// `tick` 里原来有这一行：
///
/// ```rust
/// if task_state != "blocked" && task_state != "unknown" { continue; }
/// ```
///
/// 而 seq1 的最后一条失败任务是 **`failed`** —— 直接被跳过。
/// 结果：`last_failure_of` 明明找到了记忆（`operation timed out`），
/// 新加的 EnvBroken 判定也对，但永远走不到解封那一步。
///
/// 前两层修完了（时间窗 + blocked 回溯），这一层还在挡着，
/// 于是「三处都修过」但账号依然 blocked。
///
/// ## 为什么这行本来就是错的
///
/// 任务状态（`failed` / `unknown` / `blocked`）和账号状态是两件事：
/// - 前者是「那一条任务怎么了」
/// - 后者是「这个号现在还能不能派活」
///
/// 我们要判的是「账号为什么被卡住」，判据只能是**错误文本**。
/// 按任务状态预筛等于在判类型之前就丢掉了一半样本。
///
/// 「这条失败还没结束」由 `last_failure_of` 保证
/// （它只取有状态的、非 done/cancelled 的），不需要在这里再筛一遍。
#[test]
fn tick_does_not_filter_candidates_by_task_state() {
    let src = read("crates/server/src/agent.rs");
    let Some(at) = src.find("pub fn tick(") else {
        panic!("找不到 agent::tick");
    };
    let tail = &src[at..];
    let end = tail.find("\nfn ").unwrap_or(tail.len());
    let body = &tail[..end];

    // 这个过滤必须消失。
    //
    // **先剥注释**：注释里必须能引用那行旧代码来解释为什么删掉它
    // （那正是最有价值的记录）。不剥的话，断言会命中自己的注释 ——
    // 这个坑在这个仓库里踩过三次了。
    let code: String = body
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            !t.starts_with("//") && !t.starts_with("///")
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !code.contains(r#"task_state != "blocked" && task_state != "unknown""#),
        "不许按任务状态过滤候选。\n\
         `failed` 也是失败，而且是最常见的一种 —— 把这行留着，\n\
         `last_failure_of` 找到的记忆就永远用不上。\n\
         实测：seq1 的最后失败是 `failed`，于是三层修复全做完账号还是 blocked。\n\
         命中代码：\n{code}"
    );
    // 但账号状态仍要判
    assert!(
        code.contains(r#"acc.state != "blocked""#),
        "必须判账号是不是 blocked —— 那才是「要不要解封」的判据"
    );
}

/// 反证：`last_failure_of` 真的被用在 tick 里。
///
/// 这轮我连续修了三个坑（时间窗 / blocked 回溯 / 任务状态过滤），
/// 每一层都能单独让整个机制失效。这条钉住最里层。
#[test]
fn the_backfill_actually_reaches_the_classifier() {
    let src = read("crates/server/src/agent.rs");
    let tick_at = src.find("pub fn tick(").expect("找不到 tick");
    let seg: String = src[tick_at..].chars().take(3000).collect();

    // 三个环节都要在，缺一个整条链断掉
    assert!(seg.contains("accounts()"), "缺「遍历 blocked 号」");
    assert!(seg.contains("last_failure_of"), "缺「回溯最后失败」");
    assert!(
        seg.contains("classify_failure"),
        "缺「按错误文本判类型」—— 前两步找到的东西没被用上"
    );
}
///
/// ## 反证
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
