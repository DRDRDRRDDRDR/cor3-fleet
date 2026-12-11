//! 护栏：每个动作执行前必须通过。规则编号与设计文档 §4.1 一一对应。
//!
//! 这里全部是纯逻辑，不碰网络和文件，便于测试。

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use cor3_common::{Action, GuardPolicy};

#[derive(Debug, Clone, PartialEq)]
pub enum Severity {
    Warn,
    Critical,
}

#[derive(Debug, Clone)]
pub struct GuardStop {
    pub rule: &'static str,
    pub severity: Severity,
    pub detail: String,
}

impl std::fmt::Display for GuardStop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.rule, self.detail)
    }
}

impl std::error::Error for GuardStop {}

impl GuardStop {
    fn critical(rule: &'static str, detail: impl Into<String>) -> Self {
        Self {
            rule,
            severity: Severity::Critical,
            detail: detail.into(),
        }
    }
    fn warn(rule: &'static str, detail: impl Into<String>) -> Self {
        Self {
            rule,
            severity: Severity::Warn,
            detail: detail.into(),
        }
    }
    pub fn is_critical(&self) -> bool {
        self.severity == Severity::Critical
    }
}

pub struct Guard {
    pub policy: GuardPolicy,
    action_count: u32,
    per_action: HashMap<String, u32>,
    per_click: HashMap<String, u32>,
    keys: VecDeque<Instant>,
    /// 最近几步页面上看到的文字，用于 G3 的二次确认拦截。
    recent_output: VecDeque<String>,
}

impl Guard {
    pub fn new(policy: GuardPolicy) -> Self {
        Self {
            policy,
            action_count: 0,
            per_action: HashMap::new(),
            per_click: HashMap::new(),
            keys: VecDeque::new(),
            recent_output: VecDeque::new(),
        }
    }

    pub fn set_policy(&mut self, policy: GuardPolicy) {
        self.policy = policy;
    }

    /// 每个任务开始前重置计数（保留最近的页面输出，它跨任务有意义）。
    pub fn begin_task(&mut self) {
        self.action_count = 0;
        self.per_action.clear();
        self.per_click.clear();
    }

    pub fn note_output(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.recent_output.push_back(text.to_string());
        while self.recent_output.len() > 3 {
            self.recent_output.pop_front();
        }
    }

    pub fn recent_output(&self) -> Vec<String> {
        self.recent_output.iter().cloned().collect()
    }

    /// 检查一个动作。返回 Err 表示必须停止任务。
    pub fn check(&mut self, action: &Action, frozen: bool) -> Result<(), GuardStop> {
        // G4 冻结账号：只允许观察
        if frozen && !action.is_observation() {
            return Err(GuardStop::critical(
                "G4",
                format!("账号已冻结，拒绝执行 {}", action.name()),
            ));
        }

        // G1 终端命令黑名单
        if let Action::TerminalCmd { cmd } = action {
            if let Some(word) = self.policy.denied_terminal(cmd) {
                return Err(GuardStop::critical(
                    "G1",
                    format!("终端命令被禁止：{cmd}（命中 {word}）"),
                ));
            }
        }

        // G2 / G3 输入内容
        if let Action::UiType { text, .. } = action {
            let recent = self.recent_output();
            if let Some(rule) = self.policy.dangerous_typing(text, &recent) {
                return Err(GuardStop::critical(rule, format!("拒绝输入该文本：{text}")));
            }
        }
        if let Action::HelperCall { func, .. } = action {
            if func.trim().is_empty() {
                return Err(GuardStop::critical("G2", "扩展函数名为空"));
            }
        }

        // G10 禁止刷新与导航：页面登录态靠指纹浏览器 profile 维持，
        // 任何刷新、跳转、开新标签都可能让游戏重新走授权，一律拒绝。
        if let Some(hit) = forbidden_reload(action) {
            return Err(GuardStop::critical(
                "G10",
                format!("拒绝会刷新或跳转页面的动作：{hit}"),
            ));
        }

        // G5 每任务动作总数
        self.action_count += 1;
        if self.action_count > self.policy.max_actions_per_task {
            return Err(GuardStop::warn(
                "G5",
                format!(
                    "本任务第 {} 个动作，超过上限 {}",
                    self.action_count, self.policy.max_actions_per_task
                ),
            ));
        }

        // G6 同一动作重复
        let sig = action.signature();
        let n = self.per_action.entry(sig.clone()).or_insert(0);
        *n += 1;
        if *n > self.policy.max_same_action {
            return Err(GuardStop::warn(
                "G6",
                format!("同一动作重复 {} 次：{sig}", *n),
            ));
        }

        // G7 同一位置点击
        if let Action::UiClick { selector, text, .. } = action {
            let key = selector
                .clone()
                .or_else(|| text.clone())
                .unwrap_or_else(|| "unknown".into());
            let c = self.per_click.entry(key.clone()).or_insert(0);
            *c += 1;
            if *c > self.policy.max_same_click {
                return Err(GuardStop::warn(
                    "G7",
                    format!("同一位置点击 {} 次：{key}", *c),
                ));
            }
        }

        Ok(())
    }

