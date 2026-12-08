//! 总管：读现状、调一次模型、产出任务。没有会话历史，没有工具，失败就等下一轮。

use std::sync::Arc;

use anyhow::{Context, Result};
use cor3_common::{Action, GuardPolicy, Task, TaskKind};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::store::AccountRow;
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
    /// 模型自己声明的「这条任务跑完应该看到什么」。可以不给。
    ///
    /// 落库前会被 `sanitize_expect` 过一遍：认不出来的指标整条丢掉。
    /// 一个瞎写的 metric 会让这条任务永远「无法判定」，比没有 expect 更糟。
    #[serde(default)]
    expect: Option<Value>,
}

const SYSTEM_PROMPT: &str = r#"你是六个游戏账号的任务规划器。你不操作任何软件，只输出 JSON。

目标（2026-12-09 用户明确要求，优先级最高）：
**推进剧情，不是刷钱。**
用户原话：「不要在任何支线任务上浪费时间，还有进度的推进按照网上剧情作为判断依据而不是 cr 点」。

因此：
- **判断有没有进度，只看剧情节点**：`system-flow-progress` 的 stage、
  `__cor3SystemVersion` 的版本号、`[n/200]` 这类主线进度、
  以及任务要求的剧情物（对话、文件、解锁的应用）。
- **不要用余额（credits）当进度指标。** 余额涨了但剧情没动，就是没进度。
  余额只是「够不够买主线需要的装备」的燃料，不是目标本身。
- **不要为支线花时间**：佣兵、远征、刷市场卖货这类只在
  「主线明确卡在缺钱/缺装备」时才做，并且 notes 里必须写明卡在哪一步、
  这一步需要多少钱。没有这个理由就不要派。

规则：
1. 每个账号最多提出一个任务，动作只能来自给定的动作表。
2. 账号处于 blocked 时不得为其规划任务，只在 notes 里说明原因。
3. 状态数字只引用输入里带时间的值；没有的写 unknown，不要猜。
4. 同一个主线步骤连续两次没有推进时，**不要硬试第三次**：
   在 notes 里写清「卡在哪一步、缺什么、下一步该验证什么」，
   然后派一个**只读**的观察任务去把那一步的真实界面读出来。
5. 输出必须符合给定的 JSON 结构，不要输出任何解释文字。
6. 脚本需要参数时用 args 传，键名照脚本里写的占位符：
   {"do":"playbook","name":"market-refresh","args":{"jobId":"JOB-1234"}}
   - 脚本里写成 ${jobId} 的步骤，没给这个参数就整步跳过：不报错，也不假装做过。
   - 单号、文件名、数量这类值只能来自输入里的现状。编不出来就不要传 args，宁可直接跑不带参数的脚本。
7. 想说明「这条任务跑完应该看到什么」时可以带 expect，只认这三种指标，别的写法会被丢掉：
   {"metric":"progress","op":">=","than":25}       面板右上角 [已完成/总数] 的分子到 25（**主线推进用这个**）
   {"metric":"credits","op":">","than":"before"}   余额比这条任务开始前多（动作里必须有 observe_status）
   {"metric":"renown","op":">=","than":20}          名望不低于某个数
   - than 只认 "before" 或一个数字；op 只认 > >= < <= ==。
   - 不确定就别写 expect，也不要为了凑一条去编数字：不达标只是记一笔，不会让任务失败。
输出结构：
{"decisions":[{"account":"seq1","kind":"mainline","reason":"...","expect":{"anyOf":[{"metric":"progress","op":">=","than":1}]},"actions":[{"do":"observe_status"},{"do":"playbook","name":"..."}]}],"notes":"..."}
"#;

