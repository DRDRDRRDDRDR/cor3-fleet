//! 节点与服务器共用的数据结构和规则。
//!
//! 这里只有数据定义与纯函数。任何需要网络、文件、进程的逻辑都不放在这个 crate，
//! 这样节点可以脱离服务器单独做单元测试。

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: u32 = 1;

// ---------------------------------------------------------------------------
// 动作
// ---------------------------------------------------------------------------

/// 节点会执行的全部动作。这是一个封闭集合：任务里出现别的名字，服务器和节点都拒绝。
///
/// 刻意没有「执行任意代码」「执行系统命令」这类动作。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    /// 在游戏终端输入 `status`，读出余额与名望。
    ObserveStatus,
    /// 截图。
    ObserveShot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tag: Option<String>,
    },
    /// 读取页面上的只读信息。
    ObservePage {
        #[serde(default)]
        fields: Vec<String>,
    },
    /// 打开游戏内的应用。
    AppOpen { app: String },
    /// 关闭游戏内的应用。
    AppClose { app: String },
    /// 在终端输入一条命令。是否允许由护栏 G1 判断。
    TerminalCmd { cmd: String },
    /// 点击一个界面元素。
    UiClick {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// 在输入框里输入文字。先聚焦，再逐字符发送按键。
    UiType { selector: String, text: String },
    /// 调用浏览器扩展提供的函数。
    HelperCall {
        #[serde(rename = "fn")]
        func: String,
        #[serde(default)]
        args: Value,
    },
    /// 触发浏览器扩展里已经写好的一个工作流。
    ///
    /// `kind` 是封闭集合，只有下面五种，不接受自由文本：
    /// `auto_jobs` 自动接单并解任务、`valuable_seller` 卖值钱物品、
    /// `collect_all` 收远征与佣兵、`refresh_markets` 刷新四个市场数据、
    /// `keep_alive` 防挂机保活。
    ExtTrigger { kind: String },
    /// 执行已审核的脚本。脚本在节点侧展开为基本动作。
    Playbook {
        name: String,
        #[serde(default)]
        args: Value,
    },
    /// 等待。
    Wait { ms: u64 },
}

impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Action::ObserveStatus => "observe_status",
            Action::ObserveShot { .. } => "observe_shot",
            Action::ObservePage { .. } => "observe_page",
            Action::AppOpen { .. } => "app_open",
            Action::AppClose { .. } => "app_close",
            Action::TerminalCmd { .. } => "terminal_cmd",
            Action::UiClick { .. } => "ui_click",
            Action::UiType { .. } => "ui_type",
            Action::HelperCall { .. } => "helper_call",
            Action::ExtTrigger { .. } => "ext_trigger",
            Action::Playbook { .. } => "playbook",
            Action::Wait { .. } => "wait",
        }
    }

    /// 扩展工作流的封闭清单。
    pub const EXT_TRIGGERS: [&'static str; 5] = [
        "auto_jobs",
        "valuable_seller",
        "collect_all",
        "refresh_markets",
        "keep_alive",
    ];

    /// 只观察、不改变游戏状态的动作。
    pub fn is_observation(&self) -> bool {
        matches!(
            self,
            Action::ObserveStatus
                | Action::ObserveShot { .. }
                | Action::ObservePage { .. }
                | Action::Wait { .. }
        )
    }

    /// 用于「同一动作重复次数」计数的签名。
    pub fn signature(&self) -> String {
        match self {
            Action::ObserveStatus => "observe_status".into(),
            Action::ObserveShot { tag } => format!("observe_shot:{}", tag.clone().unwrap_or_default()),
            Action::ObservePage { fields } => format!("observe_page:{}", fields.join(",")),
            Action::AppOpen { app } => format!("app_open:{app}"),
            Action::AppClose { app } => format!("app_close:{app}"),
            Action::TerminalCmd { cmd } => format!("terminal_cmd:{}", cmd.trim().to_lowercase()),
            Action::UiClick { selector, text } => format!(
                "ui_click:{}:{}",
                selector.clone().unwrap_or_default(),
                text.clone().unwrap_or_default()
            ),
            Action::UiType { selector, text } => {
                format!("ui_type:{selector}:{}", text.chars().take(32).collect::<String>())
            }
            Action::HelperCall { func, .. } => format!("helper_call:{func}"),
            Action::ExtTrigger { kind } => format!("ext_trigger:{kind}"),
            Action::Playbook { name, .. } => format!("playbook:{name}"),
            Action::Wait { ms } => format!("wait:{ms}"),
        }
    }
}

