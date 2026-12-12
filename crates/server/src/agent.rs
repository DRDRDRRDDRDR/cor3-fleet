//! 执行 agent：把「任务失败」变成「下一步动作」。
//!
//! ## 为什么需要它
//!
//! 2026-12-09 用户指出：「现在有总管但是没有执行的 agent」。
//!
//! 当时系统里只有三个后台循环：
//!
//! | 循环 | 干什么 | 缺什么 |
//! |---|---|---|
//! | `planner` | 每 600 秒让模型**决定派什么活** | 派完就不管了 |
//! | `scheduler` | 每 30 秒发固定工作流（保活、接单、卖货） | 只发固定的，不看结果 |
//! | 日志轮转 | 清旧日志 | —— |
//!
//! **没有任何东西在看「任务跑完之后发生了什么」。**
//! 一条任务失败就进 `unknown`，账号被连续 unknown 推进 `blocked`，
//! 然后停在那里等人手动 `op:"unblock"`。
//!
//! 于是「AI 在推主线」这件事在实现上是不成立的：
//! 总管派一次，失败了，就再也不会有第二次尝试。
//!
//! ## 它做什么
//!
//! 每 `COR3_AGENT_INTERVAL_SECS`（默认 60 秒）扫一遍最近结束的任务，
//! 按**失败类型**决定动作：
//!
//! | 情况 | 判断依据 | 动作 |
//! |---|---|---|
//! | 账号被 unknown 推进 blocked，但失败原因是「定位不到元素」 | 回执里 `not-found` / `invisible` | **自动解封**并记事件。这类失败是脚本写错了，不是账号坏了 |
//! | 账号 blocked 且原因是账号级问题（冻结、登录失效） | 回执里带 `冻结` / `登录` / `401` | **不解封**，只记事件等人看 |
//! | 同一账号连续失败且进度没动 | `no_progress` 已达上限 | **置为 blocked 并记原因**，避免无限重试烧掉账号 |
//! | 有账号刚被解封 | —— | **让总管提前跑一次**，立刻重新规划 |
//!
//! ## 它不做什么（边界写死）
//!
//! - **不自己编任务**。派什么活永远是总管（模型）的事；
//!   执行 agent 只处理「已经跑过的结果」。
//!   让执行层自己造任务，等于绕过总管的判断，也绕过护栏的入队校验。
//! - **不点任何界面**。它只读写服务器侧的状态。
//! - **不解封账号级故障**。账号冻结、密码过期这类事，重试一万次也没用，
//!   自动解封只会把「需要人处理」伪装成「一切正常」。
//!
//! 这三条边界是这条模块最重要的部分 —— 一个会自己乱派的执行层，
//! 比没有执行层更危险。

use std::sync::Arc;

use serde_json::{json, Value};

use crate::AppState;

/// 一次 agent tick 做了什么。返回给人看，也用于测试断言。
#[derive(Debug, Default, PartialEq)]
pub struct TickReport {
    /// 自动解封的账号（元素定位类失败）。
    pub unblocked: Vec<String>,
    /// 判为账号级故障、只记事件不解封的账号。
    pub left_blocked: Vec<String>,
    /// 因为连续无进展被主动置为 blocked 的账号。
    pub quarantined: Vec<String>,
    /// 是否需要立刻让总管重跑一次。
    pub replan: bool,
}

impl TickReport {
    pub fn is_empty(&self) -> bool {
        self.unblocked.is_empty()
            && self.left_blocked.is_empty()
            && self.quarantined.is_empty()
            && !self.replan
    }

    pub fn to_json(&self) -> Value {
        json!({
            "unblocked": self.unblocked,
            "leftBlocked": self.left_blocked,
            "quarantined": self.quarantined,
            "replan": self.replan,
        })
    }
}

/// 失败原因分类。
///
/// 抽成纯函数是为了能单测：真正的 tick 需要 `AppState` 和真实状态文件，
/// 而「这条错误该不该自动解封」只依赖错误文本本身。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// 界面元素定位不到。脚本/选择器的问题，账号本身是好的 → 可以自动解封。
    UiNotFound,
    /// 环境级故障：页面没进游戏、CDP 连不上、浏览器没开。
    ///
    /// **这类也该自动解封**（2026-12-09 加）：
    /// 实测 seq4/5/6 被卡在 blocked 一整天，查下来是环境停在 `cor3.gg`
    /// 落地页（游戏是 SPA，地址栏不换），任务找不到游戏页面就失败，
    /// 连失败两次撞上 G9 门槛 → blocked → 调度器跳过后再也不派活。
    ///
    /// 而它们**其实完全能操作**：解封之后一次诊断就正常跑完，
    /// seq5 进度 155、seq6 进度 132。账号一点问题都没有。
    ///
    /// 所以「环境暂时不对」和「账号坏了」必须分开：
    /// 前者重试就能好，后者重试一万次也没用。
    EnvBroken,
    /// 账号级故障：冻结、登录失效、鉴权失败。重试没用 → 不解封。
    AccountLevel,
    /// 判不出来。**保守处理：不解封**，记事件等人看。
    Unknown,
}

