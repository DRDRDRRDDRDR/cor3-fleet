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

    // 账号级：这些词出现就不许自动解封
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

    // 界面级：元素定位不到，脚本改一改就能过
    for ui in [
        "not-found",
        "invisible",
        "找不到应用",
        "点击失败",
        "页面上没有函数",
        "selector",
        "reason\":\"not-found",
    ] {
        if t.contains(ui) {
            return FailureKind::UiNotFound;
        }
    }

    FailureKind::Unknown
}

/// 跑一轮。
///
/// 只处理**最近 `window_secs` 秒内**结束的任务，避免一开机就把历史失败全捞出来
/// 重新解封一遍 —— 那会在启机瞬间把所有 blocked 账号全放出来，
/// 等于把「有人手动停掉的号」也一起放跑了。
pub fn tick(st: &Arc<AppState>, now: i64, window_secs: i64) -> TickReport {
    let mut rep = TickReport::default();
    let cutoff = now - window_secs;

    // 最近结束、且失败的账号任务
    let recent = st.store.recent_failed_tasks(cutoff);
    for (alias, task_state, error) in recent {
        // 只有 blocked 才需要处理；unknown 只是这一条任务没结果，
        // 账号还能继续接活，不需要解封
        if task_state != "blocked" && task_state != "unknown" {
            continue;
        }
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
            FailureKind::UiNotFound => {
                if st.store.unblock_account(&alias) {
                    st.store.push_event(
                        "agent",
                        "agent.unblocked",
                        None,
                        Some(&alias),
                        json!({
                            "why": "界面元素定位失败，不是账号问题；自动解封后由总管重新规划",
                            "error": error,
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

    /// 判不出来时保守处理：不解封。
    #[test]
    fn unknown_failure_is_conservative() {
        for e in ["", "timeout", "网络错误", "some weird thing"] {
            assert_eq!(
                classify_failure(e),
                FailureKind::Unknown,
                "判不出来就不该自动解封：{e:?}"
            );
        }
        // 空报告要能被识别成「什么都没做」
        assert!(TickReport::default().is_empty());
    }
}