// ---------------------------------------------------------------------------
// 脚本参数
// ---------------------------------------------------------------------------

/// 把脚本里的 `${名字}` 换成调用方给的参数。
///
/// 三条规则，够用但不多：
/// - 整个字符串就是一个占位符（`"${jobId}"`）时，原样取参数值，数字/数组/对象都保留类型，
///   这样 `helper_call` 的 `args` 才能把单号按原类型传进去。
/// - 占位符夹在文字里（`"接 ${jobId} 这一单"`）时按文字拼接，数字也转成文字。
/// - 取不到的参数 → 返回 `Ok(None)`，由调用方跳过这一步。
///   同一个脚本因此既能「只刷新市场」，也能在总管给了单号时“刷新 → 接单 → 完成”，
///   不用维护两份几乎一样的脚本。
///
/// 参数放在了非文字字段（例如把对象塞进 `text`）会解析失败，返回 `Err` 而不是悄悄跳过，
/// 免得脚本少跑一步却看着像成功。
pub fn fill_args(action: &Action, args: &Value) -> Result<Option<Action>, serde_json::Error> {
    let raw = serde_json::to_value(action)?;
    let Some(filled) = fill_value(&raw, args) else {
        return Ok(None);
    };
    serde_json::from_value(filled).map(Some)
}

fn fill_value(v: &Value, args: &Value) -> Option<Value> {
    match v {
        Value::String(s) => fill_str(s, args),
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(fill_value(it, args)?);
            }
            Some(Value::Array(out))
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, it) in map {
                out.insert(k.clone(), fill_value(it, args)?);
            }
            Some(Value::Object(out))
        }
        other => Some(other.clone()),
    }
}

fn fill_str(s: &str, args: &Value) -> Option<Value> {
    // 整串就是一个占位符：保留原类型
    if let Some(inner) = s.strip_prefix("${").and_then(|r| r.strip_suffix('}')) {
        if !inner.is_empty() && !inner.contains('}') && !inner.contains("${") {
            return args.get(inner).cloned();
        }
    }

    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("${") {
        let tail = &rest[start + 2..];
        // 没闭合的 `${` 当普通文字，不吞掉后面的内容
        let Some(end) = tail.find('}') else { break };
        let name = &tail[..end];
        out.push_str(&rest[..start]);
        out.push_str(&scalar_text(args.get(name)?));
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Some(Value::String(out))
}

fn scalar_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// 任务
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Daily,
    Market,
    Mainline,
    Observe,
}

impl TaskKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskKind::Daily => "daily",
            TaskKind::Market => "market",
            TaskKind::Mainline => "mainline",
            TaskKind::Observe => "observe",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Queued,
    Running,
    Done,
    Failed,
    Blocked,
    /// 执行到一半出错，无法确定是否已经对游戏产生写入。绝不自动重发。
    Unknown,
    /// 排队中就被撤销，从未下发到节点。不算失败，不进连续无进展计数。
    Cancelled,
}

impl TaskState {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskState::Queued => "queued",
            TaskState::Running => "running",
            TaskState::Done => "done",
            TaskState::Failed => "failed",
            TaskState::Blocked => "blocked",
            TaskState::Unknown => "unknown",
            TaskState::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => TaskState::Queued,
            "running" => TaskState::Running,
            "done" => TaskState::Done,
            "failed" => TaskState::Failed,
            "blocked" => TaskState::Blocked,
            "unknown" => TaskState::Unknown,
            "cancelled" => TaskState::Cancelled,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub request_key: String,
    pub account: String,
    pub kind: TaskKind,
    pub actions: Vec<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<Value>,
    #[serde(default = "default_max_actions")]
    pub max_actions: u32,
}

