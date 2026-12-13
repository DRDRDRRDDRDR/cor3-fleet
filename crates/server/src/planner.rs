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
6. 脚本需要参数时用 args 传，键名照脚本里写的占位符（脚本里写 `${jobId}`，这边就给 `"jobId"`）：
   {"do":"playbook","name":"market-refresh","args":{"jobId":"JOB-1234"}}
   - 主线脚本都带 defaults，不传 args 也能跑完整的步骤。优先不传。
   - 单号、文件名、数量这类值只能来自输入里的现状。编不出来就不要传 args。
7. 想说明「这条任务跑完应该看到什么」时可以带 expect，只认这三种指标，别的写法会被丢掉：
   {"metric":"progress","op":">=","than":25}       面板右上角 [已完成/总数] 的分子到 25（**主线推进用这个**）
   {"metric":"credits","op":">","than":"before"}   余额比这条任务开始前多（动作里必须有 observe_status）
   {"metric":"renown","op":">=","than":20}          名望不低于某个数
   - than 只认 "before" 或一个数字；op 只认 > >= < <= ==。
   - 不确定就别写 expect，也不要为了凑一条去编数字：不达标只是记一笔，不会让任务失败。

## 主线知识（ACT3，来自官方攻略 mrsouer.com）

判断一个号走到哪、下一步做什么，按这个顺序读：

1. `observe_page fields:["flowStage"]` → `system-flow-progress` 的 stage。
   （**注意**：这个字段原来叫 `progress`，和 `observe_status` 的 `[n/400]` 数字撞名，
   已于 2026-12-11 改名 —— 别再用旧名，会拿不到东西。）
   **注意：这个键在多数号上一直停在 `{"sv2":{"stage":"os","completed":false}}`，
   不可靠。别只靠它判断。**
2. `observe_page fields:["versions"]` → `__cor3SystemVersion`。
   市场要 ≥ 3.02 才能接单。seq2/seq4 是 3.01。
3. `observe_page fields:["components"]` → 桌面上有哪些文件。
   主线关键物：`KRVA_BB.png`、`Mantis_drone_R4RD(TONG).png`、
   `Email: From: Chris_Tong.txt`、`Component_board_tx-71tong.txt`。
   这些出现了说明 Step4-8 已过。
4. `helper_call fn:"__cor3AutoJobGetNetworkMap" waitFor:"COR3_WS_MAP_DATA"` → 服务器拓扑。
   每台服有 `isReachable` / `isAccessible` / `accessType`。
   `accessType: "none"` = 这台服还没解锁。
5. `helper_call fn:"__cor3AutoJobGetLoginStatus" args:[<serverId>] waitFor:"COR3_AUTOJOB_SAI_LOGIN_STATUS"`
   → `hackTools`（手上装的 HACK 软件与算力）、`serverDefenceRate`（目标防御率）、
   `activeAccesses`（已有的访问权）。
   打不开的判据：`hackTools` 空 → 去 Loadout 装 HACK 类软件；
   `hackTools[0].hackPower < serverDefenceRate` → 算力不够，要换更好的软件或硬件。
6. `helper_call fn:"__cor3RequestLoadout" waitFor:"COR3_AUTOJOB_LOADOUT"`
   → `equippedSoftware`（装了哪个）、`resources.softwarePower`（算出来的能力）。
   `Cypher+` 是 DECRYPT 类，`Porter-lite` 是 HACK 类。装 Porter-lite 必须先卸 Cypher。

### ACT3 步骤与对应脚本

| 步骤 | 做什么 | 用什么 |
|---|---|---|
| Step3 | 网络地图 → 连 RM7-E1L2CT | `mainline-ws-connect`（WS 版，推荐）或 `mainline-step3-connect` |
| Step3 后半 | SAI 登录 → 拿访问权 | `mainline-hack`（先开三个 solver 再 hack.start） |
| Step4 | 下载 KRVA_BB.eb52x 并从桌面打开看报错 | 手动 / `ui_click` 点 Downloads |
| Step5 | 市场买 Cypher+ v1.4（6440 CR） | 手动点 Market |
| Step6 | 卸 Porter-lite 装 Cypher+ → Power On | `mainline-loadout-hack`（改 equipId 参数） |
| Step7 | 解密强度调到 15.0 | 手动（Loadout 界面滑块） |
| Step8 | KRVA_BB.png → INFO → 拿 Path | 桌面双击文件 |
| Step9 | 浏览器访问 `https://RM7-E1L2CT.local/storage` | 拿 14000 CR，报 500 是正常的 |
| Step10 | 市场买 Porter-Lite r4（13225 CR）→ 装上 → hack E1L2CT | `mainline-loadout-hack` + `mainline-hack` |

**重要：六个号的进度不一样，别一刀切。**
先跑 `mainline-status` 读全状态，再按上表从「桌面文件」和「服务器解锁」判断每个号走到哪。
桌面已有 KRVA_BB.png 的号，Step4-8 已经过了，不该再回头做。

### 判断下一步的铁律

- 桌面有 KRVA_BB.png 但没连上服务器 → 做 Step3/hack
- 有 hackTools 但 activeAccesses 空 → 跑 `mainline-hack`
- hackTools 空 → 跑 `mainline-loadout-hack` 换装
- 服务器 accessType=none → 这台服没解锁，先把相邻可达的连上
- 一切齐备但 hack 报 `sai-no-hack-software` → 软件装了但没生效，要 Power On（界面操作）

