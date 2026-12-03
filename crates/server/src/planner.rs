//! 总管：读现状、调一次模型、产出任务。没有会话历史，没有工具，失败就等下一轮。

use std::sync::Arc;

use anyhow::{Context, Result};
use cor3_common::{Action, GuardPolicy, Task, TaskKind};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::AppState;

#[derive(Debug, Deserialize)]
struct PlannerOut {
    #[serde(default)]
    decisions: Vec<Decision>,
    #[serde(default)]
    notes: String,
}

#[derive(Debug, Deserialize)]
struct Decision {
    account: String,
    kind: TaskKind,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    actions: Vec<Action>,
}

const SYSTEM_PROMPT: &str = r#"你是六个游戏账号的任务规划器。你不操作任何软件，只输出 JSON。
规则：
1. 每个账号最多提出一个任务，动作只能来自给定的动作表。
2. 账号处于 blocked 时不得为其规划任务，只在 notes 里说明原因。
3. 状态数字只引用输入里带时间的值；没有的写 unknown，不要猜。
4. 某个目标连续两次没有进展时，先给这个账号派市场和每日任务继续刷收益，并在 notes 里写明卡在哪一步；不要反复硬试同一个主线步骤。
5. 输出必须符合给定的 JSON 结构，不要输出任何解释文字。
6. 脚本需要参数时用 args 传，键名照脚本里写的占位符：
   {"do":"playbook","name":"market-refresh","args":{"jobId":"JOB-1234"}}
   - 脚本里写成 ${jobId} 的步骤，没给这个参数就整步跳过：不报错，也不假装做过。
   - 单号、文件名、数量这类值只能来自输入里的现状。编不出来就不要传 args，宁可直接跑不带参数的脚本。
输出结构：
{"decisions":[{"account":"seq1","kind":"daily","reason":"...","actions":[{"do":"playbook","name":"daily-ops"}]}],"notes":"..."}
"#;

fn action_catalog() -> Value {
    json!([
        {"do":"observe_status"},
        {"do":"observe_shot","tag":"可选"},
        {"do":"observe_page","fields":["location.href"]},
        {"do":"app_open","app":"TERMINAL|GAME_CENTER|MESSENGER|LOADOUT|MARKET"},
        {"do":"app_close","app":"同上"},
        {"do":"terminal_cmd","cmd":"除 restore 外的任何终端命令"},
        {"do":"ui_click","selector":"或 text"},
        {"do":"ui_type","selector":"...","text":"..."},
        {"do":"helper_call","fn":"__cor3 开头的函数名","args":{}},
        {"do":"playbook","name":"仓库里已审核的脚本名","args":{"参数名":"脚本里 ${参数名} 的取值；不给就跳过对应步骤"}},
        {"do":"wait","ms":0}
    ])
}

pub async fn run_once(st: &Arc<AppState>) -> Result<Value> {
    if st.store.paused() {
        return Ok(json!({"ok": false, "skipped": "全局暂停中"}));
    }
    // 预算闸。网关层没有数据库，max_budget 不会真的拦人，
    // 所以钱要在这里管：每天最多调多少次，超了就等明天。
    let (_, used, limit) = st.store.planner_budget();
    if used >= limit {
        return Ok(json!({
            "ok": false,
            "skipped": format!("今日已调用 {used} 次，达到上限 {limit}，明天再继续")
        }));
    }

    // 跳过（暂停 / 额度用完）不是失败，不能把连败计数搅乱：
    // 只在这条 `attempt` 真的调了模型、又真的失败时才记账。
    match attempt(st).await {
        Ok(out) => {
            st.store.note_planner_success(chrono::Utc::now().timestamp());
            Ok(out)
        }
        Err(e) => {
            // 用 `{:#}` 把上下文链带上：面板上看到的应该和 `logs/server-YYYYMMDD.log` 里一样，
            // 「总管输出不是合法的 JSON：...」比一句 anyhow 的顶层错误有用得多。
            let streak = st
                .store
                .note_planner_failure(chrono::Utc::now().timestamp(), &format!("{e:#}"));
            if streak >= crate::store::PLANNER_ALERT_STREAK {
                tracing::warn!(streak, "总管连续失败，网关可能已经断了");
            }
            Err(e)
        }
    }
}