fn default_max_actions() -> u32 {
    60
}

impl Task {
    /// 动作数量是否超过任务自带的上限，或超过策略上限。
    pub fn too_long(&self, policy_max: u32) -> bool {
        let limit = self.max_actions.min(policy_max);
        self.actions.len() as u32 > limit
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline: Option<String>,
    pub at: i64,
}

// ---------------------------------------------------------------------------
// 账号
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountMode {
    Automation,
    Disabled,
}

impl AccountMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            AccountMode::Automation => "automation",
            AccountMode::Disabled => "disabled",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "disabled" => AccountMode::Disabled,
            _ => AccountMode::Automation,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountState {
    Idle,
    Running,
    Blocked,
    Cooldown,
}

impl AccountState {
    pub fn as_str(&self) -> &'static str {
        match self {
            AccountState::Idle => "idle",
            AccountState::Running => "running",
            AccountState::Blocked => "blocked",
            AccountState::Cooldown => "cooldown",
        }
    }
}

/// 节点每次心跳上报的一项：某个账号环境现在是否健康。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub account: String,
    pub env_id: String,
    pub cdp_up: bool,
    pub helper_loaded: bool,
    pub alarm_count: u32,
    pub url: String,
    pub at: i64,
}

// ---------------------------------------------------------------------------
// 护栏策略
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardPolicy {
    pub version: u32,
    pub max_actions_per_task: u32,
    pub max_same_action: u32,
    pub max_same_click: u32,
    pub max_keys_per_minute: u32,
    pub max_no_progress: u32,
    /// 终端命令黑名单。命中即拒绝（G1）。默认只有 restore。
    pub deny_terminal: Vec<String>,
    /// 要输入的文字里出现这些词即拒绝（G2）。
    pub danger_words: Vec<String>,
    /// 单独的确认词（G3 的一部分）。
    pub confirm_words: Vec<String>,
    /// 最近页面输出里出现这些词时，确认词被拒（G3）。
    pub warning_words: Vec<String>,
    pub allowed_apps: Vec<String>,
}

impl Default for GuardPolicy {
    fn default() -> Self {
        Self {
            version: 1,
            max_actions_per_task: 60,
            max_same_action: 5,
            max_same_click: 5,
            max_keys_per_minute: 120,
            max_no_progress: 2,
            deny_terminal: vec!["restore".into()],
            danger_words: vec![
                "restore".into(),
                "reset".into(),
                "confirm".into(),
                "delete".into(),
                "wipe".into(),
            ],
            confirm_words: vec![
                "y".into(),
                "yes".into(),
                "确认".into(),
                "确定".into(),
                "ok".into(),
            ],
            warning_words: vec![
                "warning".into(),
                "永久".into(),
                "删除".into(),
                "重置".into(),
            ],
            allowed_apps: vec![
                "TERMINAL".into(),
                "GAME_CENTER".into(),
                "MESSENGER".into(),
                "LOADOUT".into(),
                "MARKET".into(),
            ],
        }
    }
}

impl GuardPolicy {
    /// G1：终端命令是否被拒绝。只看第一个词，忽略大小写。
    pub fn denied_terminal(&self, cmd: &str) -> Option<String> {
        let normalized = cmd.trim().to_lowercase();
        let first = normalized.split_whitespace().next().unwrap_or("");
        self.deny_terminal
            .iter()
            .find(|w| first == w.to_lowercase() || normalized == w.to_lowercase())
            .cloned()
    }