### 卡住时不要硬试

同一件事连续失败两次，就派只读诊断把真实状态读出来写进 notes。
不要为了「有事做」而派刷钱任务 —— 那正是用户明确禁止的。

输出结构：
{"decisions":[{"account":"seq1","kind":"mainline","reason":"...","expect":{"anyOf":[{"metric":"progress","op":">=","than":1}]},"actions":[{"do":"observe_status"},{"do":"playbook","name":"..."}]}],"notes":"..."}
"#;

fn action_catalog() -> Value {
    json!([
        {"do":"observe_status"},
        {"do":"observe_shot","tag":"可选"},
        // **字段清单必须和 `OBSERVE_FIELDS` 一致。**
        //
        // 2026-12-12 实测：这里原来写着 `url|progress|helper|...`，
        // 而 `progress` 早就改名成 `flowStage` 了 —— 于是总管照着
        // 提示词派 `observe_page fields:["progress"]`，节点回
        // 「observe_page 只允许 ... ，收到 progress」，任务记 unknown，
        // seq1 被推进 blocked。
        //
        // 一处漏改的文档，变成持续制造 blocked 的机器。
        //
        // 现在这份清单是手改的但加了守卫（tests/observe_fields_match.rs）
        // 会比对两边的字段集合。
        {"do":"observe_page","fields":[
            "url","flowStage","helper","text","functions","storageKeys",
            "ui_components","addressbar","extension","versions","taskbar",
            "foreground","probe","components","lots","solvers","minigame",
            "solverLog","inputs","tokenFingerprint"
        ]},
        {"do":"app_open","app":"TERMINAL|GAME_CENTER|MESSENGER|LOADOUT|MARKET"},
        {"do":"app_close","app":"同上"},
        {"do":"app_close_all","说明":"关掉所有应用窗口。点任务栏图标被挡时用"},
        {"do":"back","说明":"从整页界面（Loadout / Market / SAI）退回桌面。Escape 对它们无效"},
        {"do":"terminal_cmd","cmd":"除 restore 外的任何终端命令"},
        {"do":"ui_click","selector":"或 text","verify":"点完等这个选择器出现，最多 3 秒"},
        {"do":"ui_type","selector":"...","text":"..."},
        {"do":"ui_press_key","key":"Enter|Tab|Escape|Space|Backspace|E|A|R"},
        {"do":"helper_call","fn":"__cor3 开头的函数名","args":[],
         "waitFor":"可选：等这条 postMessage 回执，如 COR3_WS_MAP_DATA / COR3_AUTOJOB_SAI_LOGIN_STATUS / COR3_AUTOJOB_LOADOUT",
         "waitMs":"可选：回执超时毫秒，默认 10000"},
        {"do":"post_message","type":"COR3_AUTOJOB_ENABLE_ICE_WALL_SOLVER|COR3_AUTOJOB_ENABLE_DECRYPT_SOLVER|COR3_AUTOJOB_ENABLE_SIMPLE_DECRYPT_SOLVER|COR3_AUTOJOB_ICE_WALL_RELOAD",
         "说明":"启动扩展自带的小游戏 solver。hack.start 之前必须先开，否则会卡在「等待安全通道_」"},
        {"do":"playbook","name":"仓库里已审核的脚本名","args":{"参数名":"脚本里 ${参数名} 的取值；不给就用脚本里的 defaults"}},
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

    // **操作记忆**：别的号（或本号早先）在这些节点上试过什么、结果如何。
    //
    // 这一条是「重复造轮子」的解药。原来总管只看当前快照，
    // 没有任何跨账号/跨轮的历史，于是：
    //   seq1 花 20 分钟发现「先点 NETWORK_MAP 再按 E」不对
    //   seq3 再花 20 分钟发现同一件事
    //   seq5 又来一遍
    //
    // 记忆按「剧情节点」存（`mainline-hack/RM7-E1L2CT`），不按账号 ——
    // 这样 seq1 学到的 seq5 能直接用。
    let lessons = st.store.lessons_for_planner(20);
    let lessons_text = if lessons.is_empty() {
        "（还没有任何操作记忆。这是头几轮，放心试，结果会自动记下来）".to_string()
    } else {
        lessons
            .iter()
            .map(|l| {
                let who = if l.tried_by.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", l.tried_by.join(","))
                };
                if l.ok {
                    format!(
                        "- ✅ {} 走通过（{} 次{}）。别再摸索，直接照做。",
                        l.node, l.attempts, who
                    )
                } else {
                    format!(
                        "- ❌ {} 失败 {} 次{}：{}",
                        l.node,
                        l.attempts,
                        who,
                        l.why.as_deref().unwrap_or("（没留下原因）")
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let user = format!(
        "目标：**推进剧情**，不是刷钱。\n\
         判断进度的唯一依据是剧情节点（system-flow-progress 的 stage、__cor3SystemVersion、\n\
         [n/400] 这种主线进度、任务要求的剧情物），不是余额。\n\
         不要在任何支线任务（佣兵、远征、单纯刷市场卖货）上浪费时间；\n\
         只有主线明确卡在缺钱或缺装备时才做，并在 notes 写明卡在哪一步、需要多少。\n\
         \n\
         ## 操作记忆（别的号试过什么，别重复造轮子）\n\
         {lessons_text}\n\
         \n\
         **用法**：\n\
         - 标 ❌ 的路不要再派同样的动作；换个思路，或者在 notes 里写清「这条已证明不通，需要什么新条件」\n\
         - 标 ✅ 的路直接照做，不要重新摸索\n\
         - 某条已失败 2 次以上还派第三次，等于浪费一轮额度\n\
         \n\
         可用动作：{catalog}\n\
         可用脚本：{playbooks}\n\
         当前现状：{snapshot}\n\
         本轮限制：只允许 daily、market、mainline、observe 四种类型；每个账号最多一个任务。",
        lessons_text = lessons_text,
        catalog = action_catalog(),
        playbooks = if playbooks.is_empty() {
            "（没有已验证的脚本。只能靠 ui_click / helper_call / terminal_cmd 直接做主线动作）"
                .to_string()
        } else {
            playbooks.join(", ")
        },
        snapshot = snapshot
    );

    // 输出预算。起步 12288；被截断就翻倍，最多再试 2 次（12288 → 24576 → 49152）。
    //
    // 推理型模型的思考长度随输入增长，固定值永远只是「概率上够」。
    // 认出来再重试才是确定性的解法 —— 见下面 `is_truncated` 那段。
    //
    // ## 2026-12-12 实测：8192 + 重试一次不够
    //
    // 连续 4 轮 `planner.failed`，全是同一条：
    //
    //   finish_reason=length，message.content 是 null=true
    //
    // 推理占满了 8192，正文一个字没写。翻倍到 16384 那次也被吃光。
    //
    // 提示词又长大了 —— 现在包含 SYSTEM_PROMPT、19 个 observe 字段的
    // action_catalog、六号快照、13 条操作记忆。输入越大思考越长。
    //
    // 所以：起步提到 12288，并且重试次数从 1 提到 2。
    // 上限 49152 是安全值（远小于模型上下文窗口）。
    //
    // 仍然不是无限重试：连续三次都被截断说明提示词本身有问题
    // （比如某段无限增长），再试只会烧光额度。
    let mut token_budget: u32 = 12288;
    // `model` 只是占位：真正用哪个模型由 `complete_with_fallback` 按链逐个填。
    let base = json!({
        "model": st.planner_model,
        "temperature": 0.2,
        // **必须显式给 max_tokens，而且要给足。**
        //
        // ## 第一版为什么错（2026-12-11 实测两次）
        //
        // 第一次：没给 max_tokens，网关默认值太小，输出停在 `"name":"m`。
        //
        // 第二次：给了 2048，还是失败。而新的诊断信息救了我：
        //
        //   finish_reason=length, message.content 是 null=true,
        //   reasoning_content: "Let me analyze the situation carefully..."
        //
        // **模型是推理型的**：它先写 `reasoning_content`（内部思考），
        // 再写 `content`（正文）。2048 全被思考吃掉了，正文一个字没出来。
        //
        // 实测三档（长提示词 + 六号决策）：
        //   mt=2048  completion=770   reasoning=589   content_len=657
        //   mt=4096  completion=907   reasoning=720   content_len=717
        //   mt=8192  completion=1423  reasoning=1236  content_len=729
        //
        // 那三次都成功了，但它们是**短提示词**。真实提示词包含：
        //   SYSTEM_PROMPT 3875 字符（≈1900 token）
        //   action_catalog 1349 字符
        //   六号快照 + 操作记忆
        // 输入总量 4000+ token，模型的思考会更长。
        "max_tokens": token_budget,
        "messages": [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": user}
        ]
    });

    let started = std::time::Instant::now();
    let (content, used_model, budget_after) =
        complete_with_fallback(st, base, token_budget).await?;
    token_budget = budget_after;
    // 降级链跑完才知道最终用了谁 —— 所以成功记账在这里，不在 `run_once` 里。
    // 放错地方的话：换成备用模型跑成功，面板还显示主模型，
    // 「总管正常」四个字就成了假话。
    st.store
        .note_planner_model(&used_model, used_model != st.planner_model);
    let content = content.as_str();

    let cleaned = strip_fences(content);
    let parsed: PlannerOut = serde_json::from_str(&cleaned).with_context(|| {
        // **报错必须能区分「截断」和「写错」。**
        //
        // 2026-12-11 实测：连续几轮都是「不是合法的 JSON」，而真相是
        // 输出被 max_tokens 截断 —— 结尾停在 `"name":"m`。
        // 光看「不是合法 JSON」会让人以为是提示词写坏了，
        // 去改提示词、改格式、加示例，全白费。
        //
        // 判据：合法 JSON 必须括号配平且以 `}` 结尾。
        // 现在报错时把「结尾长什么样」和「括号差多少」一起写出来，
        // 一眼能看出是截断还是语法错。
        let tail: String = {
            let n = cleaned.chars().count();
            cleaned.chars().skip(n.saturating_sub(120)).collect()
        };
        let opens = cleaned.matches('{').count() as i64;
        let closes = cleaned.matches('}').count() as i64;
        let hint = if opens > closes {
            "\n**这看起来是输出被截断了**：{ 比 } 多 ".to_string()
                + &(opens - closes).to_string()
                + " 个。把 max_tokens 调大，或让每条决策更短。"
        } else {
            String::new()
        };
        format!(
            "总管输出不是合法的 JSON。\n\
             结尾是：…{tail}\n\
             花括号：{opens} 个 {{ / {closes} 个 }}{hint}"
        )
    })?;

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
        // **这轮实际用的是哪个模型、为什么换的。**
        //
        // 不写这一条，面板上只会看到「总管正常」—— 但跑的是备用模型，
        // 没人知道。备用模型和主模型不是一个，输出风格会变；
        // 面板上必须能看出「现在是谁在管」。
        "model": used_model,
        "primaryModel": st.planner_model,
        "fallbackUsed": used_model != st.planner_model,
        "maxTokens": token_budget,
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

/// 调一次模型，主模型的上游不可用时依次换备用模型。
///
/// ## 为什么需要它（2026-12-13）
///
/// `aggregate/deepseek-v4-1-flash` 的上游被限流，网关一路 502，
/// 总管连败 96 次，**整个 6 小时观测窗口里一次都没成功**。
/// 固定工作流照跑，但没有新任务 —— 面板上只有「总管」那格在报连败。
///
/// 等限流过去不是代码能做的事，换个便宜的模型继续跑是。
///
/// ## 两种失败，两种处置
///
/// | 失败 | 处置 | 为什么 |
/// |---|---|---|
/// | 截断（`finish_reason=length`） | 翻倍 `max_tokens` 重试，**不换模型** | 换模型解决不了「提示词太长」 |
/// | 上游不可用（502/429/限流） | 换下一个模型 | 同一个模型再试还是同样的 502 |
///
/// 认错一个就是白试：把截断当成上游问题会换到一个同样截断的模型；
/// 把 502 当成截断会翻倍三次再撞同一个墙。
///
/// ## 冷却
///
/// 一个模型失败后进 [`COOLDOWN_SECS`] 冷却期，期间直接跳过。
/// 限流是几分钟到几十分钟的窗口，冷却期内再试只会白等一个
/// `timeout(180)`。实测 deepseek 那一侧限流持续了整整 6 小时 ——
/// 冷却表把「每轮都先撞一次墙」变成「直接跳过它」。
///
/// ## 记账
///
/// **每次真的发出去请求前都记一次额度**，包括换模型的重试。
/// 不记的话备用链会变成绕过每日额度闸的后门。
///
/// ## 返回
///
/// `(正文, 实际用的模型, 最终的 max_tokens)`。
/// 模型名要给面板看 —— 备用模型和主模型不是一个，
/// 不说出来就等于「总管正常」四个字在骗人。
///
/// `pub` 是为了让集成测试能起一个假网关，直接验「主模型 502 → 换备用 → 拿到正文」
/// 这条路真的走得通。判定逻辑在 `llm.rs` 里单测，但「换了没有、换完能不能跑」
/// 只有跑一遍才知道。
pub async fn complete_with_fallback(
    st: &Arc<AppState>,
    base: Value,
    mut token_budget: u32,
) -> Result<(String, String, u32)> {
    let now = chrono::Utc::now().timestamp();
    // 主模型排第一，后面跟着备用链。主模型自己在冷却期也照样排在第一位 ——
    // 跳过它的逻辑在循环里，不在链的构造里：链要保持完整，冷却期一过就能立刻用回主模型。
    let chain: Vec<String> = std::iter::once(st.planner_model.clone())
        .chain(st.planner_fallbacks.iter().cloned())
        .collect();

    let mut tried: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut last_err: Option<anyhow::Error> = None;

    for model in &chain {
        if st.llm_cooldowns.is_cooling(model, now) {
            skipped.push(model.clone());
            continue;
        }
        tried.push(model.clone());

        // **每次真发请求前记账。** 换模型也算一次调用 ——
        // 不记的话备用链就成了绕过每日额度闸的后门。
        st.store.note_planner_call();

        let mut req = base.clone();
        if let Some(m) = req.as_object_mut() {
            m.insert("model".into(), json!(model));
            m.insert("max_tokens".into(), json!(token_budget));
        }

        match st.llm.complete(&req).await {
            Ok(c) => {
                st.llm_cooldowns.mark_ok(model);
                if !skipped.is_empty() || tried.len() > 1 {
                    tracing::warn!(
                        model = %model,
                        tried = ?tried,
                        skipped = ?skipped,
                        "主模型不可用，已换用备用模型跑完这一轮"
                    );
                }
                return Ok((c, model.clone(), token_budget));
            }
            // **被截断就翻倍重试，最多两次，不换模型。**
            //
            // 推理型模型把预算花在 `reasoning_content` 上、正文空着 ——
            // 那是一种「必然会发生」的故障，不是偶发抖动。
            // 光靠把固定值调大只是降低概率；认出来再翻倍才是确定性的。
            //
            // 为什么是两次而不是一次：2026-12-12 实测，
            // 8192 被吃光、翻到 16384 又被吃光。差一点就够的时候，
            // 只重试一次等于「差一点也没用」。
            //
            // 为什么不是无限：再截断说明提示词本身有问题
            // （比如某段无限增长），无限重试会烧光额度还不解决。
            Err(e) if crate::llm::is_truncated(&e) => {
                let mut cur = e;
                let mut recovered: Option<String> = None;
                for attempt in 0..2 {
                    let prev = token_budget;
                    token_budget = token_budget.saturating_mul(2);
                    tracing::warn!(
                        prev,
                        retry = token_budget,
                        attempt = attempt + 1,
                        model = %model,
                        "总管输出被 max_tokens 截断（推理占满了预算），翻倍重试"
                    );
                    if let Some(m) = req.as_object_mut() {
                        m.insert("max_tokens".into(), json!(token_budget));
                    }
                    st.store.note_planner_call();
                    match st.llm.complete(&req).await {
                        // `for` 循环不能 `break` 带值，所以用一个 Option 接住。
                        Ok(c) => {
                            recovered = Some(c);
                            break;
                        }
                        Err(e2) if crate::llm::is_truncated(&e2) => {
                            cur = e2;
                            continue;
                        }
                        Err(e2) => return Err(e2),
                    }
                }
                match recovered {
                    Some(c) => {
                        st.llm_cooldowns.mark_ok(model);
                        return Ok((c, model.clone(), token_budget));
                    }
                    None => {
                        return Err(cur).context(format!(
                            "连续 3 次被 max_tokens 截断（最后预算 {token_budget}，模型 {model}）。\n\
                             这不是偶发 —— 推理把预算吃光了，正文一个字没出来。\n\
                             要么提示词太长（检查有没有某段在无限增长），\
                             要么模型这一轮确实需要更长时间思考。"
                        ));
                    }
                }
            }
            // 上游不可用：记冷却，换下一个模型。
            Err(e) if crate::llm::is_upstream_unavailable(&e) => {
                st.llm_cooldowns.mark_failed(model, now);
                tracing::warn!(
                    model = %model,
                    error = %e,
                    "模型上游不可用，冷却并换下一个"
                );
                last_err = Some(e);
                continue;
            }
            // 认不出原因的失败：原样抛出，不换模型。
            //
            // 「网关返回的不是完整 JSON」可能是代理截断，换模型没用；
            // 也可能是模型吐了脏东西，那换模型有用。**判不准就按原样失败**，
            // 乱换模型会把「真正的 bug」伪装成「模型不可用」。
            Err(e) => return Err(e),
        }
    }

    // 整条链都试完了。
    let e = last_err.unwrap_or_else(|| {
        anyhow::anyhow!(
            "所有候选模型都在冷却期，没有一个可以试（跳过：{}）。\n\
             冷却期是 {} 秒；等它过去，或给 COR3_MODEL_FALLBACKS 换一批候选。",
            skipped.join("、"),
            crate::llm::COOLDOWN_SECS
        )
    });
    Err(e).context(format!(
        "模型链全部不可用（试过：{}；冷却中跳过：{}）。\n\
         备用链来自 COR3_MODEL_FALLBACKS，默认是三个实测可用的便宜模型。\n\
         没有备用链时主模型一被限流，总管就会一直连败到人来看 —— \
         2026-12-13 实测连败 96 次、整个 6 小时观测窗口一次没成功。",
        if tried.is_empty() {
            "（一个都没试）".to_string()
        } else {
            tried.join("、")
        },
        if skipped.is_empty() {
            "（无）".to_string()
        } else {
            skipped.join("、")
        },
    ))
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

/// 把模型输出削成「一段能解析的 JSON」。
///
/// ## 为什么用「试解析 + 逐步放宽」而不是一套固定规则
///
/// 模型的输出形态会变：有时带代码围栏、有时带 `<result>` 标签、
/// 有时前后各写一段解释。**先写死一套剥离规则，规则没覆盖到的新形态
/// 就会让整次调用白花**（额度 400 里的一次）。
///
/// 而 2026-12-11 实测的那种形态特别刁：`</result>` 出现在
/// JSON **之后**，前面什么都没有：
///
/// ```text
/// "}</result>
/// 花括号：16 个 { / 16 个 }
/// ```
///
/// 报错 `trailing characters at line 1 column 3336` ——
/// JSON 本身完全正确，只是后面跟着尾巴。
///
/// ## 顺序
///
/// 1. 原样试一次（最常见，也最便宜）
/// 2. 剥代码围栏
/// 3. 剥两端标签
/// 4. 取第一个 `{` 到最后一个 `}`
/// 5. 组合 2+3+4
///
/// 每一层只在**上一层失败时**才试 —— 不预先猜。
fn strip_fences(s: &str) -> String {
    fn ok(t: &str) -> bool {
        serde_json::from_str::<serde_json::Value>(t.trim()).is_ok()
    }

    let raw = s.trim();
    if ok(raw) {
        return raw.to_string();
    }

    // 剥代码围栏
    let unfenced = {
        let t = raw
            .strip_prefix("```json")
            .or_else(|| raw.strip_prefix("```"))
            .unwrap_or(raw);
        t.strip_suffix("```").unwrap_or(t).trim().to_string()
    };
    if ok(&unfenced) {
        return unfenced;
    }

    // 剥两端标签。
    //
    // 判据是「标签必须把 JSON 包在中间」：`<result>{...}</result>`。
    // 只有 JSON **之后**有标签时（实测那种），这一层不生效 ——
    // 那种交给下一层按花括号切。
    let untagged = {
        let t = unfenced.as_str();
        match (t.find('>'), t.rfind('<')) {
            (Some(open), Some(close)) if open < close => {
                let inner = t[open + 1..close].trim();
                if inner.contains('{') && ok(inner) {
                    inner.to_string()
                } else {
                    t.to_string()
                }
            }
            _ => t.to_string(),
        }
    };
    if ok(&untagged) {
        return untagged;
    }

    // 取第一个 `{` 到与它配对的那个 `}`。
    //
    // **不能简单取「最后一个 `}`」。**
    //
    // 2026-12-11 实测的原文：
    //
    //   {"decisions":[],"notes":"ok"}</result>
    //   花括号：2 个 { / 2 个 }
    //
    // 那段说明里本身就有 `{` 和 `}` —— 取最后一个 `}` 会把说明也包进来，
    // 解析报 `Extra data: line 1 column 30`。
    //
    // 正确做法：从第一个 `{` 开始扫，按括号深度配对，深度归零就停。
    // 同时要跳过字符串里的括号（`"reason": "a } b"` 是完全合法的 JSON）。
    let braced = take_first_json_object(&untagged);
    if ok(&braced) {
        return braced;
    }

    // 都不行就把最宽松的那份交出去 —— 让调用方的报错带上真实内容，
    // 而不是给一个「什么都没做」的空串。
    braced
}

/// 从字符串里取出**第一个括号配对完整的 JSON 对象**。
///
/// 扫描时跟踪两件事：
///   1. 括号深度
///   2. 是否在字符串内部（`"` 之间，考虑 `\"` 转义）
///
/// 字符串内部的 `{` / `}` 不算深度 —— 否则 `"key": "a } b"` 会让
/// 深度提前归零，切出来的对象缺一半。
///
/// 括号不配对时返回剩下的全部（让调用方拿真实内容去报错，
/// 而不是给个空串）。
fn take_first_json_object(s: &str) -> String {
    let start = match s.find('{') {
        Some(i) => i,
        None => return s.trim().to_string(),
    };

    let bytes = s.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;

    for (i, &b) in bytes.iter().enumerate().skip(start) {
        if in_str {
            if escaped {
                escaped = false;
                continue;
            }
            match b {
                b'\\' => escaped = true,
                b'"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return s[start..=i].to_string();
                }
            }
            _ => {}
        }
    }

    // 没配对上：把从 `{` 到结尾都交出去
    s[start..].trim().to_string()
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

    /// **模型把上游的 XML 标签一起吐出来时也要能解析。**
    ///
    /// 2026-12-11 实测的错误原文：
    ///
    /// ```text
    /// 总管输出不是合法的 JSON。
    /// 结尾是：…4/seq5/seq6 的节点近期多次「排队超时」…
    /// "}</result>
    /// 花括号：16 个 { / 16 个 }
    /// ```
    ///
    /// 报错是 `trailing characters at line 1 column 3336` ——
    /// JSON 本身完全正确，只是后面跟着 `</result>` 和一段说明。
    ///
    /// 模型不知道自己被包在哪个标签里，那是上游的事，但它会模仿。
    /// 这条不处理的话，那一次总管调用就白花了（额度 400 里的一次）。
    #[test]
    fn parses_json_wrapped_in_result_tags() {
        let raw = "{\"decisions\":[],\"notes\":\"ok\"}</result>\n花括号：2 个 { / 2 个 }";
        let out: PlannerOut =
            serde_json::from_str(&strip_fences(raw)).expect("外层标签和尾部说明必须被削掉");
        assert_eq!(out.notes, "ok");
    }

    /// JSON 前后各有一段解释时也要能解析。
    #[test]
    fn parses_json_with_surrounding_prose() {
        let raw = "好的，我的判断如下：\n{\"decisions\":[],\"notes\":\"n\"}\n以上就是本轮的决定。";
        let out: PlannerOut = serde_json::from_str(&strip_fences(raw)).expect("前后废话必须被削掉");
        assert_eq!(out.notes, "n");
    }

    /// **字符串里的 `<` 不许被当成标签切掉。**
    ///
    /// 这条守的是第 2 层处理的边界：`"reason": "a < b"` 是完全合法的
    /// JSON。如果无脑取 `find('<')`，会把字符串切断、整个 JSON 毁掉。
    ///
    /// 判据是「标签必须在两端」—— 中间的 `<` 不动。
    #[test]
    fn does_not_mistake_less_than_in_string_for_a_tag() {
        let raw = r#"{"decisions":[],"notes":"a < b 且 c > d"}"#;
        let out: PlannerOut =
            serde_json::from_str(&strip_fences(raw)).expect("字符串里的尖括号不许被当成标签");
        assert_eq!(out.notes, "a < b 且 c > d");
    }

    /// **说明文字里的花括号不许被算进 JSON。**
    ///
    /// 这是 2026-12-11 实测那次真正卡住的地方。原文结尾：
    ///
    /// ```text
    /// {"decisions":[],"notes":"ok"}</result>
    /// 花括号：2 个 { / 2 个 }
    /// ```
    ///
    /// 那段说明**本身就含 `{` 和 `}`**。所以「取最后一个 `}`」
    /// 会把说明也包进来，解析报 `Extra data: line 1 column 30`。
    ///
    /// 正确做法是按括号深度配对，深度归零就停。
    #[test]
    fn ignores_braces_in_trailing_prose() {
        let raw = "{\"decisions\":[],\"notes\":\"ok\"}</result>\n花括号：2 个 { / 2 个 }";
        let out: PlannerOut =
            serde_json::from_str(&strip_fences(raw)).expect("说明文字里的花括号不许干扰");
        assert_eq!(out.notes, "ok");
    }

    /// **字符串里的花括号不许影响配对。**
    ///
    /// `"reason": "a } b"` 是完全合法的 JSON。如果扫描时不看字符串状态，
    /// 那个 `}` 会让深度提前归零，切出来的对象缺一半。
    #[test]
    fn braces_inside_strings_do_not_close_the_object() {
        let raw = r#"{"decisions":[],"notes":"a } b { c"}"#;
        let out: PlannerOut =
            serde_json::from_str(&strip_fences(raw)).expect("字符串里的花括号不许影响配对");
        assert_eq!(out.notes, "a } b { c");
    }

    /// 转义引号也不许把字符串状态搞乱。
    #[test]
    fn escaped_quotes_do_not_break_scanning() {
        let raw = r#"{"decisions":[],"notes":"引号 \" 和花括号 } 都在字符串里"}"#;
        let out: PlannerOut = serde_json::from_str(&strip_fences(raw)).expect("转义引号要正确处理");
        assert!(out.notes.contains("花括号"));
    }

    /// 嵌套对象不许被截断。
    ///
    /// 取第一个 `}` 会把 `decisions` 数组里的对象切断 ——
    /// `PlannerOut` 永远有嵌套，所以只能取最后一个 `}`。
    #[test]
    fn keeps_nested_objects_intact() {
        let raw = r#"{"decisions":[{"account":"seq1","kind":"daily","actions":[{"do":"wait","ms":100}]}],"notes":"x"}"#;
        let out: PlannerOut = serde_json::from_str(&strip_fences(raw)).expect("嵌套结构必须完整");
        assert_eq!(out.decisions.len(), 1);
        assert_eq!(out.decisions[0].actions.len(), 1);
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
    ///
    /// 2026-12-10 更新：主线脚本现在都有 `defaults`，
    /// 所以正确说法从「缺参数会跳过」变成「不给就用 defaults」。
    /// 断言跟着改，但仍要守住核心：模型必须知道 args 这个字段存在、
    /// 以及占位符长什么样。
    #[test]
    fn prompt_explains_playbook_args() {
        assert!(SYSTEM_PROMPT.contains("args"), "提示词没提 args");
        assert!(SYSTEM_PROMPT.contains("${jobId}"), "提示词没给占位符示例");
        assert!(
            SYSTEM_PROMPT.contains("defaults"),
            "提示词要说明主线脚本带 defaults —— 不传 args 也能跑完整步骤。\n\
             这一点很重要：总管以前不带 args，而脚本当时没有默认值，\n\
             结果 12 步全跳过、任务报 done 而一步没跑。"
        );
        let catalog = action_catalog().to_string();
        assert!(catalog.contains("args"), "动作表里 playbook 没有 args 字段");
    }

    /// 提示词必须带 ACT3 主线知识，否则总管只能瞎派。
    ///
    /// ## 为什么要有这条
    ///
    /// 2026-12-10 用户说「主线进度目前还是没在推，能不能用网关里的总管来推」。
    /// 查下来总管提示词只写了「推剧情不刷钱」这个方向，
    /// **没写剧情具体走到哪一步该做什么** —— 模型只能派出
    /// `observe_status` 加一个空 playbook，或者干脆派刷钱任务。
    ///
    /// 现在提示词里有：四个判据（progress / versions / components /
    /// get.login.status）+ ACT3 十步对照表 + 五条判断铁律。
    ///
    /// 这条守卫钉住那些**关键事实**不许被删：
    /// 删了就等于让总管重新变成瞎派。
    #[test]
    fn prompt_carries_act3_story_knowledge() {
        // 关键剧情物：出现了就说明 Step4-8 已过
        for needle in ["KRVA_BB.png", "Mantis_drone_R4RD", "Chris_Tong.txt"] {
            assert!(
                SYSTEM_PROMPT.contains(needle),
                "提示词里没有主线关键物 `{needle}`。\n\
                 它的作用是让总管判断「这个号走到哪了」——\n\
                 桌面已有这些文件说明 Step4-8 已过，不该再回头做。"
            );
        }

        // 判据函数名：拿真实状态靠它们
        for needle in [
            "__cor3AutoJobGetNetworkMap",
            "__cor3AutoJobGetLoginStatus",
            "__cor3RequestLoadout",
        ] {
            assert!(
                SYSTEM_PROMPT.contains(needle),
                "提示词里没有判据函数 `{needle}`。\n\
                 没有它，总管只能看界面文字猜，而界面文字不含 hackPower。"
            );
        }

        // 关键判据字段
        for needle in [
            "hackTools",
            "serverDefenceRate",
            "accessType",
            "activeAccesses",
        ] {
            assert!(
                SYSTEM_PROMPT.contains(needle),
                "提示词里没有判据字段 `{needle}`。\n\
                 这几个是「为什么打不开这台服」的唯一答案来源。"
            );
        }

        // 不许再拿那个死键当唯一进度源
        assert!(
            SYSTEM_PROMPT.contains("不可靠"),
            "提示词必须写明 `system-flow-progress` 不可靠。\n\
             2026-12-10 实测六个号全是 stage:os / completed:false，\n\
             从 11-10 起一个字节没动 —— 只看它会让总管以为所有号都在第一章。"
        );
    }

    /// 动作表必须跟得上执行器。
    ///
    /// 2026-12-10 加了 `back` / `app_close_all` / `post_message`，
    /// 以及 `helper_call` 的 `waitFor`。动作表不更新的话，
    /// 模型永远不知道这些能力存在 —— 等于白加。
    #[test]
    fn action_catalog_lists_new_actions() {
        let catalog = action_catalog().to_string();
        for needle in ["back", "app_close_all", "post_message", "waitFor"] {
            assert!(
                catalog.contains(needle),
                "动作表里没有 `{needle}`。\n\
                 执行器已经支持它，但模型看不到 —— 那等于这个能力不存在。"
            );
        }
        // 按键白名单也要跟上（E / A / R 是游戏里真实显示的键位提示）
        assert!(
            catalog.contains("E|A|R") || catalog.contains("|E|A|R"),
            "按键清单里要有 E / A / R —— 星图上的 [E] 连接、[A] 登录都是靠它们。"
        );
    }

    /// 请求必须显式给 `max_tokens`，且报错要能区分「截断」与「语法错」。
    ///
    /// ## 这条守的是哪次故障（2026-12-11）
    ///
    /// 总管连续失败，`lastError` 是：
    ///
    /// ```text
    /// 总管输出不是合法的 JSON：{"decisions":[{"account":"seq2",...
    ///                          "name":"m
    /// ```
    ///
    /// 停在 `"name":"m` —— **输出被截断**。而报错只说「不是合法 JSON」，
    /// 会让人以为是提示词写坏了，去改提示词、改格式、加示例，全白费。
    ///
    /// 两件事都要守：
    /// 1. 请求里必须有 `max_tokens`（网关默认值太小，六个号的决策装不下）
    /// 2. 解析失败时要把「结尾长什么样」和「括号差多少」写进错误
    #[test]
    fn planner_requests_enough_tokens_and_diagnoses_truncation() {
        // 1) 请求里必须有 max_tokens
        let Some(req_at) = SYSTEM_PROMPT.len().checked_sub(SYSTEM_PROMPT.len()) else {
            unreachable!()
        };
        let _ = req_at;
        // 请求是运行时构造的（在 attempt 里），只能查源码。
        // 用 include_str 拿到本文件自身，找 "max_tokens" 这个键。
        let src = include_str!("planner.rs");
        // 找**真正的请求字段**（`"max_tokens":` 后面跟数字），不是注释里的词。
        //
        // 反证时踩过：第一版只查 `src.contains("\"max_tokens\"")`，
        // 把注释里那句「必须显式给 max_tokens」也命中了，
        // 删掉真实字段后测试照样绿。
        let has_field = src
            .lines()
            .any(|l| l.trim_start().starts_with(r#""max_tokens":"#));
        assert!(
            has_field,
            "总管请求必须显式给 max_tokens（要的是真的 JSON 字段，不是注释里提一句）。\n\
             不给的话网关用默认值（很多实现是 512/1024），\n\
             六个号各一条决策装不下，JSON 被截断，整轮作废。"
        );

        // 2) 解析失败要能看出是截断
        assert!(
            src.contains("这看起来是输出被截断了"),
            "解析失败时必须能区分截断与语法错。\n\
             只说「不是合法 JSON」会让人去改提示词，而真相是 max_tokens 太小。"
        );
        assert!(
            src.contains("花括号"),
            "必须把括号配平情况写出来 —— 那是判断截断最直接的依据"
        );
        // 结尾要打出来（截断时结尾是关键线索）
        assert!(
            src.contains("结尾是："),
            "必须把输出的结尾打出来。截断时那几十个字符就是全部线索。"
        );
    }

    /// **截断重试必须是两次，且起步预算够大。**
    ///
    /// ## 这条守的是哪次连续 4 轮失败（2026-12-12 实测）
    ///
    /// ```text
    /// planner.failed × 4，全是同一条：
    ///   finish_reason=length，message.content 是 null=true
    /// ```
    ///
    /// 推理占满 8192、正文一个字没写；翻倍到 16384 又被吃光。
    ///
    /// 提示词又长大了 —— 现在含 SYSTEM_PROMPT、19 个 observe 字段的
    /// action_catalog、六号快照、13 条操作记忆。输入越大思考越长。
    ///
    /// 修法两条都要：
    ///   1. 起步 8192 → 12288
    ///   2. 重试次数 1 → 2（12288 → 24576 → 49152）
    ///
    /// 只改起点不加重试：差一点的时候照样失败。
    /// 只加重试不改起点：第一次白花掉的额度更多。
    #[test]
    fn truncation_retries_twice_with_a_bigger_start() {
        let src = include_str!("planner.rs");

        assert!(
            src.contains("let mut token_budget: u32 = 12288;"),
            "起步预算必须是 12288。\n\
             8192 实测被推理吃光过（连续 4 轮 planner.failed）。\n\
             提示词现在含 SYSTEM_PROMPT + 19 个 observe 字段 + 六号快照 + 操作记忆，\n\
             比定 8192 那轮长得多。"
        );
        assert!(
            src.contains("for attempt in 0..2 {"),
            "截断后必须重试**两次**（12288 → 24576 → 49152）。\n\
             只重试一次时，差一点够的情况等于白试 ——\n\
             实测 8192 被吃光、16384 又被吃光。"
        );
        assert!(
            src.contains("连续 3 次被 max_tokens 截断"),
            "三次都失败要报一条能指向根因的错误，\n\
             而不是把最后一次的原始错误直接抛出去。"
        );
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