async fn attempt(st: &Arc<AppState>) -> Result<Value> {
    let snapshot = st.store.snapshot_for_planner();
    let playbooks = st.playbook_names();
    let user = format!(
        "目标：六个账号达到 the_pillar（名望 20，累计 150 万 CR，完成 Quest 303 与 Echoes of Planetside 事件）。\n\
         可用动作：{}\n\
         可用脚本：{}\n\
         当前现状：{}\n\
         本轮限制：只允许 daily、market、mainline、observe 四种类型；每个账号最多一个任务。",
        action_catalog(),
        playbooks.join(", "),
        snapshot
    );

    let req = json!({
        "model": st.planner_model,
        "temperature": 0.2,
        "messages": [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": user}
        ]
    });

    let started = std::time::Instant::now();
    // 先记账再调用：模型回了不合法的东西也算花掉了这次额度
    st.store.note_planner_call();
    let content = st.llm.complete(&req).await?;
    let content = content.as_str();

    let cleaned = strip_fences(content);
    let parsed: PlannerOut = serde_json::from_str(&cleaned)
        .with_context(|| format!("总管输出不是合法的 JSON：{}", truncate(&cleaned, 300)))?;

    let policy = st.store.policy();
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mut accepted = vec![];
    let mut rejected = vec![];

    for (i, d) in parsed.decisions.iter().enumerate() {
        match accept(st, &policy, d, &today, i) {
            Ok(id) => accepted.push(json!({"account": d.account, "taskId": id, "reason": d.reason})),
            Err(e) => rejected.push(json!({"account": d.account, "error": e})),
        }
    }

    if !rejected.is_empty() && accepted.is_empty() {
        st.store.push_event(
            "planner",
            "planner.rejected_all",
            None,
            None,
            json!({"rejected": rejected}),
            chrono::Utc::now().timestamp(),
        );
    }

    let out = json!({
        "ok": true,
        "elapsedMs": started.elapsed().as_millis(),
        "accepted": accepted,
        "rejected": rejected,
        "notes": parsed.notes,
    });
    st.store.push_event(
        "planner",
        "planner.run",
        None,
        None,
        out.clone(),
        chrono::Utc::now().timestamp(),
    );
    Ok(out)
}

fn accept(
    st: &Arc<AppState>,
    policy: &GuardPolicy,
    d: &Decision,
    today: &str,
    index: usize,
) -> Result<String, String> {
    let account = st
        .store
        .account(&d.account)
        .ok_or_else(|| format!("未知账号 {}", d.account))?;
    if account.mode == "disabled" {
        return Err("账号已停用".into());
    }
    if account.state == "blocked" {
        return Err("账号处于 blocked".into());
    }
    if st.store.has_pending_for(&d.account) {
        return Err("该账号已有排队或执行中的任务".into());
    }
    if d.actions.is_empty() {
        return Err("没有动作".into());
    }
    // 动作合法性由 validate_task 统一校验：终端黑名单、应用白名单、动作数、冻结账号
    let id = format!("t_{today}_{}_{}", d.account, index);
    let task = Task {
        id: id.clone(),
        request_key: format!("{}/{}/{:?}/{}", d.account, today, d.kind, index),
        account: d.account.clone(),
        kind: d.kind,
        actions: d.actions.clone(),
        expect: None,
        max_actions: policy.max_actions_per_task,
    };
    cor3_common::validate_task(&task, policy, account.read_only)?;
    st.store.enqueue(task, chrono::Utc::now().timestamp());
    Ok(id)
}

fn strip_fences(s: &str) -> String {
    let t = s.trim();
    let t = t.strip_prefix("```json").or_else(|| t.strip_prefix("```")).unwrap_or(t);
    let t = t.strip_suffix("```").unwrap_or(t);
    t.trim().to_string()
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_json() {
        let raw = "```json\n{\"decisions\":[{\"account\":\"seq6\",\"kind\":\"daily\",\"reason\":\"每日任务\",\"actions\":[{\"do\":\"playbook\",\"name\":\"daily-ops\"}]}],\"notes\":\"ok\"}\n```";
        let out: PlannerOut = serde_json::from_str(&strip_fences(raw)).unwrap();
        assert_eq!(out.decisions.len(), 1);
        assert_eq!(out.decisions[0].account, "seq6");
        assert_eq!(out.decisions[0].actions[0].name(), "playbook");
    }

    #[test]
    fn rejects_unknown_action_shape() {
        let raw = r#"{"decisions":[{"account":"seq1","kind":"daily","actions":[{"do":"run_js","code":"alert(1)"}]}]}"#;
        assert!(serde_json::from_str::<PlannerOut>(raw).is_err(), "未定义的动作必须解析失败");
    }

    /// 提示词必须写清脚本参数怎么传，否则模型只会派生 `{"do":"playbook"}`，
    /// 带参数的步骤全被跳过，任务看着成功、其实什么也没做。
    #[test]
    fn prompt_explains_playbook_args() {
        assert!(SYSTEM_PROMPT.contains("args"), "提示词没提 args");
        assert!(SYSTEM_PROMPT.contains("${jobId}"), "提示词没给占位符示例");
        assert!(
            SYSTEM_PROMPT.contains("跳过"),
            "提示词没说明缺参数会跳过"
        );
        let catalog = action_catalog().to_string();
        assert!(catalog.contains("args"), "动作表里 playbook 没有 args 字段");
    }

    #[test]
    fn rejects_restore_in_actions() {
        let raw = r#"{"decisions":[{"account":"seq1","kind":"mainline","actions":[{"do":"terminal_cmd","cmd":"restore"}]}]}"#;
        let out: PlannerOut = serde_json::from_str(raw).unwrap();
        let task = Task {
            id: "x".into(),
            request_key: "x".into(),
            account: "seq1".into(),
            kind: TaskKind::Mainline,
            actions: out.decisions[0].actions.clone(),
            expect: None,
            max_actions: 60,
        };
        assert!(cor3_common::validate_task(&task, &GuardPolicy::default(), false).is_err());
    }
}