    /// G2 + G3：要输入的文字是否危险。
    /// `recent` 是最近三步页面上看到的文字。
    pub fn dangerous_typing(&self, text: &str, recent: &[String]) -> Option<&'static str> {
        let normalized = text.trim().to_lowercase();
        if normalized.is_empty() {
            return None;
        }
        // G2
        for w in &self.danger_words {
            if normalized.contains(&w.to_lowercase()) {
                return Some("G2");
            }
        }
        // G3：单独的确认词，且最近输出里有告警字样
        let is_confirm = self
            .confirm_words
            .iter()
            .any(|w| normalized == w.to_lowercase());
        if is_confirm {
            let haystack = recent.join(" ").to_lowercase();
            if self
                .warning_words
                .iter()
                .any(|w| haystack.contains(&w.to_lowercase()))
            {
                return Some("G3");
            }
        }
        None
    }

    pub fn app_allowed(&self, app: &str) -> bool {
        self.allowed_apps
            .iter()
            .any(|a| a.eq_ignore_ascii_case(app.trim()))
    }
}

// ---------------------------------------------------------------------------
// 节点 ↔ 服务器 消息
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum NodeMsg {
    #[serde(rename_all = "camelCase")]
    Hello {
        node_id: String,
        version: String,
        policy_version: u32,
    },
    #[serde(rename_all = "camelCase")]
    Beat { at: i64, snapshots: Vec<Snapshot> },
    Claim,
    #[serde(rename_all = "camelCase")]
    Progress {
        task_id: String,
        step: u32,
        note: String,
        #[serde(default)]
        evidence: Vec<Evidence>,
    },
    #[serde(rename_all = "camelCase")]
    Receipt {
        task_id: String,
        state: TaskState,
        result: Value,
        #[serde(default)]
        evidence: Vec<Evidence>,
        /// 节点本地的回执序号，服务器用它在 ack 里确认。
        seq: i64,
    },
    #[serde(rename_all = "camelCase")]
    Guard {
        level: String,
        rule: String,
        #[serde(default)]
        task_id: Option<String>,
        #[serde(default)]
        account: Option<String>,
        detail: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    /// 对 claim 的应答。
    #[serde(rename_all = "camelCase")]
    Task {
        #[serde(default)]
        task: Option<Task>,
    },
    #[serde(rename_all = "camelCase")]
    Control { op: String, #[serde(default)] task_id: Option<String> },
    #[serde(rename_all = "camelCase")]
    Policy { policy: GuardPolicy },
    #[serde(rename_all = "camelCase")]
    Ack { seq: i64 },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}

// ---------------------------------------------------------------------------
// 工具
// ---------------------------------------------------------------------------

/// 粗略估算 token 数：中文按字符算，英文按四字符一个。只用于「输入太长直接拒绝」。
pub fn approx_tokens(text: &str) -> usize {
    let mut cjk = 0usize;
    let mut other = 0usize;
    for ch in text.chars() {
        if ch as u32 >= 0x2E80 {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    cjk + other / 4 + 1
}

/// 单个动作是否踩到策略红线（G1 终端黑名单、应用白名单、扩展工作流封闭清单、等待上限）。
///
/// 任务与脚本共用这一份：以前只有任务校验，脚本里的 `restore` 要靠节点执行到那一步才被
/// 护栏拦下——部署时少拷一个文件之类的错，能一路跑到任务跑起来才发现。
pub fn check_action(action: &Action, policy: &GuardPolicy) -> Result<(), String> {
    match action {
        Action::TerminalCmd { cmd } if policy.denied_terminal(cmd).is_some() => {
            return Err(format!("终端命令被禁止：{cmd}"));
        }
        Action::AppOpen { app } | Action::AppClose { app } if !policy.app_allowed(app) => {
            return Err(format!("应用不在允许列表：{app}"));
        }
        Action::ExtTrigger { kind } if !Action::EXT_TRIGGERS.contains(&kind.as_str()) => {
            return Err(format!("未知的扩展工作流：{kind}"));
        }
        Action::Wait { ms } if *ms > 60_000 => return Err("等待时间超过 60 秒".into()),
        _ => {}
    }
    Ok(())
}

/// 校验任务的动作与账号模式是否合法。服务器入队前和节点执行前都会调用。
pub fn validate_task(task: &Task, policy: &GuardPolicy, account_frozen: bool) -> Result<(), String> {
    if task.actions.is_empty() {
        return Err("任务没有任何动作".into());
    }
    if task.too_long(policy.max_actions_per_task) {
        return Err(format!(
            "动作数 {} 超过上限 {}",
            task.actions.len(),
            policy.max_actions_per_task.min(task.max_actions)
        ));
    }
    for a in &task.actions {
        check_action(a, policy)?;
        if account_frozen && !a.is_observation() {
            return Err(format!("账号已冻结，不允许动作 {}", a.name()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 脚本
// ---------------------------------------------------------------------------

/// 脚本文件的扩展名。节点执行器只会拼 `<名字>.json`。
pub const PLAYBOOK_EXT: &str = "json";

/// 从文件名取脚本名（去掉 `.json`），只认这一个扩展名，大小写不敏感。
///
/// 服务器列名字给总管看、节点展开脚本，两边必须用同一套规则：服务器多列一个
/// `.yaml`，总管就会派一个节点根本读不到的脚本，跑起来是「跳过 N 步」而不是报错。
pub fn playbook_stem(file_name: &str) -> Option<&str> {
    let (stem, ext) = file_name.rsplit_once('.')?;
    if stem.is_empty() || !ext.eq_ignore_ascii_case(PLAYBOOK_EXT) {
        return None;
    }
    Some(stem)
}

/// 解析一份脚本正文（`playbooks/<名字>.json` 的全部内容），顺便按动作表校验。
///
/// 纯字符串处理：目录怎么遍历、报错怎么打由调用方决定，服务器测试与节点自检因此共用同一套规则。
///
/// 拒绝的四种情况，都是「不拦就会跑起来才发现」的：
/// - 解析失败 / 空脚本 —— 部署时少拷、拷坏，只会在跑任务时变成「脚本一步都没跑」；
/// - 踩到动作红线（`restore`、不在白名单的应用、未知扩展工作流、等待超 60 秒）；
/// - 脚本里再套脚本：执行器没有递归深度上限，脚本 A 调 A 会一直转，只能等任务超时回收；
/// - 步骤多到离谱（> 60）：护栏按任务算的上限是 60 个动作，脚本展开后直接超标。
pub fn validate_playbook(raw: &str, policy: &GuardPolicy) -> Result<Vec<Action>, String> {
    let steps: Vec<Action> =
        serde_json::from_str(raw).map_err(|e| format!("解析失败：{e}"))?;
    if steps.is_empty() {
        return Err("脚本里一步都没有".into());
    }
    if steps.len() > policy.max_actions_per_task as usize {
        return Err(format!(
            "{} 步，超过单任务动作上限 {}",
            steps.len(),
            policy.max_actions_per_task
        ));
    }
    for (i, step) in steps.iter().enumerate() {
        if let Action::Playbook { name: inner, .. } = step {
            return Err(format!(
                "第 {i} 步又调用脚本 {inner}：脚本不许套脚本（执行器没有递归上限）"
            ));
        }
        check_action(step, policy).map_err(|e| format!("第 {i} 步：{e}"))?;
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_roundtrip() {
        let a = Action::TerminalCmd {
            cmd: "daily".into(),
        };
        let j = serde_json::to_value(&a).unwrap();
        assert_eq!(j["do"], "terminal_cmd");
        assert_eq!(j["cmd"], "daily");
        let back: Action = serde_json::from_value(j).unwrap();
        assert_eq!(a, back);
    }

    #[test]
    fn helper_call_uses_fn_key() {
        let a = Action::HelperCall {
            func: "__cor3RefreshAllMarketsSequential".into(),
            args: Value::Null,
        };
        let j = serde_json::to_value(&a).unwrap();
        assert_eq!(j["fn"], "__cor3RefreshAllMarketsSequential");
    }

    #[test]
    fn terminal_blacklist_only_restore() {
        let p = GuardPolicy::default();
        assert!(p.denied_terminal("restore").is_some());
        assert!(p.denied_terminal("  RESTORE ").is_some());
        assert!(p.denied_terminal("restore now").is_some());
        assert!(p.denied_terminal("status").is_none());
        assert!(p.denied_terminal("connect 1.2.3.4").is_none());
        assert!(p.denied_terminal("whatever-new-command").is_none());
    }

    #[test]
    fn typing_danger_and_confirm() {
        let p = GuardPolicy::default();
        assert_eq!(p.dangerous_typing("restore", &[]), Some("G2"));
        assert_eq!(
            p.dangerous_typing("y", &["WARNING: 此操作将永久删除".into()]),
            Some("G3")
        );
        // 没有告警上下文时，单个 y 是允许的（例如回答普通提问）
        assert_eq!(p.dangerous_typing("y", &["任务完成".into()]), None);
        assert_eq!(p.dangerous_typing("Chris", &[]), None);
    }

    #[test]
    fn task_validation() {
        let p = GuardPolicy::default();
        let mut t = Task {
            id: "t1".into(),
            request_key: "k".into(),
            account: "seq1".into(),
            kind: TaskKind::Daily,
            actions: vec![Action::ObserveStatus],
            expect: None,
            max_actions: 60,
        };
        assert!(validate_task(&t, &p, false).is_ok());
        assert!(validate_task(&t, &p, true).is_ok()); // 观察动作在冻结时也允许

        t.actions.push(Action::TerminalCmd {
            cmd: "restore".into(),
        });
        assert!(validate_task(&t, &p, false).is_err());
    }

    #[test]
    fn message_wire_format() {
        let m = NodeMsg::Beat {
            at: 1,
            snapshots: vec![],
        };
        let j = serde_json::to_value(&m).unwrap();
        assert_eq!(j["t"], "beat");
        let t = ServerMsg::Ack { seq: 7 };
        assert_eq!(serde_json::to_value(&t).unwrap()["t"], "ack");
    }

    #[test]
    fn fill_args_keeps_placeholder_type() {
        let a = Action::HelperCall {
            func: "__cor3AutoJobTake".into(),
            args: serde_json::json!(["${jobId}"]),
        };
        let out = fill_args(&a, &serde_json::json!({ "jobId": 42 }))
            .unwrap()
            .unwrap();
        match out {
            Action::HelperCall { args, .. } => assert_eq!(args, serde_json::json!([42])),
            other => panic!("动作变了：{other:?}"),
        }
    }

    #[test]
    fn fill_args_interpolates_text() {
        let a = Action::UiType {
            selector: "#search".into(),
            text: "接 ${jobId} 这一单".into(),
        };
        let out = fill_args(&a, &serde_json::json!({ "jobId": "J-9" }))
            .unwrap()
            .unwrap();
        assert_eq!(
            out,
            Action::UiType {
                selector: "#search".into(),
                text: "接 J-9 这一单".into()
            }
        );
    }

    /// 缺参数时整步跳过，而不是把 `${jobId}` 原样送进页面。
    #[test]
    fn fill_args_skips_step_without_arg() {
        let a = Action::HelperCall {
            func: "__cor3AutoJobTake".into(),
            args: serde_json::json!(["${jobId}"]),
        };
        assert!(fill_args(&a, &serde_json::json!({})).unwrap().is_none());
        assert!(fill_args(&a, &Value::Null).unwrap().is_none());
    }

    /// 没有占位符的步骤必须原样保留，不能被拼坏。
    #[test]
    fn fill_args_leaves_plain_action_alone() {
        let a = Action::TerminalCmd {
            cmd: "daily".into(),
        };
        assert_eq!(fill_args(&a, &serde_json::json!({"x": 1})).unwrap(), Some(a.clone()));
        // 没闭合的 `${` 当普通文字
        let b = Action::UiType {
            selector: "#a".into(),
            text: "价格 ${100".into(),
        };
        assert_eq!(fill_args(&b, &Value::Null).unwrap(), Some(b));
    }

    // --- 脚本校验 ---------------------------------------------------------

    fn policy() -> GuardPolicy {
        GuardPolicy::default()
    }

    /// 脚本名的规则：只有 `.json` 算脚本，大小写不敏感的只是扩展名。
    ///
    /// 服务器拿它列名字给总管，节点拿它判断「这个文件要不要当脚本读」，
    /// 两边必须一模一样，否则就会出现「总管看得到、节点跑不了」。
    #[test]
    fn playbook_stem_takes_only_json() {
        assert_eq!(playbook_stem("daily-ops.json"), Some("daily-ops"));
        assert_eq!(playbook_stem("market.JSON"), Some("market"));
        assert_eq!(playbook_stem("with.dot.json"), Some("with.dot"));
        assert_eq!(playbook_stem("notes.md"), None);
        assert_eq!(playbook_stem("legacy.yaml"), None);
        assert_eq!(playbook_stem("noext"), None);
        assert_eq!(playbook_stem(".json"), None, "只有扩展名没有名字的不算");
    }

    #[test]
    fn playbook_accepts_real_shaped_script() {
        let raw = r#"[
            {"do":"observe_status"},
            {"do":"ext_trigger","kind":"refresh_markets"},
            {"do":"wait","ms":20000},
            {"do":"helper_call","fn":"__cor3AutoJobTake","args":["${jobId}"]}
        ]"#;
        let steps = validate_playbook(raw, &policy()).expect("合法脚本不该被拒");
        assert_eq!(steps.len(), 4);
        // 解析出来的就是执行器要跑的东西，参数占位原样留着等调用方填
        match &steps[3] {
            Action::HelperCall { args, .. } => assert_eq!(args, &serde_json::json!(["${jobId}"])),
            other => panic!("动作变了：{other:?}"),
        }
    }

    /// 脚本里写 `restore` 必须在部署/自检时就报出来，而不是等节点跑到那一步。
    #[test]
    fn playbook_rejects_red_line_actions() {
        let cases = [
            (r#"[{"do":"terminal_cmd","cmd":"restore"}]"#, "终端命令被禁止"),
            (r#"[{"do":"app_open","app":"客服中心"}]"#, "应用不在允许列表"),
            (r#"[{"do":"ext_trigger","kind":"auto_everything"}]"#, "未知的扩展工作流"),
            (r#"[{"do":"wait","ms":90000}]"#, "等待时间超过"),
        ];
        for (raw, want) in cases {
            let err = validate_playbook(raw, &policy()).unwrap_err();
            assert!(err.contains(want), "{raw} 的错误信息不对：{err}");
        }
    }

    #[test]
    fn playbook_rejects_empty_broken_and_nested() {
        assert!(validate_playbook("[]", &policy()).unwrap_err().contains("一步都没有"));
        assert!(validate_playbook("不是 JSON", &policy())
            .unwrap_err()
            .contains("解析失败"));
        // 名字写错也会落到「解析失败」，这是封闭动作表的正常代价
        assert!(validate_playbook(r#"[{"do":"click_stuff"}]"#, &policy()).is_err());

        let nested = r#"[{"do":"playbook","name":"daily-ops"}]"#;
        let err = validate_playbook(nested, &policy()).unwrap_err();
        assert!(err.contains("脚本不许套脚本"), "实际：{err}");
    }

    /// 超长脚本也拒：护栏按任务算的上限是 60 个动作，脚本展开后不能偷偷超标。
    #[test]
    fn playbook_rejects_too_many_steps() {
        let one = r#"{"do":"observe_status"}"#;
        let raw = format!("[{}]", vec![one; 61].join(","));
        let err = validate_playbook(&raw, &policy()).unwrap_err();
        assert!(err.contains("超过单任务动作上限"), "实际：{err}");
    }
}