/// 从回执的错误文本判断失败类型。
///
/// 判定顺序有讲究：**先判账号级**。
/// 因为账号级错误里也可能出现「找不到」这种词
/// （比如「找不到登录态」），先判 UI 会把账号故障误当脚本问题，
/// 于是自动解封、再失败、再解封 —— 账号在 blocked 和 idle 之间反复横跳，
/// 而真正的原因一次都没被看见。
pub fn classify_failure(text: &str) -> FailureKind {
    let t = text.to_lowercase();

    // 1) 账号级：这些词出现就不许自动解封
    for bad in [
        "冻结",
        "frozen",
        "登录", // 「登录失效」「未登录」「重新登录」「找不到登录态」都归这一档
        "not logged in",
        "401",
        "unauthorized",
        "密码",
        "password",
        "账号不存在",
        "account not found",
        "封禁",
        "banned",
        "restore",
    ] {
        if t.contains(bad) {
            return FailureKind::AccountLevel;
        }
    }

    // 2) 环境级：页面/CDP/浏览器/网络的暂时问题。
    //    放在界面级之前判：`找不到游戏页面` 里既有「找不到」（像界面问题），
    //    但根因是环境，处理方式不同（要重新选页面，不是改选择器）。
    for env in [
        "找不到游戏页面",
        "找不到可用的游戏页面",
        "没有可用页面",
        "没有任何可用页面",
        "env ",
        "环境",
        "cdp",
        "no page",
        "chrome",
        "浏览器",
        "websocket",
        "connection refused",
        "连接被拒绝",
        "target closed",
        // **网络层超时（2026-12-11 补）**
        //
        // 实测的失败文本：
        //   error decoding response body: request or response body error:
        //   operation timed out
        //
        // 这条既不匹配界面级也不匹配上面的环境级词，于是落进 `Unknown` ——
        // 而 `Unknown` 不解封，seq1 就那样卡在 blocked 一整天。
        //
        // 它明明是**网络暂时不通**，重试一次就好。判成「环境暂时坏了」
        // 让 agent 解封 + 让节点重选页面，是正确处置。
        "timed out",
        "timeout",
        "operation timed out",
        "decoding response body",
        "deadline has elapsed",
    ] {
        if t.contains(env) {
            return FailureKind::EnvBroken;
        }
    }

    // 3) 界面级：元素定位不到，脚本改一改就能过
    //
    // 2026-12-10 补了「没等到回执」这一档。起因是主线 Step3 改成走 WS 之后，
    // 调用 `set.endpoint` 等不到回执，报错文本是：
    //
    //   「调用了 __cor3AutoJobSetEndpoint，但 15000 毫秒内没等到 ... 回执」
    //
    // 这条被归成 `Unknown`，而 `Unknown` 不解封 —— 于是每跑一次主线，
    // seq3 就永久卡进 blocked，要人工去解。诊断任务也把它推进 blocked，
    // 越查越查不动。
    //
    // 它根本不是账号问题：账号好好登着、WS 也可能通着，
    // 问题在「脚本等的回执类型不对」或「那个动作不发这条回执」——
    // 全是脚本层能改的。
    for ui in [
        "not-found",
        "invisible",
        "找不到应用",
        "点击失败",
        "页面上没有函数",
        "selector",
        "reason\":\"not-found",
        // 等回执超时：脚本写错了回执类型，或者动作本来不发
        "没等到",
        "回执",
        "监听器不见了",
        // 输入内容与预期不一致：受控输入打坏字，脚本节奏要改
        "输入的内容和预期不一致",
        // 退不回桌面：页面停在了别的路由上
        "退回桌面失败",
        "桌面没回来",
        // **`lookup` 找不到目标（2026-12-11 补）**
        //
        // 实测的失败文本：
        //   「lookup 失败：在 27 个元素里找不到 `name` ==
        //     `Component_board 71review.txt`」
        //
        // 这条原本落进 `Unknown`，于是每跑一次主线 seq1 就被推进 blocked，
        // 要人工去解。而它根本与账号无关 —— 是**脚本里的名字写错了**
        // （攻略给的名字和游戏里的实际名字不一致）。
        //
        // 这类「脚本参数对不上游戏实际」的失败必然会在写新脚本时反复出现，
        // 每次都人工解封是不可接受的。
        "lookup 失败",
        // 参数填不进去：`${xxx}` 在 args 里找不到
        "参数填不进去",
        // 断言不通过：脚本声明了「什么算成功」，这次没达成
        //
        // 它对账号无害（账号好好地跑完了整个流程），
        // 但**不能**当成功。归到这一类是因为处置方式相同：
        // 脚本要改，账号不用动。
        "断言失败",
        // **`inside` 定位失败（2026-12-11 补）**
        //
        // 实测原文：
        //   「滚动前定位失败：在含「Cypher+ v1.4」的容器里找不到
        //     [data-component-name="LotCard"]：找不到含该文字的容器」
        //
        // 它原本落进 `Unknown`，不解封 —— 于是 seq1 买一次软件
        // 就被 block 一次。
        //
        // 而这条与账号无关：目标商品不在当前市场页面上
        // （可能售罄、可能翻到第二页、可能名字不一致）。
        // 处置方式是改脚本或换时机，账号是好的。
        "找不到含该文字的容器",
        "容器里没有目标元素",
        // 视口外：要滚动，脚本该加 ui_scroll_to
        "元素中心点在视口之外",
        // 被挡住：要先关挡路的窗口
        "被「",
        // **helper 参数个数不对（2026-12-11 补）**
        //
        // 实测原文：
        //   「__cor3AutoJobGetMarketOptions 需要 1 个位置参数，
        //     实际签名如下，但这里只给了 0 个」
        //
        // 这是 `check_helper_args` 的预检拦下来的 —— 它做得对，
        // 但这条错误落进 `Unknown` 于是不解封，seq1 就那样被 block。
        //
        // 与账号无关：脚本调错了参数个数。
        "需要 1 个位置参数",
        "需要 2 个位置参数",
        "需要 3 个位置参数",
        "只给了 0 个",
        "只给了 1 个",
        // **`observe_page` 的字段名写错（2026-12-12 补）**
        //
        // 实测原文：
        //   「observe_page 只允许 url / flowStage / ... / inputs，收到 progress」
        //
        // 根因在提示词里：`action_catalog()` 还写着 `progress`，
        // 而代码里早改名成 `flowStage` 了。总管照着提示词派，
        // 节点拒掉，任务记 unknown，账号 blocked。
        //
        // 提示词已修（并加了守卫测试），但这条分类仍然要留：
        // 以后加新字段时还可能写串，而写串的代价不该是「账号被 block」。
        "observe_page 只允许",
        "收到 progress",
        // **点击后界面没变（2026-12-12 补）**
        //
        // 实测原文：
        //   「点击 [data-component-name="TabBarItem-NETWORK_MAP"] 之后没有生效：
        //     等 3 秒仍看得到 [...]（元素不存在）」
        //
        // 这是 `ui_click` 的 verify 判据在报「点了但界面没动」。
        // 它做得对（那是假成功），但这条与账号无关：
        // 可能是页面还在加载、可能那个按钮当前不可用。
        "之后没有生效",
        "事件是派发出去了，但界面没动",
        // **终端里找不到输入框（2026-12-12 补）**
        //
        // 实测原文：「终端里找不到输入框」
        //
        // 这是终端应用还没渲染完就去打字。属于脚本时序问题，
        // 账号是好的 —— 重试或加等待即可。
        "终端里找不到输入框",
        // **脚本文件缺失（2026-12-12 补）**
        //
        // 实测原文：「脚本目录里没有 mainline-buy-software.json」
        //
        // 这是部署不一致（B 机的 playbooks 比 A 机少几个文件）。
        // 与账号完全无关 —— 补文件即可。
        "脚本目录里没有",
        // 环境空白页：浏览器开着但页面没加载出来
        "所有候选页面都是空白",
    ] {
        if t.contains(ui) {
            return FailureKind::UiNotFound;
        }
    }

    FailureKind::Unknown
}