    /// G8 按键速率。每输入一个字符调用一次。
    pub fn note_keys(&mut self, n: usize) -> Result<(), GuardStop> {
        let now = Instant::now();
        for _ in 0..n {
            self.keys.push_back(now);
        }
        while let Some(front) = self.keys.front() {
            if now.duration_since(*front) > Duration::from_secs(60) {
                self.keys.pop_front();
            } else {
                break;
            }
        }
        if self.keys.len() as u32 > self.policy.max_keys_per_minute {
            return Err(GuardStop::warn(
                "G8",
                format!(
                    "每分钟按键 {} 次，超过上限 {}",
                    self.keys.len(),
                    self.policy.max_keys_per_minute
                ),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard() -> Guard {
        Guard::new(GuardPolicy::default())
    }

    #[test]
    fn g1_blocks_restore_allows_others() {
        let mut g = guard();
        let bad = Action::TerminalCmd {
            cmd: "restore".into(),
        };
        let hit = g.check(&bad, false).unwrap_err();
        assert_eq!(hit.rule, "G1");
        assert!(hit.is_critical());

        for cmd in ["status", "daily", "reboot", "connect 1.2.3.4", "my ID"] {
            let a = Action::TerminalCmd { cmd: cmd.into() };
            assert!(g.check(&a, false).is_ok(), "{cmd} 应当允许");
        }
    }

    #[test]
    fn g2_blocks_dangerous_text() {
        let mut g = guard();
        let a = Action::UiType {
            selector: "#input".into(),
            text: "please restore it".into(),
        };
        let hit = g.check(&a, false).unwrap_err();
        assert_eq!(hit.rule, "G2");
    }

    #[test]
    fn g3_blocks_confirm_after_warning() {
        let mut g = guard();
        g.note_output("WARNING: 此操作将永久删除你的所有进度，输入 y 确认");
        let a = Action::UiType {
            selector: "#input".into(),
            text: "y".into(),
        };
        let hit = g.check(&a, false).unwrap_err();
        assert_eq!(hit.rule, "G3");

        // 没有告警上下文时可以输入 y
        let mut g2 = guard();
        g2.note_output("今日任务完成");
        assert!(g2.check(&a, false).is_ok());
    }

    #[test]
    fn g4_freezes_non_observation() {
        let mut g = guard();
        let click = Action::UiClick {
            selector: Some("#a".into()),
            text: None,
            count: None,
            verify: None,
            inside: None,
            optional: false,
        };
        assert_eq!(g.check(&click, true).unwrap_err().rule, "G4");
        // 观察动作在冻结时仍允许
        assert!(g.check(&Action::ObserveStatus, true).is_ok());
    }

    #[test]
    fn g5_caps_actions_per_task() {
        let mut g = guard();
        g.policy.max_actions_per_task = 3;
        g.begin_task();
        for _ in 0..3 {
            g.check(&Action::ObserveShot { tag: None }, false).ok();
        }
        let hit = g
            .check(&Action::ObserveShot { tag: None }, false)
            .unwrap_err();
        // G6 会先触发（同动作 4 次，上限 5 之前），把 max_same_action 抬高只测 G5
        assert!(
            hit.rule == "G5" || hit.rule == "G6",
            "实际规则 {}",
            hit.rule
        );
    }

    #[test]
    fn g6_repeats_and_g7_clicks() {
        let mut g = guard();
        g.policy.max_same_action = 2;
        let a = Action::AppOpen {
            app: "TERMINAL".into(),
        };
        assert!(g.check(&a, false).is_ok());
        assert!(g.check(&a, false).is_ok());
        assert_eq!(g.check(&a, false).unwrap_err().rule, "G6");

        let mut g2 = guard();
        g2.policy.max_same_click = 1;
        let c = Action::UiClick {
            selector: Some("#x".into()),
            text: None,
            count: None,
            verify: None,
            inside: None,
            optional: false,
        };
        assert!(g2.check(&c, false).is_ok());
        assert_eq!(g2.check(&c, false).unwrap_err().rule, "G7");
    }

    #[test]
    fn g8_key_rate() {
        let mut g = guard();
        g.policy.max_keys_per_minute = 5;
        assert!(g.note_keys(3).is_ok());
        assert!(g.note_keys(3).is_err());
    }
}

/// G10 的判定：找出任何隐含刷新、导航、开新标签的动作。
///
/// 这不是"防手滑"，是防丢授权：游戏会话存在指纹浏览器的 profile 里，
/// 一旦刷新或跳转，有的页面会重新走一次授权流程，可能直接掉登录。
fn forbidden_reload(action: &Action) -> Option<String> {
    const BAD: [&str; 8] = [
        "reload",
        "refresh",
        "navigate",
        "location.href",
        "location.replace",
        "location.assign",
        "window.open",
        "goto(",
    ];
    match action {
        Action::HelperCall { func, args, .. } => {
            let s = format!("{func} {}", serde_json::to_string(args).unwrap_or_default())
                .to_lowercase();
            BAD.iter()
                .find(|k| s.contains(*k))
                .map(|k| format!("扩展函数调用里出现 {k}"))
        }
        Action::UiClick { selector, text, .. } => {
            let t = format!(
                "{} {}",
                text.clone().unwrap_or_default(),
                selector.clone().unwrap_or_default()
            );
            ["刷新", "重新加载", "重新载入", "重新登陆", "重新登录"]
                .iter()
                .find(|k| t.contains(*k))
                .map(|k| format!("点击目标含「{k}」"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod g10_tests {
    use super::*;
    use cor3_common::{Action, GuardPolicy};

    /// 与 `mod tests` 里同名的辅助函数。
    ///
    /// 两个测试模块各自持有一份，而不是共享：`mod tests` 是私有模块，
    /// 跨模块引用要开 `pub(crate)`，为了一个两行的构造函数把可见性放开不值得。
    fn guard() -> Guard {
        Guard::new(GuardPolicy::default())
    }

    #[test]
    fn g10_rejects_helper_that_reloads() {
        let mut g = Guard::new(GuardPolicy::default());
        let a = Action::HelperCall {
            func: "__cor3Refresh".into(),
            args: serde_json::json!([]),
            wait_for: None,
            wait_ms: None,
            allow_error: None,
        };
        let e = g.check(&a, false).unwrap_err();
        assert_eq!(e.rule, "G10");
    }

    #[test]
    fn g10_rejects_navigate_in_args() {
        let mut g = Guard::new(GuardPolicy::default());
        let a = Action::HelperCall {
            func: "__cor3Do".into(),
            args: serde_json::json!(["location.href = 'x'"]),
            wait_for: None,
            wait_ms: None,
            allow_error: None,
        };
        assert_eq!(g.check(&a, false).unwrap_err().rule, "G10");
    }

    #[test]
    fn g10_rejects_refresh_click_but_allows_normal_click() {
        let mut g = Guard::new(GuardPolicy::default());
        let bad = Action::UiClick {
            selector: None,
            text: Some("刷新页面".into()),
            count: None,
            verify: None,
            inside: None,
            optional: false,
        };
        assert_eq!(g.check(&bad, false).unwrap_err().rule, "G10");
        let ok = Action::UiClick {
            selector: None,
            text: Some("点击以靠近".into()),
            count: None,
            verify: None,
            inside: None,
            optional: false,
        };
        assert!(g.check(&ok, false).is_ok());
    }

    // =====================================================================
    // 以下为 04-TARGET §8.3 步骤 5 的验收记录：G1–G9 逐条触发 + 精确拦截
    // =====================================================================
    //
    // **为什么单独写一组**：上面那些测试是按功能写的，能证明「被拦住了」，
    // 但有两处不够当验收证据：
    //
    // 1. `g5_caps_actions_per_task` 断言的是 `hit.rule == "G5" || hit.rule == "G6"`。
    //    那只证明拦住，没证明是被 G5 拦的 —— 拿它当"G5 已验收"的理由站不住。
    // 2. 没有一份能直接对应「G1 到 G9 每条都有一次故意触发」这句话的清单。
    //
    // 这组测试的结构固定：**构造必然违规的动作 → 断言被拦 → 断言规则编号精确 →
    // 断言严重级别**。每条都排除掉其它规则的干扰（把别的阈值抬高），
    // 保证红就是这条规则红。

    /// 让 `unwrap_err` 带上「为什么本该被拦」的上下文，
    /// 否则失败信息只有 `Ok(...)`，看不出是哪条断言挂了。
    trait ExpectBlocked<T> {
        fn blocked(self, why: &str) -> GuardStop;
    }
    impl<T> ExpectBlocked<T> for Result<T, GuardStop> {
        fn blocked(self, why: &str) -> GuardStop {
            match self {
                Err(e) => e,
                Ok(_) => panic!("{why}，但护栏放行了"),
            }
        }
    }

    /// G1 验收：终端只拒 `restore`，其余一律放行。
    ///
    /// 「其余放行」和「拒 restore」同样重要 —— 用户明确要求「终端命令放开点」，
    /// 若把 `connect`/`reboot` 也拦了，那是把功能做坏，不是做安全。
    #[test]
    fn accept_g1_rejects_restore_only() {
        let mut g = guard();

        for cmd in ["restore", "RESTORE", "  restore  ", "Restore"] {
            let a = Action::TerminalCmd { cmd: cmd.into() };
            let hit = g.check(&a, false).blocked(&format!("G1 应拦住 {cmd:?}"));
            assert_eq!(hit.rule, "G1", "{cmd:?} 规则编号不对：{}", hit.rule);
            assert!(hit.is_critical(), "G1 是严重事件（节点暂停）");
        }

        for cmd in [
            "status",
            "daily",
            "reboot",
            "connect FD42:91AC:A:19",
            "my ID",
            "sys",
            "update reader fw.exe manual.txt KEY",
        ] {
            let a = Action::TerminalCmd { cmd: cmd.into() };
            assert!(
                g.check(&a, false).is_ok(),
                "{cmd:?} 不该被 G1 拦 —— 用户要求终端命令放开"
            );
        }
    }

    /// G2 验收：输入文字含危险词、或扩展函数名为空。
    /// 五个危险词逐个验，不抽样。
    #[test]
    fn accept_g2_rejects_dangerous_text() {
        for word in ["restore", "reset", "confirm", "delete", "wipe"] {
            let mut g = guard();
            let a = Action::UiType {
                selector: "#input".into(),
                text: format!("please {word} it"),
            };
            let hit = g.check(&a, false).blocked(&format!("G2 应拦住 {word}"));
            assert_eq!(hit.rule, "G2", "{word} 规则编号不对：{}", hit.rule);
            assert!(hit.is_critical(), "G2 是严重事件");
        }

        // 空函数名也归 G2
        let mut g = guard();
        let a = Action::HelperCall {
            func: "   ".into(),
            args: serde_json::json!([]),
            wait_for: None,
            wait_ms: None,
            allow_error: None,
        };
        assert_eq!(g.check(&a, false).blocked("空函数名应被拦").rule, "G2");

        // 正常文本不该拦
        let mut g2 = guard();
        let ok = Action::UiType {
            selector: "#input".into(),
            text: "coretech.corie".into(),
        };
        assert!(g2.check(&ok, false).is_ok(), "普通文本不该被 G2 拦");
    }

    /// G3 验收：单独的确认词 + 最近输出有告警上下文。
    ///
    /// 这是「防手滑」最后一道 —— `restore` 事故里命令敲进去后还要再敲 `y` 才生效，
    /// G3 就是拦那个 `y`。
    #[test]
    fn accept_g3_rejects_confirm_after_warning() {
        for warn in ["WARNING", "永久", "删除", "重置"] {
            for confirm in ["y", "yes", "确认", "确定", "ok"] {
                let mut g = guard();
                g.note_output(&format!("{warn}: 此操作不可撤销"));
                let a = Action::UiType {
                    selector: "#input".into(),
                    text: confirm.into(),
                };
                let hit = g
                    .check(&a, false)
                    .blocked(&format!("{warn} 之后输 {confirm:?} 应被拦"));
                assert_eq!(hit.rule, "G3", "{warn}/{confirm:?} 规则不对：{}", hit.rule);
                assert!(hit.is_critical(), "G3 是严重事件");
            }
        }

        // 没有告警上下文：y 是正常输入
        let mut g2 = guard();
        g2.note_output("今日任务完成");
        let a = Action::UiType {
            selector: "#input".into(),
            text: "y".into(),
        };
        assert!(
            g2.check(&a, false).is_ok(),
            "无告警时输 y 不该拦 —— 否则正常对话做不了"
        );

        // 有告警但输的不是确认词：放行
        let mut g3 = guard();
        g3.note_output("WARNING: 删除后无法恢复");
        let a = Action::UiType {
            selector: "#input".into(),
            text: "coretech.corie".into(),
        };
        assert!(g3.check(&a, false).is_ok(), "有告警时输普通内容不该拦");
    }

    /// G4 验收：冻结账号只能观察。
    /// 冻结是唯一由服务器下发的状态，一旦失效，冻结形同虚设。
    #[test]
    fn accept_g4_frozen_allows_observation_only() {
        let mut g = guard();
        let writes = vec![
            Action::UiClick {
                selector: Some("#a".into()),
                text: None,
                count: None,
                verify: None,
                inside: None,
                optional: false,
            },
            Action::UiType {
                selector: "#a".into(),
                text: "x".into(),
            },
            Action::AppOpen {
                app: "TERMINAL".into(),
            },
            Action::TerminalCmd {
                cmd: "status".into(),
            },
        ];
        for a in writes {
            let name = a.name();
            let hit = g
                .check(&a, true)
                .blocked(&format!("冻结账号不该允许 {name}"));
            assert_eq!(hit.rule, "G4", "冻结拦截规则不对：{}", hit.rule);
            assert!(hit.is_critical(), "G4 是严重事件");
        }

        // 观察动作必须放行，否则冻结的号连话都读不到
        let mut g2 = guard();
        for a in [
            Action::ObserveStatus,
            Action::ObserveShot { tag: None },
            Action::ObservePage {
                fields: vec!["url".into()],
            },
        ] {
            let name = a.name();
            assert!(g2.check(&a, true).is_ok(), "冻结时 {name} 必须仍可执行");
        }
    }

    /// G5 验收：动作总数上限，精确到 G5。
    /// 排除 G6/G7 干扰（把它们的阈值抬高），保证先撞的一定是 G5。
    #[test]
    fn accept_g5_caps_total_actions_precisely() {
        let mut g = guard();
        g.policy.max_actions_per_task = 3;
        g.policy.max_same_action = 100;
        g.policy.max_same_click = 100;
        g.begin_task();

        for i in 0..3 {
            let a = Action::ObserveShot {
                tag: Some(format!("s{i}")),
            };
            assert!(g.check(&a, false).is_ok(), "第 {i} 个动作应允许");
        }

        let over = Action::ObserveShot {
            tag: Some("s3".into()),
        };
        let hit = g.check(&over, false).blocked("超出动作数上限应被拦");
        assert_eq!(hit.rule, "G5", "必须是 G5（G6/G7 干扰已排除）");
        assert!(!hit.is_critical(), "G5 只让任务失败，不该停整个节点");
    }

    /// G6 验收：同一动作重复上限，精确到 G6。排除 G5 干扰。
    #[test]
    fn accept_g6_caps_same_action_precisely() {
        let mut g = guard();
        g.policy.max_same_action = 2;
        g.policy.max_actions_per_task = 100;
        g.begin_task();

        let a = Action::AppOpen {
            app: "MESSENGER".into(),
        };
        assert!(g.check(&a, false).is_ok(), "第 1 次应允许");
        assert!(g.check(&a, false).is_ok(), "第 2 次应允许");

        let hit = g.check(&a, false).blocked("第 3 次同动作应被拦");
        assert_eq!(hit.rule, "G6", "必须是 G6（G5 已排除）");
        assert!(!hit.is_critical(), "G6 只让任务失败");
    }

    /// G7 验收：同一位置点击上限，精确到 G7。排除 G5/G6 干扰。
    #[test]
    fn accept_g7_caps_same_click_precisely() {
        let mut g = guard();
        g.policy.max_same_click = 1;
        g.policy.max_actions_per_task = 100;
        g.policy.max_same_action = 100;
        g.begin_task();

        let c = Action::UiClick {
            selector: Some("#same-btn".into()),
            text: None,
            count: None,
            verify: None,
            inside: None,
            optional: false,
        };
        assert!(g.check(&c, false).is_ok(), "第 1 次点击应允许");

        let hit = g.check(&c, false).blocked("同位置第 2 次点击应被拦");
        assert_eq!(hit.rule, "G7", "必须是 G7（G5/G6 已排除）");
        assert!(!hit.is_critical(), "G7 只让任务失败");
    }

    /// G8 验收：每分钟按键上限。
    /// 后果与众不同：**暂停 60 秒后继续**，不是失败、不是停节点。
    #[test]
    fn accept_g8_caps_keys_per_minute() {
        let mut g = guard();
        g.policy.max_keys_per_minute = 5;

        assert!(g.note_keys(3).is_ok(), "3 次按键应允许");
        let hit = g.note_keys(3).blocked("累计 6 次超上限 5，应被拦");
        assert_eq!(hit.rule, "G8", "规则编号不对：{}", hit.rule);
        assert!(!hit.is_critical(), "G8 只暂停 60 秒，不该停节点");
    }

    /// G9 验收：**它不是节点护栏，是服务器侧的账号状态判定**。
    ///
    /// 这条测试的价值在于把分工写成可检查的事实：
    /// 谁要在 `guard.rs` 里找 G9 会找不到，然后误以为没实现。
    /// 实际上 G9 判的是「账号连续 2 个任务没进展」，依据是任务回执，
    /// 只有服务器看得到，节点看不到。真在节点里也加一份会变成两处判定、两个结论。
    #[test]
    fn accept_g9_lives_on_server_side() {
        let guard_src = include_str!("guard.rs");
        assert!(
            !guard_src.contains("\"G9\""),
            "G9 不该出现在 guard.rs —— 它要看任务历史，节点看不到"
        );
        let store_src = include_str!("../../server/src/store.rs");
        assert!(
            store_src.contains("max_no_progress"),
            "G9 的阈值必须来自 policy.max_no_progress"
        );
        assert!(
            store_src.contains("\"blocked\""),
            "G9 的后果是把账号推进 blocked"
        );
    }

    /// 严重级别必须与 04 §4.1 表格一致。
    ///
    /// 级别配错后果差别极大：Critical 会让**整个节点暂停、服务器全局暂停**，
    /// Warn 只让一个任务失败。配错要么把系统停死，要么让危险动作溜过去。
    #[test]
    fn accept_severity_matches_target_document() {
        // 文档写「严重事件：拒绝执行，节点暂停」的是 G1–G4
        let mut g = guard();
        let cases: Vec<(&str, Action, bool)> = vec![
            (
                "G1",
                Action::TerminalCmd {
                    cmd: "restore".into(),
                },
                false,
            ),
            (
                "G2",
                Action::UiType {
                    selector: "#i".into(),
                    text: "wipe".into(),
                },
                false,
            ),
            (
                "G4",
                Action::UiClick {
                    selector: Some("#a".into()),
                    text: None,
                    count: None,
                    verify: None,
                    inside: None,
                    optional: false,
                },
                true,
            ),
        ];
        for (want, a, frozen) in cases {
            let hit = g.check(&a, frozen).blocked(want);
            assert_eq!(hit.rule, want);
            assert_eq!(
                hit.severity,
                Severity::Critical,
                "{want} 必须是 Critical —— 04 文档写的是「节点暂停」"
            );
        }
    }
}
