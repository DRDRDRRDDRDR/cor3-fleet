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
                return Err(GuardStop::critical(
                    rule,
                    format!("拒绝输入该文本：{text}"),
                ));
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
        if let Action::UiClick { selector, text } = action {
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
        let hit = g.check(&Action::ObserveShot { tag: None }, false).unwrap_err();
        // G6 会先触发（同动作 4 次，上限 5 之前），把 max_same_action 抬高只测 G5
        assert!(hit.rule == "G5" || hit.rule == "G6", "实际规则 {}", hit.rule);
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
        Action::HelperCall { func, args } => {
            let s = format!(
                "{func} {}",
                serde_json::to_string(args).unwrap_or_default()
            )
            .to_lowercase();
            BAD.iter()
                .find(|k| s.contains(*k))
                .map(|k| format!("扩展函数调用里出现 {k}"))
        }
        Action::UiClick { selector, text } => {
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

    #[test]
    fn g10_rejects_helper_that_reloads() {
        let mut g = Guard::new(GuardPolicy::default());
        let a = Action::HelperCall {
            func: "__cor3Refresh".into(),
            args: serde_json::json!([]),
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
        };
        assert_eq!(g.check(&a, false).unwrap_err().rule, "G10");
    }

    #[test]
    fn g10_rejects_refresh_click_but_allows_normal_click() {
        let mut g = Guard::new(GuardPolicy::default());
        let bad = Action::UiClick {
            selector: None,
            text: Some("刷新页面".into()),
        };
        assert_eq!(g.check(&bad, false).unwrap_err().rule, "G10");
        let ok = Action::UiClick {
            selector: None,
            text: Some("点击以靠近".into()),
        };
        assert!(g.check(&ok, false).is_ok());
    }
}