fn action_catalog() -> Value {
    json!([
        {"do":"observe_status"},
        {"do":"observe_shot","tag":"可选"},
        {"do":"observe_page","fields":["url|progress|helper|text|functions|storageKeys|ui_components"]},
        {"do":"app_open","app":"TERMINAL|GAME_CENTER|MESSENGER|LOADOUT|MARKET"},
        {"do":"app_close","app":"同上"},
        {"do":"terminal_cmd","cmd":"除 restore 外的任何终端命令"},
        {"do":"ui_click","selector":"或 text"},
        {"do":"ui_type","selector":"...","text":"..."},
        {"do":"ui_press_key","key":"Enter|Tab|Escape|Space"},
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
            st.store
                .note_planner_success(chrono::Utc::now().timestamp());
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
        "目标：**推进剧情**，不是刷钱。\n\
         判断进度的唯一依据是剧情节点（system-flow-progress 的 stage、__cor3SystemVersion、\n\
         [n/200] 这种主线进度、任务要求的剧情物），不是余额。\n\
         不要在任何支线任务（佣兵、远征、单纯刷市场卖货）上浪费时间；\n\
         只有主线明确卡在缺钱或缺装备时才做，并在 notes 写明卡在哪一步、需要多少。\n\
         可用动作：{}\n\
         可用脚本：{}\n\
         当前现状：{}\n\
         本轮限制：只允许 daily、market、mainline、observe 四种类型；每个账号最多一个任务。",
        action_catalog(),
        if playbooks.is_empty() {
            "（没有已验证的脚本。只能靠 ui_click / helper_call / terminal_cmd 直接做主线动作）"
                .to_string()
        } else {
            playbooks.join(", ")
        },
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
            Ok(id) => {
                accepted.push(json!({"account": d.account, "taskId": id, "reason": d.reason}))
            }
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

/// 一条决策该不该被拒，以及为什么。
///
/// **单独抽出来是为了能测**：`accept` 需要 `AppState`（含 `LlmClient`），
/// 构造麻烦；而「该不该拒」的判断其实只依赖四个纯数据：
/// 账号状态、有没有在跑的任务、脚本清单、动作本身。
///
/// 把这段从 `AppState` 里剥出来，才能对「模型返回非法内容」做无副作用的验证 ——
/// 而 04 §8.3 步骤 8 的完成标志恰恰是「模拟模型返回不合法的任务，整批被丢弃并记事件」。
fn reject_reason(
    account: Option<&AccountRow>,
    has_pending: bool,
    actions: &[Action],
    allowed_playbooks: &[String],
) -> Option<String> {
    let Some(account) = account else {
        return Some("未知账号".into());
    };
    if account.mode == "disabled" {
        return Some("账号已停用".into());
    }
    if account.state == "blocked" {
        return Some("账号处于 blocked".into());
    }
    if has_pending {
        return Some("该账号已有排队或执行中的任务".into());
    }
    if actions.is_empty() {
        return Some("没有动作".into());
    }
    // 只允许派脚本库里「已核实」的那几份。
    //
    // 提示词里给了脚本名清单，但清单只是建议：模型完全可以返回一个自己编的名字，
    // 或者库里那份标着 `pending`（函数名还没在真实环境核对过）的脚本。后者最坏——
    // 它语法没问题、能跑起来，只是 `helper_call` 在页面里报错，任务按 `unknown` 结束，
    // 连着几条就把那条工作流送进「空转停发」。所以名字要在这里对一遍。
    if let Some(name) = unverified_playbook(actions, allowed_playbooks) {
        return Some(format!(
            "脚本 {name} 不在可派清单里（不存在，或里面的函数名还没现场核实）"
        ));
    }
    None
}

fn accept(
    st: &Arc<AppState>,
    policy: &GuardPolicy,
    d: &Decision,
    today: &str,
    index: usize,
) -> Result<String, String> {
    let account = st.store.account(&d.account);
    if let Some(why) = reject_reason(
        account.as_ref(),
        st.store.has_pending_for(&d.account),
        &d.actions,
        &st.playbook_names(),
    ) {
        // 未知账号的错误信息要带上是哪个，否则排查只能猜
        if why == "未知账号" {
            return Err(format!("未知账号 {}", d.account));
        }
        return Err(why);
    }
    let account = account.expect("reject_reason 已经确认它存在");
    // 动作合法性由 validate_task 统一校验：终端黑名单、应用白名单、动作数、冻结账号
    //
    // **request_key 里必须带轮次号。**
    //
    // 2026-12-09 实测踩到的真 bug：key 原来是 `{账号}/{日期}/{类型}/{index}`，
    // 而 `enqueue` 按 request_key 去重（撞上就返回旧任务、不新建）。
    // 于是同一天总管跑第二次时，seq2/seq3 的 key 和当天第一次完全相同，
    // **enqueue 静默返回了早上那两条旧任务** —— 面板上显示「采纳 3 条」，
    // 实际只有 seq1 那条是新建的，另两条根本没进队列。
    //
    // 那是**假成功**：看起来 AI 派了活，其实什么都没派。
    // 现在把当天第几次调用编进 key，同一轮内 index 仍然区分账号顺序。
    let round = st.store.planner_budget().1;
    let id = format!("t_{today}_{}_{}", d.account, index);
    let task = Task {
        id: id.clone(),
        request_key: format!("{}/{}/{:?}/{}/r{}", d.account, today, d.kind, index, round),
        account: d.account.clone(),
        kind: d.kind,
        actions: d.actions.clone(),
        // 以前这里写死 None，于是 `expect` 判定整条链路一直是空转的：
        // 只有手工 curl 建的任务才带得上 expect，总管派的一条都没有。
        expect: d.expect.as_ref().and_then(sanitize_expect),
        max_actions: policy.max_actions_per_task,
    };
    // **拒绝原因必须回到 rejected 里。**
    //
    // 原来这里用 `?` 直接返回，调用方把它收进 rejected —— 但收的是
    // `validate_task` 的原始错误文本，而更早的 `reject_reason` 分支
    // 会给出「账号 blocked」「已有在跑的任务」这类**能直接看懂**的原因。
    // 两条路径要给出同样可读的信息，否则面板上只会看到一串英文校验错误。
    cor3_common::validate_task(&task, policy, account.read_only)
        .map_err(|e| format!("动作校验未通过：{e}"))?;
    let row = st.store.enqueue(task, chrono::Utc::now().timestamp());
    // enqueue 撞上旧任务时会原样返回旧行。撞上就说明这一轮**没有真的派出去** ——
    // 不能报「采纳」，否则面板显示成功、实际什么都没发生。
    if row.task.id != id {
        return Err(format!(
            "这一轮没有真正入队：request_key 撞上了已有的任务 {}（state={}）。\
             同一个 key 只入队一次，重复派发会被静默丢弃",
            row.task.id, row.state
        ));
    }
    Ok(id)
}

/// 动作里有没有引用「不该派」的脚本；有就返回第一个名字。
///
/// 单独抽出来是为了能脱离 `AppState` 单测：这段判断要是坏了，坏的表现是
/// 「没核实过的脚本被派到六个真号上」，而日志里只看到一串 `unknown`。
fn unverified_playbook(actions: &[Action], allowed: &[String]) -> Option<String> {
    actions.iter().find_map(|a| match a {
        Action::Playbook { name, .. } if !allowed.iter().any(|n| n == name) => Some(name.clone()),
        _ => None,
    })
}

/// 把模型给的 `expect` 收成能判的那几条。
///
/// 判定发生在回执落库时（`eval_expect`），只认三种指标：`credits` / `renown` / `progress`。
/// 模型写出别的 metric（`{"metric":"income"}`、拼错的 `credits_`）不会被判成失败，
/// 而是永远落在「无法判定」那一档——一个永远判不出来的 expect 比没有 expect 更糟：
/// 它让概览里的未达标数字既不含它、也不说明它，纯噪音。所以认不出来的**整条丢掉**，
/// 一条都不剩就当这条任务没写 expect。
///
/// 以前这里还收 `dailyDone`（「每日任务已完成」），而节点的回执里**根本没有这个字段**：
/// 面板只读得到余额、名望与 `[n/m]`，终端那条退路更少。于是写 `dailyDone` 的任务
/// 一条不落地落在「无法判定」——提示词在教模型写一个系统永远判不出来的判定。
/// 现在换成 `progress`（`[n/m]` 的分子），它真能从面板读到。
///
/// `than` 只认 `"before"` 或数字，`op` 只认五个比较符，`eq` 只认数字。
pub(crate) fn sanitize_expect(raw: &Value) -> Option<Value> {
    let clauses = raw
        .get("anyOf")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| raw.as_array().cloned())
        .unwrap_or_else(|| vec![raw.clone()]);

    let mut out = vec![];
    for c in clauses {
        let Some(obj) = c.as_object() else { continue };
        let metric = obj.get("metric").and_then(Value::as_str).unwrap_or("");
        if !matches!(metric, "credits" | "renown" | "progress") {
            continue;
        }
        let mut clause = serde_json::Map::new();
        clause.insert("metric".into(), json!(metric));

        if let Some(eq) = obj.get("eq") {
            // 三种指标都是数字；`eq: "true"` 这种字符串一律不收
            if !eq.is_number() {
                continue;
            }
            clause.insert("eq".into(), eq.clone());
        } else {
            let op = obj.get("op").and_then(Value::as_str).unwrap_or(">");
            if !matches!(op, ">" | ">=" | "<" | "<=" | "==") {
                continue;
            }
            let Some(than) = obj.get("than") else {
                continue;
            };
            let than_ok = than.is_number() || than.as_str().map(|s| s == "before").unwrap_or(false);
            if !than_ok {
                continue;
            }
            clause.insert("op".into(), json!(op));
            clause.insert("than".into(), than.clone());
        }
        out.push(Value::Object(clause));
    }

    if out.is_empty() {
        None
    } else {
        Some(json!({ "anyOf": out }))
    }
}

fn strip_fences(s: &str) -> String {
    let t = s.trim();
    let t = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```"))
        .unwrap_or(t);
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
        assert!(
            serde_json::from_str::<PlannerOut>(raw).is_err(),
            "未定义的动作必须解析失败"
        );
    }

    /// 提示词必须写清脚本参数怎么传，否则模型只会派生 `{"do":"playbook"}`，
    /// 带参数的步骤全被跳过，任务看着成功、其实什么也没做。
    #[test]
    fn prompt_explains_playbook_args() {
        assert!(SYSTEM_PROMPT.contains("args"), "提示词没提 args");
        assert!(SYSTEM_PROMPT.contains("${jobId}"), "提示词没给占位符示例");
        assert!(SYSTEM_PROMPT.contains("跳过"), "提示词没说明缺参数会跳过");
        let catalog = action_catalog().to_string();
        assert!(catalog.contains("args"), "动作表里 playbook 没有 args 字段");
    }

    /// expect 判定整条链路以前是空转的：`accept` 里写死 `expect: None`，
    /// 所以「回执落库时按 expect 比较」永远没有输入。提示词必须告诉模型这个字段存在。
    ///
    /// 还要守住一条：提示词里给的指标必须是**节点真的能产出来**的那几个。
    /// `dailyDone` 就是这样混进去的——回执里从来没有这个字段，写它的任务一辈子「无法判定」。
    #[test]
    fn prompt_explains_expect() {
        for needle in ["expect", "credits", "than\":\"before", "progress"] {
            assert!(SYSTEM_PROMPT.contains(needle), "提示词没写 {needle}");
        }
        assert!(
            SYSTEM_PROMPT.contains("不达标只是记一笔"),
            "提示词要说明不达标不会让任务失败"
        );
        assert!(
            !SYSTEM_PROMPT.contains("dailyDone"),
            "回执里没有 dailyDone 这个字段，提示词不许再教模型写它"
        );
    }

    /// 模型给的 expect 只收能判的那几条：认不出来的指标整条丢掉，
    /// 否则它会永远停在「无法判定」，让概览里的未达标数字变成噪音。
    #[test]
    fn expect_from_the_model_is_whitelisted() {
        // 认得出来的：原样收下
        let ok = sanitize_expect(&json!({"anyOf":[
            {"metric":"credits","op":">","than":"before"},
            {"metric":"progress","op":">=","than":25},
            {"metric":"renown","op":">=","than":20}
        ]}))
        .expect("这三条都该留下");
        assert_eq!(ok["anyOf"].as_array().unwrap().len(), 3);
        assert_eq!(ok["anyOf"][0]["than"], "before");

        // 只有一条合法时，其余丢掉、合法的还在
        let mixed = sanitize_expect(&json!({"anyOf":[
            {"metric":"income","op":">","than":1},
            {"metric":"credits","op":"~","than":1},
            {"metric":"credits","op":">","than":"yesterday"},
            {"metric":"dailyDone","eq":true},
            {"metric":"renown","op":">","than":0}
        ]}))
        .expect("最后一条合法");
        assert_eq!(mixed["anyOf"].as_array().unwrap().len(), 1);
        assert_eq!(mixed["anyOf"][0]["metric"], "renown");

        // 一条都不合法 → 当没写，而不是留个永远判不出来的
        assert!(sanitize_expect(&json!({"anyOf":[{"metric":"hack","eq":1}]})).is_none());
        assert!(sanitize_expect(&json!("credits")).is_none());
    }

    /// 模型把 expect 写进 decision 时要能解析出来（少 `#[serde(default)]` 就会整份输出失败）。
    #[test]
    fn decision_carries_expect() {
        let raw = r#"{"decisions":[{"account":"seq1","kind":"daily","actions":[{"do":"observe_status"}],
            "expect":{"anyOf":[{"metric":"credits","op":">","than":"before"}]}}]}"#;
        let out: PlannerOut = serde_json::from_str(raw).unwrap();
        assert_eq!(
            out.decisions[0].expect.as_ref().unwrap()["anyOf"][0]["metric"],
            "credits"
        );

        // 不写 expect 也要能解析（这是常态）
        let plain = r#"{"decisions":[{"account":"seq1","kind":"daily","actions":[{"do":"observe_status"}]}]}"#;
        let out: PlannerOut = serde_json::from_str(plain).unwrap();
        assert!(out.decisions[0].expect.is_none());
    }

    /// 总管只能派「已核实」的脚本：模型编个名字、或者指到那份 `pending` 的脚本，都要拒。
    ///
    /// 这两种在库里长得一样（脚本文件真的存在），不拦的话就是「没验过的函数名
    /// 被派到六个真号上」，回来一串 `unknown`，那条工作流随后被空转停发。
    #[test]
    fn only_verified_playbooks_may_be_dispatched() {
        let allowed = vec!["daily-ops".to_string(), "status-snapshot".to_string()];
        let ok = vec![Action::Playbook {
            name: "daily-ops".into(),
            args: json!({}),
        }];
        assert!(unverified_playbook(&ok, &allowed).is_none());

        let invented = vec![Action::Playbook {
            name: "daily-ops-v2".into(),
            args: json!({}),
        }];
        assert_eq!(
            unverified_playbook(&invented, &allowed).as_deref(),
            Some("daily-ops-v2")
        );

        // 只有脚本步要查：观察类动作不受这份清单限制
        let observes = vec![Action::ObserveStatus, Action::Wait { ms: 100 }];
        assert!(unverified_playbook(&observes, &allowed).is_none());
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

    // =====================================================================
    // 步 8 验收：总管必须挡住非法任务
    // =====================================================================
    //
    // 04 §8.3 步骤8 的完成标志原文：
    // 「模拟模型返回不合法的任务，整批被丢掉并记事件；模拟返回合法任务，正常入队」。
    //
    // 下面测的是 `reject_reason` —— 它是 `accept` 的判定核心，抽出来才能
    // 脱离 `AppState`（含 LlmClient）单测。判定逻辑与 `accept` 共用同一份，
    // 不存在「测了一套、跑的是另一套」。

    fn acc(alias: &str, mode: &str, state: &str) -> AccountRow {
        AccountRow {
            alias: alias.into(),
            node_id: "node-a".into(),
            env_id: format!("env-{alias}"),
            read_only: false,
            mode: mode.into(),
            state: state.into(),
            last_status: None,
            last_task_at: None,
            no_progress: 0,
        }
    }

    fn books() -> Vec<String> {
        vec!["daily-ops".into(), "status-snapshot".into()]
    }

    /// 未知账号：必须拒，且说明里要能看出是哪个号。
    #[test]
    fn step8_rejects_unknown_account() {
        let r = reject_reason(None, false, &[Action::ObserveStatus], &books());
        assert_eq!(r.as_deref(), Some("未知账号"));
    }

    /// 停用 / blocked：都要拒，理由要区分开。
    #[test]
    fn step8_rejects_disabled_and_blocked() {
        let a = acc("seq1", "disabled", "idle");
        assert_eq!(
            reject_reason(Some(&a), false, &[Action::ObserveStatus], &books()).as_deref(),
            Some("账号已停用")
        );

        let b = acc("seq1", "automation", "blocked");
        assert_eq!(
            reject_reason(Some(&b), false, &[Action::ObserveStatus], &books()).as_deref(),
            Some("账号处于 blocked"),
            "blocked 与 disabled 是两回事，理由不能混"
        );
    }

    /// 已有任务在跑：不许再派（否则同一账号会并行跑两条）。
    #[test]
    fn step8_rejects_when_account_busy() {
        let a = acc("seq1", "automation", "idle");
        assert_eq!(
            reject_reason(Some(&a), true, &[Action::ObserveStatus], &books()).as_deref(),
            Some("该账号已有排队或执行中的任务")
        );
    }

    /// 空动作：拒。模型偶尔会返回 `actions: []`，那等于派一条什么都不做的任务。
    #[test]
    fn step8_rejects_empty_actions() {
        let a = acc("seq1", "automation", "idle");
        assert_eq!(
            reject_reason(Some(&a), false, &[], &books()).as_deref(),
            Some("没有动作")
        );
    }

    /// **核心：模型编造的脚本名必须被拒。**
    ///
    /// 这是最危险的一类：语法没问题，`playbook` 动作也合法，
    /// 只是那个脚本不存在或标着 pending。放过去的表现是
    /// `helper_call` 在页面里报错、任务按 `unknown` 结束，
    /// 连着几条就把工作流送进「空转停发」。
    #[test]
    fn step8_rejects_invented_playbook_name() {
        let a = acc("seq1", "automation", "idle");

        let invented = [Action::Playbook {
            name: "mainline-upgrade-v2".into(),
            args: json!({}),
        }];
        let r = reject_reason(Some(&a), false, &invented, &books()).unwrap();
        assert!(
            r.contains("mainline-upgrade-v2") && r.contains("不在可派清单里"),
            "说明要点名是哪个脚本，实际：{r}"
        );
    }

    /// 合法任务：不该拒。
    ///
    /// 光测「坏的被拒」不够 —— 一个永远返回 `Some` 的实现也能通过那些测试，
    /// 而它会把所有任务都拦掉。必须有一条「好的能过」。
    #[test]
    fn step8_accepts_a_legitimate_task() {
        let a = acc("seq1", "automation", "idle");
        let ok = [
            Action::Playbook {
                name: "daily-ops".into(),
                args: json!({}),
            },
            Action::ObserveStatus,
        ];
        assert_eq!(
            reject_reason(Some(&a), false, &ok, &books()),
            None,
            "核实过的脚本 + 观察动作应当放行"
        );
    }

    /// 未核实脚本（`pending`）不能出现在可派清单里 —— 这条守的是上游。
    #[test]
    fn step8_pending_playbook_is_not_in_the_allowed_list() {
        // `playbook_names()` 的实现是：pending 非空的脚本不进清单。
        // 这里直接验「清单里没有它」的结果：拿待核实脚本名去当 allowed，
        // 会放过去；但真实清单不会包含它，所以 reject_reason 会拒。
        let a = acc("seq1", "automation", "idle");
        let pending_script = [Action::Playbook {
            name: "expedition-collect-steps".into(),
            args: json!({}),
        }];
        // allowed 只放已核实的
        let r = reject_reason(Some(&a), false, &pending_script, &books());
        assert!(r.is_some(), "pending 脚本不在可派清单里，必须被拒");
    }

    /// `request_key` 必须带轮次号，否则同一天第二次派发会被静默吞掉。
    ///
    /// 2026-12-09 实测的真 bug：key 原来是
    /// `{账号}/{日期}/{类型}/{index}`，而 `enqueue` 按 `request_key` 去重 ——
    /// 撞上就**原样返回旧任务、不新建**。
    ///
    /// 于是同一天总管跑第二次时，seq2/seq3 的 key 和当天第一次完全相同：
    /// 面板上「采纳 3 条」，实际只有 seq1 那条是新建的，另两条根本没进队列。
    /// **假成功比失败更坏** —— 失败会告警，假成功只会让人以为 AI 在干活。
    ///
    /// 这条钉两件事：
    /// 1. `request_key` 的格式里必须出现轮次号（`/r{round}`）；
    /// 2. `enqueue` 返回的行 id 与本轮生成的 id 不一致时要报错，不能当成功。
    #[test]
    fn accept_key_carries_round_and_rejects_silent_duplicate() {
        let src = include_str!("planner.rs");
        let at = src.find("fn accept(").expect("找不到 accept");
        let end = src[at..]
            .find("fn unverified_playbook")
            .map(|i| at + i)
            .unwrap_or(src.len());
        let body = &src[at..end];

        assert!(
            body.contains("/r{}"),
            "request_key 必须带轮次号。不带的话同一天第二次派发会撞上第一次的 key，\
             被 enqueue 静默返回旧任务 —— 面板显示采纳、实际什么都没派"
        );
        assert!(
            body.contains("planner_budget().1"),
            "轮次号要取当天第几次调用（planner_budget 的 used），不能自己乱编"
        );
        assert!(
            body.contains("row.task.id != id"),
            "enqueue 撞上旧任务时必须报错。不检查的话，返回的旧任务会被当成新任务，\
             这就是「假成功」的来源"
        );
        assert!(
            body.contains("这一轮没有真正入队"),
            "报错要说清「没有真正入队」，否则看日志只会以为派成功了"
        );
    }
}