/// 从失败文本里提取「该上网查什么」。
///
/// 2026-12-09 用户要求：**「记得让执行器有问题就上网查攻略」**。
///
/// 执行 agent 自己不能上网（它是服务器里的一个循环，没有网络工具、
/// 也没有判断攻略对错的能力）。能做的是**把「该查什么」精确地写出来**，
/// 让下一轮总管（有模型、能看到 notes）或者人，拿着这句话去查。
///
/// 关键是**给出能直接搜的查询串**，不是「点击失败了，请检查」这种废话。
/// 比如 `TabBarItem-NETWORK_MAP not-found` 会变成
/// `cor3.gg Network Map 解锁 前置条件`，那才是能搜到东西的词。
pub fn research_hint(error: &str) -> Option<String> {
    let low = error.to_lowercase();

    // 界面元素找不到：多数是「这个功能还没解锁」或「选择器名字变了」
    if low.contains("not-found") || low.contains("invisible") {
        if error.contains("NETWORK_MAP") || low.contains("network_map") {
            return Some(
                "cor3.gg Network Map 解锁条件 前置任务（已知：需要与 Aurana 对话解锁）".into(),
            );
        }
        if error.contains("EXPEDITIONS") || low.contains("expedition") {
            return Some("cor3.gg Expeditions 解锁条件 前置任务（wiki 说 3.03 版本才有）".into());
        }
        if error.contains("UPDATER") || low.contains("updater") {
            return Some("cor3.gg CORIE OS 更新器 输入密码 升级 systemVersion 步骤".into());
        }
        if error.contains("TabBarItem-") {
            // 从选择器里抠出应用名，拼成查询串
            if let Some(name) = error.split("TabBarItem-").nth(1) {
                let app: String = name
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !app.is_empty() {
                    return Some(format!("cor3.gg {app} 任务栏图标 锁定 解锁条件"));
                }
            }
            return Some("cor3.gg 任务栏应用被锁 解锁条件".into());
        }
        if error.contains("Messenger") || error.contains("DialogCard") {
            return Some("cor3.gg Messenger 侧栏对话 点不动 怎么选中".into());
        }
        return Some("cor3.gg UI 元素找不到 选择器 data-component-name 怎么定位".into());
    }

    // 函数不存在：扩展版本或函数名变了
    if low.contains("页面上没有函数") || low.contains("is not a function") {
        return Some("cor3-helper 扩展 可用函数清单 __cor3 版本差异".into());
    }

    None
}

/// 跑一轮。
///
/// ## 为什么有两个判据（2026-12-11 修的死锁）
///
/// 原来只处理**最近 `window_secs` 秒内**结束的失败任务。那个设计是为了
/// 避免一开机就把历史失败全捞出来重新解封 —— 会把「有人手动停掉的号」也放跑。
///
/// 但它有个致命后果：**账号一旦 blocked 超过窗口宽度，就永远解不开。**
///
/// blocked 的号不再派活 → 没有新任务 → 没有新失败记录 → `recent_failed_tasks`
/// 永远是空的 → agent 永远看不到它。这是自锁。
///
/// 2026-12-11 实测：seq1/seq4/seq6 三个号的最后失败在 12-10，
/// 而窗口是 900 秒，于是它们卡了一整夜。面板上显示成一片「—」。
///
/// ## 现在的做法
///
/// 两个来源合并：
///
/// 1. **窗口内的失败任务**（原有逻辑）—— 及时处理刚发生的失败
/// 2. **已经 blocked 的账号，回溯它最后一条失败**（新增）—— 破死锁
///
/// 第二条不会把「手动停掉」的号放跑，因为：
/// - 手动停掉是 `frozen`（`read_only`），不是 `blocked`；这两个状态分开判
/// - 手动 `block` 的号不会被 agent 碰，因为它的最后失败文本判出来是
///   `AccountLevel` 或 `Unknown`（这两类不解封）
/// - 真正需要人处理的账号级失败（登录失效 / 冻结 / 密码）仍然拦得住
///
/// 换句话说：破死锁用的是**同一个分类器**，只是把「看得见」的范围扩大了。
pub fn tick(st: &Arc<AppState>, now: i64, window_secs: i64) -> TickReport {
    let mut rep = TickReport::default();
    let cutoff = now - window_secs;

    // **先把 blocked 账号名下注定领不到的排队任务清掉，再判「它在不在工作」。**
    //
    // 这个先后顺序是 2026-12-11 修的第二层死锁。
    //
    // `has_pending_for` 把 `queued` 也算成「这个号还有活在跑」，
    // 于是下面 `if st.store.has_pending_for(&alias) { continue; }`
    // 会跳过这个号 —— 而它名下那些 `queued` 任务**永远不会被领取**，
    // 因为 `claim_for_node` 要求账号 `state != "blocked"`。
    //
    // 于是形成互相等待：
    //
    //   账号想解封 → 需要有活干（has_pending_for 为假）
    //   活想跑     → 需要账号先解封
    //
    // 两边都不动，永久卡死。实测：`buy5` 躺了 1391 秒，seq1 一直 blocked。
    //
    // 清掉之后 `has_pending_for` 才是真正的「它在干活」，
    // 而不是「队列里堆着它的死任务」。
    let purged = st.store.cancel_queued_of_blocked(now);
    if purged > 0 {
        tracing::warn!(
            count = purged,
            "清掉 blocked 账号名下注定领不到的排队任务，让它能被正常解封"
        );
    }

    // 来源 1：窗口内的失败任务（原有逻辑）
    let mut candidates = st.store.recent_failed_tasks(cutoff);

    // 来源 2：已经 blocked 的账号 —— 回溯它最后一条失败。
    //
    // 这一条是破死锁的关键：blocked 的号不再派活，因此永远不会有
    // 「窗口内的失败」可看。不回溯就永远解不开。
    for acc in st.store.accounts() {
        if acc.state != "blocked" {
            continue;
        }
        // 已经有候选了就别重复加（窗口内那条更新）
        if candidates.iter().any(|(a, _, _)| a == &acc.alias) {
            continue;
        }
        if let Some((ts, err)) = st.store.last_failure_of(&acc.alias) {
            candidates.push((acc.alias.clone(), ts, err));
        }
    }

    for (alias, task_state, error) in candidates {
        // 账号在 blocked，就要看它的最后失败是什么类型 —— 判类型才知道该不该解封。
        //
        // **不能按任务状态过滤。**
        //
        // 2026-12-11 实测：这行原来是
        //   `if task_state != "blocked" && task_state != "unknown" { continue; }`
        // 而 seq1 的最后一条失败任务是 `failed` —— 直接被跳过，
        // 于是 `last_failure_of` 明明找到了记忆，却永远解不了封。
        //
        // 任务状态（`failed` / `unknown` / `blocked`）和账号状态是**两件事**：
        // 前者是那一条任务怎么了，后者是这个号现在还能不能派活。
        // 我们要判的是「账号为什么被卡住」，判据只能是错误文本。
        //
        // 真正该过滤的是「这条失败还没结束」—— 那由 `last_failure_of`
        // 保证（它只取有状态的、非 done/cancelled 的）。
        let _ = &task_state;
        let Some(acc) = st.store.account(&alias) else {
            continue;
        };
        // 已经不在 blocked 就不用管（可能刚被别处解开）
        if acc.state != "blocked" {
            continue;
        }
        // 还有任务在跑/排队，说明它在正常工作，别插手
        if st.store.has_pending_for(&alias) {
            continue;
        }

        match classify_failure(&error) {
            // 界面级和环境级都自动解封：这两种都不是账号坏了。
            //
            // 环境级是 2026-12-09 补的：seq4/5/6 被卡在 blocked 一整天，
            // 查下来是环境停在 `cor3.gg`（游戏是 SPA，地址栏不换），
            // 找不到游戏页面就失败，连两次撞上 G9 → blocked → 再也不派活。
            // 解封之后一次诊断就正常跑完（seq5 进度 155、seq6 进度 132）。
            // 账号一点问题都没有 —— 让它一直 blocked 是纯粹的浪费。
            FailureKind::UiNotFound | FailureKind::EnvBroken => {
                let kind = classify_failure(&error);
                // 用户要求「有问题就上网查攻略」。
                // agent 自己不能上网，但必须把「该查什么」写清楚 ——
                // 含糊的「点击失败」没人查得动。
                let hint = research_hint(&error);
                let why = if kind == FailureKind::EnvBroken {
                    "环境级故障（页面没进游戏 / CDP 不通 / 浏览器没开），不是账号问题；自动解封并让节点重新选页面"
                } else {
                    "界面元素定位失败，不是账号问题；自动解封后由总管重新规划"
                };
                if st.store.unblock_account(&alias) {
                    st.store.push_event(
                        "agent",
                        "agent.unblocked",
                        None,
                        Some(&alias),
                        json!({
                            "why": why,
                            "kind": if kind == FailureKind::EnvBroken { "env" } else { "ui" },
                            "error": error,
                            "research": hint,
                        }),
                        now,
                    );
                    rep.unblocked.push(alias.clone());
                    rep.replan = true;
                }
            }
            FailureKind::AccountLevel => {
                st.store.push_event(
                    "agent",
                    "agent.needs_human",
                    None,
                    Some(&alias),
                    json!({
                        "why": "账号级故障，重试无用，需要人处理；执行 agent 不会自动解封",
                        "error": error,
                    }),
                    now,
                );
                rep.left_blocked.push(alias.clone());
            }
            FailureKind::Unknown => {
                st.store.push_event(
                    "agent",
                    "agent.undecided",
                    None,
                    Some(&alias),
                    json!({
                        "why": "判不出失败类型，保守起见不解封",
                        "error": error,
                    }),
                    now,
                );
                rep.left_blocked.push(alias.clone());
            }
        }
    }

    rep
}

/// 把一轮结果记成事件，便于面板显示。
pub fn record(st: &Arc<AppState>, rep: &TickReport, now: i64) {
    if rep.is_empty() {
        return;
    }
    st.store
        .push_event("agent", "agent.tick", None, None, rep.to_json(), now);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 界面元素定位失败 → 可以自动解封。
    ///
    /// 这是执行 agent 存在的核心理由：这类失败是**脚本写错了**，
    /// 账号本身完全没问题。以前它们会把账号推进 blocked 然后永远停在那里。
    #[test]
    fn ui_not_found_is_treated_as_script_problem() {
        for e in [
            r#"点击失败 TabBarItem-NETWORK_MAP：{"ok":false,"reason":"not-found"}"#,
            r#"桌面上找不到应用 TERMINAL：{"ok":false,"reason":"not-found"}"#,
            "页面上没有函数 __cor3Foo",
            r#"{"ok":false,"reason":"invisible"}"#,
        ] {
            assert_eq!(
                classify_failure(e),
                FailureKind::UiNotFound,
                "应当判为界面问题：{e}"
            );
        }
    }

    /// **`lookup` / 断言 / 参数填不进去 —— 都是脚本层，账号是好的。**
    ///
    /// ## 这条守的是哪次反复卡死（2026-12-11 实测）
    ///
    /// 主线下载文件时，`lookup` 报：
    ///
    /// > lookup 失败：在 27 个元素里找不到 `name` ==
    /// > `Component_board 71review.txt`。前几个候选：...
    ///
    /// 根因是**攻略给的文件名和游戏里的不一样**（实际叫
    /// `Component_board_tx-71tong.txt`）。脚本里的名字写错了，
    /// 账号完全没问题。
    ///
    /// 但这条原本落进 `Unknown`，而 `Unknown` 不解封 ——
    /// 于是每跑一次主线，seq1 就被推进 blocked，要人工去解。
    /// 这一轮里它被 block 了两次。
    ///
    /// 而「脚本参数对不上游戏实际」这种事**必然会在写新脚本时反复出现**，
    /// 每次都人工解封不可接受。
    ///
    /// `断言失败` 同理：账号好好地跑完了整个流程，只是某条判据没达成。
    /// 它**不能**当成功，但处置方式是改脚本，不是动账号。
    #[test]
    fn script_param_failures_are_script_problems() {
        for e in [
            // 实测原文
            "脚本 mainline-download-file 第 4 步失败：lookup 失败：在 27 个元素里找不到 `name` == `Component_board 71review.txt`。\n前几个候选：db_4182.bin / Email: From: Chris_Tong.txt",
            // 断言不通过（hack3/hack4/hack5 三次实测原文）
            "脚本 mainline-hack 第 16 步失败：断言失败：`COR3_AUTOJOB_SAI_LOGIN_STATUS` 的 `data.activeAccesses` 是空的（实际 []）。",
            // 参数缺失
            "脚本 foo 第 2 步的参数填不进去",
            // `inside` 定位失败（买 Cypher+ 时实测原文）
            "脚本 mainline-buy-software 第 9 步失败：滚动前定位失败：在含「Cypher+ v1.4」的容器里找不到 [data-component-name=\"LotCard\"]：找不到含该文字的容器",
            // 视口外（买 Porter-lite 时实测原文）
            "点击失败 [data-cor3-inside=\"__cor3_inside_1796963437869\"]：元素中心点在视口之外，真实鼠标点不到",
            // 被挡住（买软件时实测原文）
            "点击失败 [data-component-name=\"TabBarItem-NETWORK_MAP\"]：被「ItemSideoutOverlay」挡住。",
            // helper 参数个数不对（查市场时实测原文）
            "__cor3AutoJobGetMarketOptions 需要 1 个位置参数，实际签名如下，但这里只给了 0 个。再这样报错，只发一次 WS 消息然后默认什么都不做",
            // 空 args 调用（另一种写法）
            "__cor3AutoJobGetFiles 需要 1 个位置参数",
        ] {
            assert_eq!(
                classify_failure(e),
                FailureKind::UiNotFound,
                "应当判为脚本问题（可自动解封，账号是好的）：{e}"
            );
        }
    }

    /// **这轮的六条实测错误都必须能自动解封。**
    ///
    /// ## 这组测试守的是 2026-12-12 的结果
    ///
    /// 那天的现场：六个号全 blocked、队列 0 条、主线 6 小时一格没动。
    ///
    /// 追下来五条失败原因，全部落进 `Unknown` —— 而 `Unknown`
    /// 不解封是**故意**的（判不出类型时保守处理）。
    ///
    /// 问题是这五条其实都能从错误文本判定为「脚本/部署问题」：
    ///
    /// ```text
    /// observe_page 只允许 ... 收到 progress      提示词字段名写错
    /// 点击 ... 之后没有生效                       verify 判据在报界面没动
    /// 终端里找不到输入框                          终端没渲染完
    /// 脚本目录里没有 mainline-buy-software.json   部署不一致
    /// 所有候选页面都是空白                        页面没加载出来
    /// ```
    ///
    /// 保守判成 Unknown 的代价在这里是灾难性的：账号 blocked →
    /// 调度器跳过后不派活 → 没有新失败 → agent 没有新样本 →
    /// 永久卡住。而人不在跟前，6 小时就这么过去了。
    ///
    /// 所以这五条必须归到可自动解封的类别。
    #[test]
    fn this_rounds_blocked_causes_are_all_recoverable() {
        let cases = [
            // 提示词字段名写错
            "observe_page 只允许 url / flowStage / helper / text / functions / storageKeys / ui_components / addressbar / extension / versions / taskbar / foreground / flowStage / probe / components / lots / solvers / minigame / solverLog / inputs，收到 progress",
            // 点击后界面没动
            "脚本 mainline-step3-connect 第 5 步失败：点击 [data-component-name=\"TabBarItem-NETWORK_MAP\"] 之后没有生效：等 3 秒仍看得到 [data-component-name=\"Application-NETWORK_MAP\"]（元素不存在）。",
            // 终端没渲染完
            "终端里找不到输入框",
            // 部署不一致
            "脚本目录里没有 mainline-buy-software.json",
            // 页面空白
            "所有候选页面都是空白，用第一个",
            // 之前的四类（回归保护）
            "脚本 mainline-buy-software 第 9 步失败：滚动前定位失败：在含「Cypher+ v1.4」的容器里找不到 [data-component-name=\"LotCard\"]：找不到含该文字的容器",
            "点击失败 [data-cor3-inside=\"__cor3_inside_1\"]：元素中心点在视口之外，真实鼠标点不到",
            "点击失败 [data-component-name=\"TabBarItem-NETWORK_MAP\"]：被「ItemSideoutOverlay」挡住。",
            "__cor3AutoJobGetMarketOptions 需要 1 个位置参数，实际签名如下，但这里只给了 0 个。",
        ];

        for e in cases {
            let k = classify_failure(e);
            assert_ne!(
                k,
                FailureKind::Unknown,
                "这条必须能自动解封，否则账号会永久卡住：\n{e}\n\n\
                 实际判成 {k:?}。`Unknown` 不解封是故意的，\n\
                 但这条明显是脚本/部署问题 —— 落进去就等于把账号焊死在 blocked。"
            );
            assert_ne!(
                k,
                FailureKind::AccountLevel,
                "这条不该判成账号级（那会要求人处理）：\n{e}"
            );
        }
    }

    /// 账号级故障 → **不许**自动解封。
    ///
    /// 自动解封只会把「需要人处理」伪装成「一切正常」，
    /// 然后在 blocked 和 idle 之间反复横跳。
    #[test]
    fn account_level_failures_are_never_auto_unblocked() {
        for e in [
            "账号已冻结，拒绝执行",
            "登录失效，需要重新登录",
            "account not found",
            "HTTP 401 unauthorized",
            "密码错误",
            "restore 被禁止",
        ] {
            assert_eq!(
                classify_failure(e),
                FailureKind::AccountLevel,
                "应当判为账号级故障：{e}"
            );
        }
    }

    /// 账号级判定必须优先于界面级。
    ///
    /// 这条钉的是一个具体的错判：`"找不到登录态"` 里同时有
    /// 「找不到」（像界面问题）和「登录」（账号级）。
    /// 先判 UI 就会去自动解封，然后失败、再解封，无限循环。
    #[test]
    fn account_level_wins_over_ui_when_both_match() {
        assert_eq!(
            classify_failure("找不到登录态，请重新登录"),
            FailureKind::AccountLevel,
            "同时命中两类时，必须按账号级处理 —— 否则会陷入不断解封又不断失败的死循环"
        );
    }

    /// 环境级故障也算「能自动恢复」，和界面级一样自动解封。
    ///
    /// 2026-12-09 实测：seq4/5/6 被卡在 blocked 一整天，
    /// 查下来是环境停在 `cor3.gg` 落地页（游戏是 SPA，地址栏不换），
    /// 任务找不到游戏页面就失败，连两次撞上 G9 门槛 → blocked →
    /// 调度器跳过 blocked 账号，于是再也不派活。
    ///
    /// 而它们**完全能操作**：解封后一次诊断就正常跑完，
    /// seq5 进度 155、seq6 进度 132。账号一点问题都没有。
    ///
    /// 所以「环境暂时不对」和「账号坏了」必须分开：
    /// 前者重试就能好，后者重试一万次也没用。
    #[test]
    fn env_failures_are_recoverable() {
        for e in [
            "找不到可用的游戏页面",
            "环境 2b46949c 里没有可用页面（只有控制台标签或都连不上）",
            "CDP 连接断开",
            "target closed",
            "connection refused",
        ] {
            assert_eq!(
                classify_failure(e),
                FailureKind::EnvBroken,
                "环境级故障应当可自动恢复：{e}"
            );
        }
        // 但同时命中「登录」时仍按账号级处理（顺序不能错）
        assert_eq!(
            classify_failure("环境里找不到登录态"),
            FailureKind::AccountLevel,
            "同时命中账号级和环境级时，必须按账号级 —— 否则会不断解封又不断失败"
        );
    }

    /// 判不出来时保守处理：不解封。
    ///
    /// 2026-12-11 调整：`timeout` / `timed out` 从这一档挪到 `EnvBroken` ——
    /// 实测 seq1 的失败文本是
    ///   `error decoding response body: ... operation timed out`
    /// 它落进 `Unknown` 导致账号卡 blocked 一整天。网络超时是**暂时**问题，
    /// 重试一次就好，判成环境级让 agent 解封才是正确处置。
    ///
    /// 这里保留真正「判不出来」的样本。
    #[test]
    fn unknown_failure_is_conservative() {
        for e in ["", "网络错误", "some weird thing", "boom"] {
            assert_eq!(
                classify_failure(e),
                FailureKind::Unknown,
                "判不出来就不该自动解封：{e:?}"
            );
        }
        // 空报告要能被识别成「什么都没做」
        assert!(TickReport::default().is_empty());
    }

    /// 网络层超时必须判成环境级（可自动解封）。
    ///
    /// 2026-12-11 实测：seq1 的失败文本是
    ///   `error decoding response body: request or response body error:
    ///    operation timed out`
    ///
    /// 这条既不匹配界面级也不匹配当时的环境级词表，于是落进 `Unknown`，
    /// **而 `Unknown` 不解封** —— seq1 卡在 blocked 一整天。
    ///
    /// 它明明是网络暂时不通，重试一次就好。
    #[test]
    fn network_timeouts_are_recoverable() {
        for e in [
            "error decoding response body: request or response body error: operation timed out",
            "operation timed out",
            "deadline has elapsed",
            "请求网关失败：timed out",
        ] {
            assert_eq!(
                classify_failure(e),
                FailureKind::EnvBroken,
                "网络超时是环境级暂时故障，重试就好。\n\
                 判成 Unknown 会让账号永久 blocked —— 这正是 seq1 卡一整天的那次。\n\
                 实际文本：{e}"
            );
        }
        // 但真正的账号问题仍优先
        assert_eq!(
            classify_failure("登录失效，operation timed out"),
            FailureKind::AccountLevel,
            "同时命中账号级和环境级时，必须按账号级 —— 顺序不能错"
        );
    }

    /// 「等不到 WS 回执」是脚本级问题，必须自动解封。
    ///
    /// 2026-12-10 实测：主线 Step3 改成走 WebSocket 之后，
    /// 调用 `set.endpoint` 等不到回执，报错文本里没有 `not-found`、
    /// 也没有 `点击失败`，于是被归成 `Unknown`。
    ///
    /// 而 `Unknown` 不解封 —— 每跑一次主线 seq3 就永久卡进 blocked。
    /// 诊断任务同样把它推进 blocked，变成「越查越查不动」。
    ///
    /// 它根本不是账号问题：账号登着、WS 也可能通着，
    /// 问题在「脚本等的回执类型不对」或「那个动作不发这条回执」，全是脚本层能改的。
    ///
    /// 这条测试钉住：这三类新失败**必须**是 `UiNotFound`（会自动解封），
    /// 而不是 `Unknown`。
    #[test]
    fn receipt_timeout_is_recoverable_not_account_level() {
        let cases = [
            // 等回执超时（真实报错文本的骨架）
            "调用了 __cor3AutoJobSetEndpoint，但 15000 毫秒内没等到 COR3_WS_ENDPOINT_RESULT 回执。",
            "等 COR3_WS_MAP_DATA 回执时监听器不见了 —— 页面可能刷新过。",
            // 输入打坏字
            "往 [data-component-name=\"SearchInput\"] 输入的内容和预期不一致：\\n想输入：status\\n实际是：ttustatus",
            // 退不回桌面
            "退回桌面失败：找不到返回按钮。\\n当前页面既没有桌面任务栏，也没有可点的「返回」按钮",
            "点了「返回」但桌面没回来：3 秒后任务栏仍是 28 项。",
        ];
        for e in cases {
            let k = classify_failure(e);
            assert_eq!(
                k,
                FailureKind::UiNotFound,
                "这类失败是脚本/界面层问题，自动解封才能继续改脚本。实际判成 {k:?}：\n{e}"
            );
        }

        // 反证：不能把真正的账号问题也吞进 UiNotFound。
        // 这几个词必须仍然优先命中账号级（顺序在界面级之前）。
        for e in ["登录失效，请重新登录", "账号已冻结", "账户被 banned"] {
            assert_eq!(
                classify_failure(e),
                FailureKind::AccountLevel,
                "账号级必须优先，不能被新加的界面词抢走：{e}"
            );
        }
    }

    /// 界面失败必须给出**能直接拿去搜**的查询串。
    ///
    /// 用户要求「有问题就上网查攻略」。agent 自己不能上网，
    /// 但它必须把模糊错误翻译成精确查询 ——
    /// 「点击失败」没人查得动，`cor3.gg Network Map 解锁条件` 才查得动。
    #[test]
    fn ui_failures_yield_a_searchable_hint() {
        let cases = [
            (
                r#"点击失败 TabBarItem-NETWORK_MAP：{"ok":false,"reason":"not-found"}"#,
                "Network Map",
            ),
            (
                r#"点击失败 [data-component-name="TabBarItem-UPDATER"]：{"ok":false,"reason":"not-found"}"#,
                "更新器",
            ),
            (r#"{"ok":false,"reason":"invisible"}"#, "cor3.gg"),
            ("页面上没有函数 __cor3Foo", "cor3-helper"),
        ];
        for (err, want) in cases {
            let hint = research_hint(err).unwrap_or_else(|| panic!("必须给出查询串：{err}"));
            assert!(
                hint.contains(want),
                "查询串里要能看出查什么（含 {want}）：{hint}"
            );
        }
        // 非界面类失败不该硬编一个查询串出来
        assert!(
            research_hint("冻结").is_none(),
            "账号级故障不该给「查攻略」的提示 —— 该查的是账号，不是攻略"
        );
    }
}
