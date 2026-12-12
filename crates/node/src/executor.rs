//! 执行器：把任务里的动作逐个做出来，每步留下证据。

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use cor3_common::{Action, Evidence, Task, TaskState};
use serde_json::{json, Value};

use crate::bitbrowser::BitBrowser;
use crate::cdp::{click_by_text_count_js, click_by_text_js, Cdp};
use crate::guard::Guard;

pub struct Outcome {
    pub state: TaskState,
    pub result: Value,
    pub evidence: Vec<Evidence>,
    pub guard_hit: Option<crate::guard::GuardStop>,
}

/// 一个脚本跑了多少步、跳过多少步、以及它实际收到了什么参数。
///
/// 跳过不是错误：脚本里带 `${参数}` 的步骤在没给参数时整步跳过，
/// 一份脚本因此能当两份用。但跳过必须留下痕迹——账本上看到「跳过 2 步」
/// 就知道是参数没对上，而不是脚本里的动作悄悄没执行。
///
/// `args` 是「这一轮它到底拿到了什么」的快照：只有跳过步数，还是分不清
/// 是没写 `jobId`、写成了 `jobID`、还是写了空串。快照由
/// `cor3_common::args_snapshot` 生成（排序、截断、密钥打码），节点不自己拼。
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybookStat {
    pub name: String,
    pub ran: usize,
    pub skipped: usize,
    pub args: Value,
}

/// 汇总成任务结果里的 `playbooks` 字段，同时返回跳过总步数。
pub fn playbook_report(stats: &[PlaybookStat]) -> (Value, usize) {
    let skipped: usize = stats.iter().map(|s| s.skipped).sum();
    let rows: Vec<Value> = stats
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "ran": s.ran,
                "skipped": s.skipped,
                "args": s.args,
            })
        })
        .collect();
    (json!(rows), skipped)
}

pub struct Executor {
    bb: BitBrowser,
    extension_dir: String,
    evidence_root: PathBuf,
    playbook_dir: PathBuf,
    /// 是否允许自行打开关闭着的环境。默认 false。
    allow_open: bool,
}

impl Executor {
    pub fn new(
        bb: BitBrowser,
        extension_dir: impl Into<String>,
        evidence_root: impl Into<PathBuf>,
        playbook_dir: impl Into<PathBuf>,
        allow_open: bool,
    ) -> Self {
        Self {
            bb,
            extension_dir: extension_dir.into(),
            evidence_root: evidence_root.into(),
            playbook_dir: playbook_dir.into(),
            allow_open,
        }
    }

    /// 确认环境可用。
    ///
    /// `allow_open=false`（默认）时只探测，绝不自行打开：重新打开环境会让浏览器重载，
    /// 有丢登录授权的风险。环境没开就报错，由人决定什么时候开。
    pub async fn ensure_env(&self, env_id: &str) -> Result<()> {
        if self.bb.port_of(env_id).await.is_ok() {
            return Ok(());
        }
        if !self.allow_open {
            return Err(anyhow!(
                "环境 {env_id} 当前没有打开。程序不会自行打开（重新打开会重载页面，可能丢失登录授权），请先在指纹浏览器里手动启动它"
            ));
        }
        tracing::warn!(env = %env_id, "配置允许自动打开环境，正在打开；注意这会让页面重新加载");
        self.bb.open(env_id, &self.extension_dir).await?;
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if self.bb.port_of(env_id).await.is_ok() {
                return Ok(());
            }
        }
        Err(anyhow!("环境 {env_id} 打开后 60 秒内仍没有端口"))
    }

    /// 生成一次心跳快照：端口、扩展函数数、定时器数量、当前网址。
    pub async fn snapshot(&self, alias: &str, env_id: &str) -> cor3_common::Snapshot {
        let at = chrono::Utc::now().timestamp();
        let mut snap = cor3_common::Snapshot {
            account: alias.to_string(),
            env_id: env_id.to_string(),
            cdp_up: false,
            helper_loaded: false,
            alarm_count: 0,
            url: String::new(),
            at,
        };
        let Ok((ws, url)) = self.bb.page_target(env_id).await else {
            return snap;
        };
        snap.url = url;
        let Ok(mut cdp) = Cdp::connect(&ws).await else {
            return snap;
        };
        snap.cdp_up = true;
        if let Ok(n) = cdp
            .eval("Object.keys(window).filter(k => k.startsWith('__cor3')).length")
            .await
        {
            snap.helper_loaded = n.as_u64().unwrap_or(0) > 0;
        }
        if let Ok(report) = self.extension_state(env_id).await {
            snap.alarm_count = report.alarms;
        }
        snap
    }

    /// 读扩展后台的真实状态：已注册的定时器数量，以及关键开关是否真的写进去了。
    pub async fn extension_state(&self, env_id: &str) -> Result<ExtensionState> {
        let ws = self.bb.extension_target(env_id).await?;
        let mut cdp = Cdp::connect(&ws).await?;
        let js = r#"(async () => {
  const keys = ["autoFinishAllJobsEnabled","autoChoose","automationQueueStatus","COR3_DAILY_HACK_DISABLE_TOGGLE"];
  const got = await chrome.storage.sync.get(keys);
  const alarms = await chrome.alarms.getAll();
  return JSON.stringify({ got, alarms: alarms.map(a => a.name) });
})()"#;
        let v = cdp.eval(js).await?;
        let text = v.as_str().unwrap_or("{}");
        let parsed: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let alarms = parsed
            .get("alarms")
            .and_then(Value::as_array)
            .map(|a| a.len() as u32)
            .unwrap_or(0);
        let enabled = parsed
            .pointer("/got/autoFinishAllJobsEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(ExtensionState { alarms, enabled })
    }

    /// 把扩展开关写进 chrome.storage.sync，写完回读确认，并确保定时器已注册。
    pub async fn maintain_extension(&self, env_id: &str) -> Result<ExtensionState> {
        let ws = self.bb.extension_target(env_id).await?;
        let mut cdp = Cdp::connect(&ws).await?;
        let js = r#"(async () => {
  const want = {
    autoFinishAllJobsEnabled: true,
    autoIceWallEnabled: false,
    autoChoose: true,
    autoChooseMerc: true,
    autoChooseUsolFirst: true,
    noWaitAutoChoose: true,
    automationQueueStatus: true,
    COR3_DAILY_HACK_DISABLE_TOGGLE: false,
    COR3_FETCH_DAILY_OPS: true
  };
  await chrome.storage.sync.set(want);
  const back = await chrome.storage.sync.get(Object.keys(want));
  const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const missing = Object.keys(want).filter(k => !eq(back[k], want[k]));
  if (!chrome.alarms.getAll) return JSON.stringify({ missing, alarms: -1 });
  const alarms = await chrome.alarms.getAll();
  if (alarms.length === 0 && chrome.alarms.create) {
    chrome.alarms.create("autoFinishAllJobs", { periodInMinutes: 30 });
  }
  const after = await chrome.alarms.getAll();
  // autoRefresh 不写，只查。它一旦为 true 扩展会自己刷市场页面，
  // 那是唯一可能触发整页重载的开关，必须盯住而不是覆盖。
  const risky = [];
  const cur = await chrome.storage.sync.get(["autoRefresh", "autoIceWallEnabled"]);
  if (cur.autoRefresh && Object.values(cur.autoRefresh).some(Boolean)) risky.push("autoRefresh=true");
  if (cur.autoIceWallEnabled) risky.push("autoIceWallEnabled=true");
  return JSON.stringify({ missing, risky, alarms: after.length });
})()"#;
        let v = cdp.eval(js).await?;
        let text = v.as_str().unwrap_or("{}");
        let parsed: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let missing_keys: Vec<String> = parsed
            .get("missing")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if !missing_keys.is_empty() {
            return Err(anyhow!("开关写入后回读不一致：{}", missing_keys.join(", ")));
        }
        let risky: Vec<String> = parsed
            .get("risky")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if !risky.is_empty() {
            return Err(anyhow!(
                "发现可能导致页面重载的开关是开着的：{}（不会自动改，需要人确认）",
                risky.join(", ")
            ));
        }
        let alarms = parsed.get("alarms").and_then(Value::as_i64).unwrap_or(0);
        Ok(ExtensionState {
            alarms: alarms.max(0) as u32,
            enabled: true,
        })
    }

    pub async fn run_task(
        &self,
        task: &Task,
        // 账号是否被冻结。为真时护栏按 Critical 处理，
        // 只允许只读动作，写动作直接拒绝并落 G4 事件。
        frozen: bool,
        alias: &str,
        env_id: &str,
        guard: &mut Guard,
    ) -> Outcome {
        guard.begin_task();
        let dir = self.task_dir(alias, &task.id);
        let _ = std::fs::create_dir_all(&dir);

        let mut evidence: Vec<Evidence> = vec![];
        let mut status: Option<StatusReading> = None;
        let mut observed = serde_json::Map::new();
        let mut books: Vec<PlaybookStat> = vec![];

        if let Err(e) = self.ensure_env(env_id).await {
            return Outcome {
                state: TaskState::Failed,
                // 环境起不来是**环境问题**不是任务问题，所以带上完整原因
                // 让执行 agent 能判成 UiNotFound 之外的类型。判不出来就落 Unknown 不自动解封。
                result: json!({"error": format!("{e:#}")}),
                evidence,
                guard_hit: None,
            };
        }
        let (mut cdp, url) = match self.pick_page(env_id).await {
            Ok(v) => v,
            Err(e) => {
                return Outcome {
                    state: TaskState::Failed,
                    result: json!({"error": format!("{e:#}")}),
                    evidence,
                    guard_hit: None,
                }
            }
        };

        for (idx, action) in task.actions.iter().enumerate() {
            if let Err(hit) = guard.check(action, frozen) {
                let state = if hit.is_critical() {
                    TaskState::Blocked
                } else {
                    TaskState::Failed
                };
                return Outcome {
                    state,
                    result: with_books(
                        json!({
                            "error": hit.detail,
                            "rule": hit.rule,
                            "step": idx,
                            "url": url,
                        }),
                        &books,
                    ),
                    evidence,
                    guard_hit: Some(hit),
                };
            }

            let step_result = self
                .execute(
                    action,
                    env_id,
                    &mut cdp,
                    guard,
                    &dir,
                    &mut evidence,
                    &mut status,
                    &mut books,
                    &mut observed,
                )
                .await;

            match step_result {
                Ok(note) => {
                    // observe_* 的输出要进 result，否则任务只回一个 url，外部什么也看不到。
                    //
                    // `ext_trigger ext_state` 也走这条路：它是**只读观察**，
                    // 输出是「这个号有几个定时器、哪些开关开着」，
                    // 不进 result 的话服务器拿不到，等于白读一次。
                    //
                    // 其它 `ext_trigger`（auto_jobs 等）是**写操作**，
                    // 它们的 note 只进 evidence —— 那些是「我做了什么」，
                    // 不是「现在是什么状态」，不该混进 result 被当成读数。
                    // 哪些动作的输出算「读数」，由 `collect_reading` 统一判，
                    // 两处调用点（顶层 action 与脚本内 step）共用同一份规则。
                    collect_reading(action, &note, &mut observed);
                    evidence.push(Evidence {
                        kind: "step".into(),
                        path: None,
                        inline: Some(format!("{} {} {}", idx, action.name(), note)),
                        at: chrono::Utc::now().timestamp(),
                    });
                }
                Err(e) => {
                    // 出错后无法判断是否已经产生写入 → unknown，不重试
                    //
                    // **`{:#}` 不能省。** `to_string()` 只给最外层，
                    // 而这里的最外层往往是「脚本 X 第 N 步失败」这种包装，
                    // 真正的原因（not-found / 被谁挡住）全在 context 链里。
                    // 2026-12-09 实测：执行 agent 因为拿不到底层原因，
                    // 把所有这类失败判成 Unknown，不敢自动解封，账号卡在 blocked。
                    return Outcome {
                        state: TaskState::Unknown,
                        result: with_books(
                            json!({
                                "error": format!("{e:#}"),
                                "step": idx,
                                "action": action.name(),
                                "url": url,
                            }),
                            &books,
                        ),
                        evidence,
                        guard_hit: None,
                    };
                }
            }
        }

        let mut result = with_books(json!({ "url": url, "steps": task.actions.len() }), &books);
        for (k, v) in observed {
            result[k] = v;
        }
        if let Some(s) = status {
            result["credits"] = json!(s.credits);
            result["renown"] = json!(s.renown);
            // 进度只在真读到 `[n/m]` 时出现：没有这个字段就是「这一轮没读到」，
            // 塞个 0 进去会让 `expect: progress >= 1` 被误判成未达标
            if let Some(p) = s.progress {
                result["progress"] = json!(p);
            }
            if let Some(t) = s.total {
                result["progressTotal"] = json!(t);
            }
            result["raw"] = json!(s.raw);
        }
        Outcome {
            state: TaskState::Done,
            result,
            evidence,
            guard_hit: None,
        }
    }

    fn task_dir(&self, alias: &str, task_id: &str) -> PathBuf {
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        self.evidence_root.join(alias).join(day).join(task_id)
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute(
        &self,
        action: &Action,
        env_id: &str,
        cdp: &mut Cdp,
        guard: &mut Guard,
        dir: &Path,
        evidence: &mut Vec<Evidence>,
        status: &mut Option<StatusReading>,
        books: &mut Vec<PlaybookStat>,
        // 把每一步的读数收进 result，而不只是塞进 evidence。
        //
        // 2026-12-09 实测：`playbook` 之前只把最后一步的输出当结果，
        // 中间的观察步全丢在 evidence 里 —— 脚本跑到第 4 步失败时，
        // 前面读到的 progress / versions / taskbar 全部拿不到，
        // 判断不了卡在哪一阶段。
        observed: &mut serde_json::Map<String, Value>,
    ) -> Result<String> {
        match action {
            Action::ObserveStatus => {
                // 首选：直接读右上角账号面板。不碰终端，不产生任何输入，
                // 也不会让页面重新加载。
                if let Ok(Some(p)) = self.read_panel(cdp).await {
                    guard.note_output(&p.raw);
                    *status = Some(p.clone());
                    return Ok(format!("credits={} renown={}", p.credits, p.renown));
                }

                // 退路：在终端里跑 status。终端没开时才去开。
                self.open_app(cdp, "TERMINAL").await.ok();
                self.terminal(cdp, guard, "status").await?;
                tokio::time::sleep(Duration::from_millis(1200)).await;
                let text = cdp.body_text().await?;
                guard.note_output(&text);
                let parsed = parse_status(&text);
                let raw = text.chars().take(1200).collect::<String>();
                if let Some(p) = &parsed {
                    *status = Some(StatusReading {
                        credits: p.0,
                        renown: p.1,
                        // 终端那条路只有余额与名望，没有 `[n/m]`，进度就留空
                        progress: None,
                        total: None,
                        raw: raw.clone(),
                    });
                }
                Ok(parsed
                    .map(|p| format!("credits={} renown={}", p.0, p.1))
                    .unwrap_or_else(|| "未解析到余额".into()))
            }
            Action::ObserveShot { tag } => {
                // 截图是**观察**动作，不是写操作。它失败不该把整条任务判死——
                // 一旦判死，连续三次就把账号推进 blocked（三个号现在就是这个状态）。
                // 所以：失败只记一条 evidence 说明原因，任务继续往下走；
                // 上层看到 evidence 里的 `screenshot-failed` 就知道这一步没成。
                let name = format!(
                    "{}-{}.png",
                    chrono::Utc::now().format("%H%M%S"),
                    tag.clone().unwrap_or_else(|| "shot".into())
                );
                match cdp.screenshot_b64().await {
                    Ok(b64) => {
                        let path = dir.join(&name);
                        if let Ok(bytes) = base64_decode(&b64) {
                            std::fs::write(&path, bytes).ok();
                        }
                        let p = path.to_string_lossy().to_string();
                        evidence.push(Evidence {
                            kind: "screenshot".into(),
                            path: Some(p.clone()),
                            // 同时带上内容，服务器侧落盘；节点本地那份只是备份
                            inline: Some(b64),
                            at: chrono::Utc::now().timestamp(),
                        });
                        Ok(p)
                    }
                    Err(e) => {
                        let why = format!("{e}");
                        evidence.push(Evidence {
                            kind: "screenshot-failed".into(),
                            path: None,
                            inline: Some(format!("{name}: {why}")),
                            at: chrono::Utc::now().timestamp(),
                        });
                        // 任务不算失败，但结果里要说清这一步没成
                        Ok(format!("截图失败（已跳过，不影响任务）：{why}"))
                    }
                }
            }
            Action::ObservePage { fields } => {
                let mut out = serde_json::Map::new();
                for f in fields {
                    let expr = observe_expr(f).ok_or_else(|| {
                        anyhow!(
                            "observe_page 只允许 {}，收到 {f}",
                            OBSERVE_FIELDS.join(" / ")
                        )
                    })?;
                    let v = cdp.eval(expr).await.unwrap_or(Value::Null);
                    out.insert(f.clone(), v);
                }
                let text = serde_json::to_string(&out)?;
                guard.note_output(&text);
                Ok(text)
            }
            Action::AppOpen { app } => {
                self.open_app(cdp, app).await?;
                Ok(format!("open {app}"))
            }
            Action::AppClose { app } => {
                // 原来这里只派发一个 Escape 就返回 Ok，**而且完全忽略 `app` 参数**。
                //
                // 2026-12-08 实测的后果：`{"do":"app_close","app":"BROWSER"}` 报 done，
                // 但 `Application-BROWSER` 依然在 DOM 里（组件数 88 前后不变）——
                // **窗口根本没关**。于是后续「点 NETWORK_MAP」落在被遮住的区域，
                // 画面完全不动，而任务依旧报 done。
                //
                // 这条坑很深：任务成功、日志干净、截图却什么都没变。
                // 唯一能发现的地方是对比操作前后的组件数。
                //
                // 现在的做法：先派发 Escape（有些应用支持），再**按应用名找它的窗口**，
                // 点里面的 `close-app-btn`，最后**回读确认真的没了**才报成功。
                let _ = cdp
                    .eval("document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))")
                    .await;
                tokio::time::sleep(Duration::from_millis(300)).await;

                let js = format!(
                    r#"(() => {{
  const appName = {app};
  // 应用窗口的统一标记是 `Application-<APP>`
  const win = document.querySelector(`[data-component-name="Application-${{appName}}"]`);
  if (!win) return {{ok: true, already: true}};
  // 关闭按钮在窗口内部
  const btn = win.querySelector('[data-component-name="close-app-btn"]')
           || win.querySelector('.close-app-btn')
           || document.querySelector('[data-component-name="close-app-btn"]');
  if (!btn) return {{ok: false, reason: 'no-close-btn'}};
  const r = btn.getBoundingClientRect();
  const x = r.left + r.width / 2, y = r.top + r.height / 2;
  const mk = (t) => t.startsWith('pointer')
    ? new PointerEvent(t, {{bubbles:true, cancelable:true, clientX:x, clientY:y, button:0, view:window}})
    : new MouseEvent(t, {{bubbles:true, cancelable:true, clientX:x, clientY:y, button:0, view:window}});
  for (const t of ['pointerdown','mousedown','pointerup','mouseup']) btn.dispatchEvent(mk(t));
  btn.click();
  return {{ok: true, clicked: true}};
}})()"#,
                    app = serde_json::to_string(app)?
                );
                let r = cdp.eval(&js).await?;
                if r.get("ok").and_then(Value::as_bool) != Some(true) {
                    return Err(anyhow!(
                        "关不掉 {app}：{}",
                        r.get("reason").and_then(Value::as_str).unwrap_or("未知")
                    ));
                }
                tokio::time::sleep(Duration::from_millis(600)).await;

                // **回读确认**：窗口真的没了才算成功。
                // 不回读的话，点了没反应也会报 done —— 那正是原来的毛病。
                let probe = format!(
                    r#"(() => !!document.querySelector('[data-component-name="Application-{}"]'))()"#,
                    app.replace('"', "")
                );
                if cdp.eval(&probe).await?.as_bool() == Some(true) {
                    return Err(anyhow!("{app} 的关闭按钮点了，但窗口还在"));
                }
                Ok(format!("close {app}"))
            }
            Action::AppCloseAll => {
                // 关掉所有可见的应用窗口。
                //
                // 2026-12-09 实测：`ui_click` 改真实鼠标之后第一次跑主线就报
                // 「点击失败 TabBarItem-NETWORK_MAP：被「div」挡住」。
                // 查 foreground 发现挡路的是一个**文件夹窗口**
                // （`Application-019aea65-b0c2-...`），它的名字是 GUID、
                // 每次都不一样，`app_close` 按应用名根本数不出来。
                //
                // 所以这里不按名字点，而是把 DOM 里所有可见的
                // `Application-*` 挨个找出来，点它自己的 `close-app-btn`。
                //
                // 关窗口是纯界面操作，不动任何游戏数据。
                let js = r#"(() => {
  const wins = [...document.querySelectorAll('[data-component-name^="Application-"]')];
  const seen = [];
  let closed = 0;
  for (const w of wins) {
    const r = w.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) continue;
    // 关闭按钮优先在窗口内部找，找不到再退到全局
    let btn = w.querySelector('[data-component-name="close-app-btn"]')
           || w.querySelector('.close-app-btn');
    if (!btn) btn = document.querySelector('[data-component-name="close-app-btn"]');
    if (!btn) continue;
    const br = btn.getBoundingClientRect();
    if (br.width < 1 || br.height < 1) continue;
    const x = br.left + br.width / 2, y = br.top + br.height / 2;
    const mk = (t) => t.startsWith('pointer')
      ? new PointerEvent(t, {bubbles:true, cancelable:true, clientX:x, clientY:y, button:0, view:window})
      : new MouseEvent(t, {bubbles:true, cancelable:true, clientX:x, clientY:y, button:0, view:window});
    for (const t of ['pointerdown','mousedown','pointerup','mouseup']) btn.dispatchEvent(mk(t));
    btn.click();
    seen.push(w.getAttribute('data-component-name'));
    closed++;
  }
  return JSON.stringify({closed, names: seen});
})()"#;
                let v = cdp.eval(js).await?;
                let closed = v.get("closed").and_then(Value::as_u64).unwrap_or(0);
                // 给界面时间真的移除 DOM
                tokio::time::sleep(Duration::from_millis(600)).await;

                // **回读确认**：还有可见窗口就报错，和 app_close 一个标准。
                // 不回读的话，点了没反应也会报成功 —— 那正是原来的毛病。
                let probe = r#"(() => {
  const wins = [...document.querySelectorAll('[data-component-name^="Application-"]')];
  const left = [];
  for (const w of wins) {
    const r = w.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) continue;
    left.push(w.getAttribute('data-component-name'));
  }
  return JSON.stringify({left});
})()"#;
                let p = cdp.eval(probe).await?;
                let left = p
                    .get("left")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if !left.is_empty() {
                    let names: Vec<String> = left
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    return Err(anyhow!(
                        "还有 {} 个窗口关不掉：{}",
                        names.len(),
                        names.join(", ")
                    ));
                }
                Ok(format!("close all ({closed} 个)"))
            }
            Action::Back => {
                // 从整页界面退回桌面。
                //
                // 判据不是「点了按钮」，是「桌面元素回来了」。
                // 2026-12-10 实测：Loadout 打开后组件从 94 掉到 28，
                // `TabBarItem-NETWORK_MAP` 直接消失，而 url 一点没变。
                // 所以只能按组件判。
                //
                // 先试 Escape（有些页面响应），再点「返回」按钮。
                let _ = cdp.press_escape().await;
                tokio::time::sleep(Duration::from_millis(600)).await;

                let desktop_js = r#"(() => {
  return document.querySelectorAll('[data-component-name^="TabBarItem-"]').length;
})()"#;
                let has_desktop = |v: &Value| v.as_u64().map(|n| n > 3).unwrap_or(false);

                let now = cdp.eval(desktop_js).await?;
                if has_desktop(&now) {
                    return Ok("back (已在桌面)".to_string());
                }

                // 找「返回」按钮。文案随语言变，所以同时认几种写法，
                // 再兜底找带 back 语义的组件名。
                let click_js = r#"(() => {
  const words = ['返回', 'Back', 'back'];
  const nodes = [...document.querySelectorAll('div,span,a,button,li')];
  let hit = null;
  for (const n of nodes) {
    const t = (n.innerText || '').trim();
    if (!t || t.length > 8) continue;
    if (words.some(w => t === w || t.includes(w))) {
      const r = n.getBoundingClientRect();
      if (r.width > 1 && r.height > 1) {
        // 取最小的那个：外面套着的大容器也算「包含返回」，但它不是按钮
        if (!hit || r.width * r.height < hit.r.width * hit.r.height) {
          hit = { n, r };
        }
      }
    }
  }
  if (!hit) {
    // 兜底：按组件名找
    const alt = document.querySelector('[data-component-name*="Back"],[data-component-name*="back"]');
    if (alt) {
      const r = alt.getBoundingClientRect();
      if (r.width > 1 && r.height > 1) hit = { n: alt, r };
    }
  }
  if (!hit) return {ok:false, reason:'找不到返回按钮'};
  const x = hit.r.left + hit.r.width / 2, y = hit.r.top + hit.r.height / 2;
  const mk = (t) => t.startsWith('pointer')
    ? new PointerEvent(t, {bubbles:true, cancelable:true, clientX:x, clientY:y, button:0, view:window})
    : new MouseEvent(t, {bubbles:true, cancelable:true, clientX:x, clientY:y, button:0, view:window});
  for (const t of ['pointerdown','mousedown','pointerup','mouseup']) hit.n.dispatchEvent(mk(t));
  hit.n.click && hit.n.click();
  return {ok:true, text:(hit.n.innerText||'').trim(), at:[Math.round(x), Math.round(y)]};
})()"#;
                let r = cdp.eval(click_js).await?;
                if r.get("ok").and_then(Value::as_bool) != Some(true) {
                    let why = r
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("未知原因");
                    return Err(anyhow!(
                        "退回桌面失败：{why}。\n\
                         当前页面既没有桌面任务栏，也没有可点的「返回」按钮 —— \
                         先用 observe_shot 看一眼停在哪一页。"
                    ));
                }

                // **回读确认**：桌面元素真的回来了才算成功。
                // 只报「点了返回」会和以前一样留下假成功。
                let deadline = std::time::Instant::now() + Duration::from_secs(3);
                loop {
                    let v = cdp.eval(desktop_js).await?;
                    if has_desktop(&v) {
                        let n = v.as_u64().unwrap_or(0);
                        return Ok(format!("back (回到桌面，任务栏 {n} 项)"));
                    }
                    if std::time::Instant::now() >= deadline {
                        return Err(anyhow!(
                            "点了「返回」但桌面没回来：3 秒后任务栏仍是 {} 项。\n\
                             这种「点了没反应」必须报失败，否则后面的步骤全落在错的页面上。",
                            v.as_u64().unwrap_or(0)
                        ));
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
            Action::PostMessage { kind, data } => {
                // 往页面发一条 `window.postMessage`，让扩展的 content.js 接住。
                //
                // 这类消息走的是和 `helper_call` 完全不同的通道：
                // `helper_call` 调 `window[fn]`（MAIN world），
                // 而 `COR3_AUTOJOB_ENABLE_*` 由 content.js（isolated world）
                // 监听后去注入 solver 脚本。
                //
                // 现场的诱因：seq5 卡在「ICE WALL 破解」全屏小游戏里，
                // `app_close` 关不掉（不是窗口）、`Escape` 不响应。
                // 而扩展本来就带了 `ice-wall-solver.js`，只是没人告诉它开。
                //
                // `kind` 已在 `Action::check_post_message` 里按封闭清单校验过，
                // 这里不再重复判断 —— 两处各写一份，改一处忘一处就会漏。
                let js = match data {
                    Some(d) => format!(
                        "(() => {{ window.postMessage({{type:{t}, data:{d}}}, '*'); return true; }})()",
                        t = serde_json::to_string(kind)?,
                        d = serde_json::to_string(d)?
                    ),
                    None => format!(
                        "(() => {{ window.postMessage({{type:{t}}}, '*'); return true; }})()",
                        t = serde_json::to_string(kind)?
                    ),
                };
                cdp.eval(&js).await?;
                // 给扩展一点时间注入脚本。这不是「等成功」——
                // solver 的效果要下一步 observe 才看得出来，
                // 所以这里只确保消息发出去了，不假装知道它生效了。
                tokio::time::sleep(Duration::from_millis(900)).await;
                Ok(format!("post {kind}"))
            }
            Action::TerminalCmd { cmd } => {
                self.open_app(cdp, "TERMINAL").await.ok();
                self.terminal(cdp, guard, cmd).await?;
                tokio::time::sleep(Duration::from_millis(800)).await;
                let text = cdp.body_text().await?;
                guard.note_output(&text);
                Ok(format!("cmd {cmd}"))
            }
            Action::UiClick {
                selector,
                text,
                count,
                verify,
                inside,
                optional,
            } => {
                // `count` 默认 1。上限 3 —— 再多就不是双击而是连点器，那是 G7 该管的。
                let times = count.unwrap_or(1).clamp(1, 3);

                // **`inside`：先按文字收窄到某个容器，再在它内部找目标。**
                //
                // 2026-12-11 实测的需求：市场里 7 张商品卡片的购物车按钮
                // 共用同一个选择器 `[data-component-name="LotCardCartButton"]`。
                // 直接 `querySelector` 永远返回第一个（PSU 的），
                // 而点错商品的代价是**真的花钱** —— 买回一件用不上的硬件，
                // 余额少了、主线还卡着。
                //
                // 做法：用 JS 找到「innerText 含这段文字的最小容器」，
                // 再在它内部 `querySelector`。找到后打一个唯一标记，
                // 让后面的命中测试与点击都指向它。
                //
                // 找不到容器或容器里没有目标 —— 都算失败，不猜。
                // 这一步的原则是：宁可报错，也不能点错东西。
                let sel: String = match (inside.as_deref(), selector.clone()) {
                    (None, Some(s)) => s,
                    (Some(marker), Some(s)) => {
                        let js = format!(
                            r#"(() => {{
  const want = {marker};
  // **结构化定位：先在 `LotCard` 容器里按文字筛，再取按钮。**
  //
  // 2026-12-11 三次踩坑的总结：
  //
  //  1. 只挑「子元素最少」的 div → 选到标题那一小段，里面没按钮
  //  2. 只挑「子元素最多」→ 选到整个市场，第一个按钮是 Access 卡的
  //  3. 「含文字 + 有按钮 + 子元素最少」→ 还是选到 Access 区的卡片
  //     （因为 Access 卡的文字里也含 "RM7-E1SCP"，而"Porter-lite r4"
  //      只出现在 Software 卡；但 Access 卡排在前面且子元素更少）
  //
  // 纯靠 innerText 猜容器不可靠。改成**先按组件名锁定卡片类型**：
  // 市场里每张卡都是一个 `LotCard`，它内部才有 `LotCardCartButton`。
  // 在 `LotCard` 里按 innerText 筛，粒度就对了 —— 不会有「整个市场」
  // 或「标题那段」这种错位。
  //
  // 找不到 `LotCard` 就退回旧的宽泛找法（别的界面可能没有这个组件）。
  const cards = [...document.querySelectorAll('[data-component-name="LotCard"]')];
  const pool = cards.length ? cards : [...document.querySelectorAll('div,section,article,li')];
  const hits = pool
    .filter(n => (n.innerText || '').includes(want))
    .filter(n => n.querySelector({sel}));
  if (!hits.length) {{
    // 诊断：把「含这段文字的卡片」列出来，看看到底选到了哪些
    const near = pool.filter(n => (n.innerText || '').includes(want))
      .map(n => (n.innerText || '').slice(0, 50));
    return JSON.stringify({{
      ok: false,
      why: '找不到既含该文字又有目标元素的容器',
      cards: cards.length,
      near: near.slice(0, 3)
    }});
  }}
  // 取子元素最少的 —— 那是「最贴近这张卡片」的那层
  hits.sort((a,b) => a.childElementCount - b.childElementCount);
  const box = hits[0];
  const target = box.querySelector({sel});
  if (!target) {{
    // **诊断信息要能直接指向下一步。**
    //
    // 只说「容器里没有目标元素」的话，改脚本的人不知道是
    // 「这个容器根本不是那张卡片」还是「卡片里按钮换名字了」。
    //
    // 2026-12-11 实测就卡在这里：`Porter-lite r4` 这张卡片里
    // 找不到 `LotCardCartButton` —— 而市场里明明有 7 个那个组件。
    // 真相是「含这段文字的最内层容器」选到了一个更小的 div
    // （只有标题那一段），它当然不含按钮。
    //
    // 所以把候选容器的规模、以及它内部有哪些 data-component-name 都吐出来。
    const kids = [...box.querySelectorAll('[data-component-name]')]
      .map(n => n.getAttribute('data-component-name')).slice(0, 8);
    return JSON.stringify({{
      ok: false,
      why: '容器里没有目标元素',
      boxSize: box.childElementCount,
      boxText: (box.innerText || '').slice(0, 60),
      kids
    }});
  }}
  const mark = '__cor3_inside_' + Date.now();
  target.setAttribute('data-cor3-inside', mark);
  return JSON.stringify({{ok:true, mark}});
}})()"#,
                            marker = serde_json::to_string(marker)?,
                            sel = serde_json::to_string(&s)?
                        );
                        let r = cdp.eval(&js).await?;
                        // **JS 返回的是 JSON 字符串，要再解析一层。**
                        //
                        // 2026-12-11 踩到：`JSON.stringify(...)` 的返回值是
                        // 一个字符串，`cdp.eval` 原样给你。直接 `r.get("ok")`
                        // 永远拿不到 —— 于是报错显示「为什么：未知」，
                        // 把「容器里没有目标元素」这条关键信息吞掉了。
                        //
                        // 这个坑和 `parse_step_output` 那边是同一类：
                        // JS 里为了方便读，习惯 `JSON.stringify` 返回；
                        // Rust 侧必须再 `from_str` 一次。
                        let r = match r.as_str() {
                            Some(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                            None => r.clone(),
                        };
                        if r.get("ok").and_then(Value::as_bool) != Some(true) {
                            let why = r.get("why").and_then(Value::as_str).unwrap_or("未知");
                            // 把诊断细节一起带出来 —— 改脚本的人需要知道
                            // 选到的是个什么容器、它里面有哪些组件。
                            let extra = if r.get("kids").is_some() {
                                format!(
                                    "\n选到的容器：子元素 {} 个，文本「{}」，内含组件：{}",
                                    r.get("boxSize").and_then(Value::as_u64).unwrap_or(0),
                                    r.get("boxText").and_then(Value::as_str).unwrap_or(""),
                                    r.get("kids")
                                        .and_then(Value::as_array)
                                        .map(|a| a
                                            .iter()
                                            .filter_map(Value::as_str)
                                            .collect::<Vec<_>>()
                                            .join(", "))
                                        .unwrap_or_default()
                                )
                            } else {
                                String::new()
                            };
                            return Err(anyhow!(
                                "在含「{marker}」的容器里找不到 {s}：{why}{extra}\n\
                                 这一步不能猜 —— 猜错就是点到别的商品、真的花钱。"
                            ));
                        }
                        let mark = r.get("mark").and_then(Value::as_str).unwrap_or("");
                        format!("[data-cor3-inside=\"{mark}\"]")
                    }
                    (Some(marker), None) => {
                        return Err(anyhow!(
                            "`inside` 要与 `selector` 一起用（inside=\"{marker}\" 但没给 selector）"
                        ));
                    }
                    (None, None) => String::new(),
                };

                if !sel.is_empty() {
                    // ## 为什么这一步要分三拍
                    //
                    // 2026-12-09 实测的根因：原来的做法是给元素自身
                    // `dispatchEvent` 派发合成事件。合成事件**绕过浏览器的命中测试**——
                    // 元素被别的窗口挡住时，事件照样"派发成功"，任务报 ok，
                    // 游戏里什么都没发生。
                    //
                    // 那次的现场：`Chris_Tong_Intel` 文件夹压在 Messenger 上，
                    // 脚本点搜索框报 12 步全成功，截图一看根本没点到。
                    // **假成功比失败更坏**：失败会告警，假成功只让人以为在干活。
                    //
                    // 现在的做法：
                    //   1. 先算中心点，并用 `elementFromPoint` 看清那个点上是谁；
                    //   2. 被挡住就**直接报错并点名拦截者**，不硬点；
                    //   3. 没被挡住才用 `Input.dispatchMouseEvent` 真实鼠标事件。
                    //
                    // 真实鼠标事件走命中测试，和用户手点一致。
                    // **`optional`：目标不存在时跳过，不算失败。**
                    //
                    // 2026-12-11 实测的需求：扩展的 simple-decrypt-solver
                    // 有个死锁 —— 它在游戏还处于「连接中」时就去点解密按钮
                    // （点不动），轮询 2 分钟超时后进入「等游戏从 DOM 消失」
                    // 的循环，永久卡在那里不再重试。
                    //
                    // 日志证据：
                    //   Decrypt progress: 0%
                    //   Simple Decrypt timed out after 2 minutes
                    //   Waiting for Simple Decrypt game to close...
                    //
                    // 所以编排层要补一次点击。但这一步不能无条件执行：
                    // 小游戏已经完成时按钮上写的是「完成」，找不到「解密」。
                    // 那时报错会让整条流程白跑，而状态完全正常。
                    //
                    // **只放宽「找不到目标」，不放宽「点了但界面没动」** ——
                    // 后者是真问题，必须报。
                    let hit = cdp.eval(&crate::cdp::element_hit_test_js(&sel)).await?;
                    let not_found = hit.get("found").and_then(Value::as_bool) != Some(true);
                    if not_found && *optional {
                        tracing::info!(sel, "optional 目标不存在，跳过（不算失败）");
                        let s = format!("ui_click {sel}：目标不存在，optional 已跳过");
                        guard.note_output(&s);
                        return Ok(s);
                    }
                    if not_found {
                        return Err(anyhow!(
                            "点击失败 {sel}：页面上找不到这个元素。\
                             用 {{\"do\":\"observe_page\",\"fields\":[\"ui_components\"]}} 拉真实清单再改脚本"
                        ));
                    }
                    if hit.get("visible").and_then(Value::as_bool) != Some(true) {
                        return Err(anyhow!("点击失败 {sel}：元素存在但尺寸为 0（不可见）"));
                    }
                    if hit.get("inViewport").and_then(Value::as_bool) != Some(true) {
                        return Err(anyhow!(
                            "点击失败 {sel}：元素中心点在视口之外，真实鼠标点不到"
                        ));
                    }
                    if hit.get("onTop").and_then(Value::as_bool) != Some(true) {
                        let blocker = hit
                            .get("blocker")
                            .and_then(Value::as_str)
                            .unwrap_or("未知元素");
                        return Err(anyhow!(
                            "点击失败 {sel}：被「{blocker}」挡住。\n\
                             合成事件能绕过去，但真实鼠标会点在挡住它的东西上 —— \
                             那样任务会报成功、游戏里却没反应。\n\
                             先把挡路的窗口关掉（app_close），或用 \
                             {{\"do\":\"observe_page\",\"fields\":[\"foreground\"]}} 看谁在最上面"
                        ));
                    }
                    let x = hit.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                    let y = hit.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                    cdp.click_xy_times(x, y, times).await?;

                    // **点完之后要回读确认，不能只看事件派出去了。**
                    //
                    // 2026-12-07 之前 `ui_click` 只派发合成事件就报成功。
                    // 12-09 换成真实鼠标之后才暴露：派发成功 ≠ 界面响应。
                    //
                    // 所以这里在 `verify` 给了期望状态时做一次轮询确认。
                    if let Some(need) = verify {
                        // **轮询等待，而不是死等一个固定时间。**
                        //
                        // 2026-12-09 实测：原来固定 sleep 400ms 后只看一次。
                        // seq2 上点 NETWORK_MAP 报了「400ms 后看不到 Application-NETWORK_MAP」，
                        // 但那个窗口其实后来是打开的 —— 只是渲染慢了一点。
                        //
                        // 死等一个时间点必然两头不是：短了误判失败，长了每步白等。
                        // 改成每 200ms 查一次、最多等 3 秒，一出现就立刻往下走。
                        //
                        // 两种写法：
                        //   `text:xxx` —— 页面正文里出现 xxx 就算成功
                        //   其他        —— 当成 CSS 选择器，元素存在且尺寸非 0 算成功
                        let (js, what) = if let Some(want) = need.strip_prefix("text:") {
                            (
                                format!(
                                    r#"(() => {{
                          const t = document.body ? document.body.innerText : '';
                          return {{ok: t.includes({})}};
                        }})()"#,
                                    serde_json::to_string(want)?
                                ),
                                format!("文本里出现「{want}」"),
                            )
                        } else {
                            (
                                format!(
                                    r#"(() => {{
                          const el = document.querySelector({need});
                          if (!el) return {{ok:false, reason:'元素不存在'}};
                          const r = el.getBoundingClientRect();
                          if (r.width < 1 || r.height < 1) return {{ok:false, reason:'元素尺寸为 0'}};
                          return {{ok:true}};
                        }})()"#,
                                    need = serde_json::to_string(need)?
                                ),
                                format!("看得到 {need}"),
                            )
                        };
                        // 每 200ms 查一次，最多等 3 秒。
                        let deadline = std::time::Instant::now() + Duration::from_secs(3);
                        loop {
                            let v = cdp.eval(&js).await?;
                            if v.get("ok").and_then(Value::as_bool) == Some(true) {
                                break;
                            }
                            let why = v
                                .get("reason")
                                .and_then(Value::as_str)
                                .unwrap_or("没有给出原因");
                            if std::time::Instant::now() >= deadline {
                                return Err(anyhow!(
                                    "点击 {sel} 之后没有生效：等 3 秒仍{what}（{why}）。\n\
                                     事件是派发出去了，但界面没动 —— 这种假成功比失败更危险，所以这里按失败处理。\n\
                                     先用 observe_shot 看一眼当前界面，确认点到了哪里。"
                                ));
                            }
                            tokio::time::sleep(Duration::from_millis(200)).await;
                        }
                    }
                    Ok(format!(
                        "click {sel} x{times} @{},{}",
                        x.round() as i64,
                        y.round() as i64
                    ))
                } else if let Some(t) = text {
                    // 双击也走同一个 JS：两次动作之间隔着 CDP 往返，
                    // 浏览器只会当成两次单击（文件夹被选中、界面不动）。
                    let r = cdp.eval(&click_by_text_count_js(t, times)).await?;
                    if r.get("ok").and_then(Value::as_bool) != Some(true) {
                        // **`optional`：按文字找不到时跳过，不算失败。**
                        //
                        // 2026-12-11 实测的需求：补点小游戏的「解密」按钮。
                        // 小游戏已经完成时按钮上写的是「完成」，
                        // 那时找不到「解密」是**正常状态**，不是故障。
                        //
                        // 报错会让整条流程白跑 —— 而 state 完全正常。
                        if *optional {
                            tracing::info!(text = t, "optional 目标文字不存在，跳过（不算失败）");
                            return Ok(format!("click text {t}：不存在，optional 已跳过"));
                        }
                        return Err(anyhow!("点击失败：{}", r));
                    }
                    Ok(format!("click text {t} x{times}"))
                } else {
                    Err(anyhow!("点击动作必须给 selector 或 text"))
                }
            }
            Action::UiType { selector, text } => {
                cdp.focus(selector).await?;
                // 逐字符输入，**每个字符之间给一点间隔**。
                //
                // 2026-12-10 实测：Loadout 页的程序搜索框是 React 受控输入。
                // 不带间隔地连发 `Input.dispatchKeyEvent`，受控组件的
                // value 回写跟不上，会把同一个字符重复注入 ——
                // 打进 `status` 出来是 `ttustatustustatustustatu`。
                //
                // 这类损坏比「没打进去」更难发现：输入框里有字、任务报成功，
                // 只有截图能看出来内容不对。
                //
                // 15ms 是实测能稳住的值：比浏览器一帧（16.7ms）略短，
                // 一批二十来个字符只多花三百毫秒。
                for ch in text.chars() {
                    guard.note_keys(1)?;
                    cdp.type_text(&ch.to_string()).await?;
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
                // **回读确认**：输入框里的内容必须和要打的一致。
                //
                // 只报「打了 N 个字符」是不够的 —— 上面那个重复注入的例子
                // 就是打了 8 个字符、实际框里是 24 个，任务照样 done。
                // 读回来不一致就报错，别让假成功往下走。
                let probe = format!(
                    r#"(() => {{
  const el = document.querySelector({sel});
  if (!el) return {{ok:false, reason:'not-found'}};
  const t = el.tagName ? el.tagName.toLowerCase() : '';

  // **取文本要按「最可能真的有内容」的顺序试，不能只看 value。**
  //
  // 2026-12-11 实测：Messenger 的对话输入框是一个
  // `role="textbox"` 的 div（contenteditable），它的 `value`
  // 永远是 undefined —— 内容在 textContent 里。
  //
  // 而反过来，某些受控 input 的 textContent 是空的、只有 value 有值。
  //
  // 所以这里把两个都取出来，交给 Rust 侧判「哪个像真正的输入」，
  // 而不是在 JS 里猜。判据是：非空、且不是纯占位符。
  const vals = [];
  if (t === 'input' || t === 'textarea') {{
    vals.push(el.value);
  }} else {{
    vals.push(el.value);
    vals.push(el.innerText);
    vals.push(el.textContent);
    const inner = el.querySelector('input, textarea');
    if (inner) vals.push(inner.value);
  }}
  // placeholder 要单独排除：某些组件会把提示文字放进 textContent
  const ph = el.getAttribute('placeholder') || '';
  const cleaned = vals
    .filter(v => typeof v === 'string' && v.length > 0)
    .map(v => v.trim())
    .filter(v => v.length > 0 && v !== ph.trim());

  return {{ok:true, candidates: cleaned}};
}})()"#,
                    sel = serde_json::to_string(selector)?
                );
                if let Ok(v) = cdp.eval(&probe).await {
                    if v.get("ok").and_then(Value::as_bool) == Some(true) {
                        let want = text.as_str();
                        // **多个候选值里只要有一个包含目标串就算成功。**
                        //
                        // 2026-12-11 实测：Messenger 的输入框是
                        // `role="textbox"` 的 div，它的 `value` 是 undefined、
                        // 内容在 textContent 里。而某些受控 input 反过来。
                        //
                        // 所以在 JS 里把两个都收集成候选数组，这里逐个判。
                        // 只要有一个包含目标串 —— 就说明输入真的进去了。
                        //
                        // **仍然只做「包含」判断而不是严格相等**：
                        // 输入框可能自带前缀（实测那是个终端式输入，
                        // 内容会变成 `CORIE 顾问: $test`）。
                        // 而**重复注入**（`ttustatustustatu`）一定不包含
                        // 完整的目标串，会被抓住。
                        let candidates: Vec<String> = v
                            .get("candidates")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();

                        let hit = candidates.iter().any(|c| c.contains(want));
                        if !hit {
                            return Err(anyhow!(
                                "往 {selector} 输入的内容和预期不一致：\n\
                                 想输入：{want}\n\
                                 实际读到：{}\n\
                                 这种不一致通常是受控输入组件跟不上按键节奏造成的，\
                                 会重复注入同一个字符。任务不能报成功。",
                                if candidates.is_empty() {
                                    "（空）".to_string()
                                } else {
                                    candidates.join(" | ")
                                }
                            ));
                        }
                    }
                }
                Ok(format!(
                    "type {} chars into {selector}",
                    text.chars().count()
                ))
            }
            Action::UiScrollTo { selector, inside } => {
                // 把目标滚进视口。
                //
                // 2026-12-11 实测的需求：市场列表第 6 张卡片（Porter-lite）
                // 在屏幕外，`ui_click` 正确报「元素中心点在视口之外」。
                // 那个报错是对的 —— 不能假装点到了。正确做法是先滚进来。
                //
                // 和 `ui_click` 用同一套 `inside` 定位：先按文字收窄容器，
                // 再在容器里找目标。找不到就报错，不猜。
                let sel: String = match (inside.as_deref(), selector.clone()) {
                    (None, Some(s)) => s,
                    (Some(marker), Some(s)) => {
                        let js = format!(
                            r#"(() => {{
  const want = {marker};
  const cards = [...document.querySelectorAll('[data-component-name="LotCard"]')];
  const pool = cards.length ? cards : [...document.querySelectorAll('div,section,article,li')];
  // **注意：不能要求「容器里能找到目标」当它俩是同一个元素时。**
  //
  // 2026-12-11 实测：`ui_scroll_to` 想滚的是 `LotCard` 卡片本身，
  // 而 `inside` 的文字筛选也作用在 `LotCard` 上 —— 于是
  // `box.querySelector(sel)` 在找一个「在自己内部的自己」，永远失败。
  //
  // 判据改成：容器自己是目标 **或** 容器内部有目标。
  const hits = pool.filter(n => (n.innerText || '').includes(want));
  const withTarget = hits.filter(n => n.matches({sel}) || n.querySelector({sel}));
  const pick = (withTarget.length ? withTarget : hits)
    .sort((a,b) => a.childElementCount - b.childElementCount)[0];
  if (!pick) return JSON.stringify({{ok:false, why:'找不到含该文字的容器'}});
  // 要滚的是目标本身；如果容器就是目标就用它
  const el = pick.matches({sel}) ? pick : pick.querySelector({sel});
  if (!el) return JSON.stringify({{ok:false, why:'容器里没有目标元素'}});
  // **先清掉上次留下的标记。**
  //
  // 2026-12-11：`data-cor3-scroll` 是打在 DOM 上的属性，而卡片不会每次重建。
  // 如果不清，第二次滚动时 `document.querySelector('[data-cor3-scroll="1"]')`
  // 命中的是**上一次那个元素** —— 于是滚了错的东西，而回读也验的是错的元素，
  // 两边一致地错，看起来还「成功」了。
  //
  // 这类「标记残留」比直接报错难查得多，所以标记只在用时存在。
  for (const old of document.querySelectorAll('[data-cor3-scroll]')) {{
    old.removeAttribute('data-cor3-scroll');
  }}
  el.setAttribute('data-cor3-scroll', '1');
  return JSON.stringify({{ok:true}});
}})()"#,
                            marker = serde_json::to_string(marker)?,
                            sel = serde_json::to_string(&s)?
                        );
                        let r = cdp.eval(&js).await?;
                        let r = match r.as_str() {
                            Some(t) => serde_json::from_str::<Value>(t).unwrap_or(Value::Null),
                            None => r.clone(),
                        };
                        if r.get("ok").and_then(Value::as_bool) != Some(true) {
                            let why = r.get("why").and_then(Value::as_str).unwrap_or("未知");
                            return Err(anyhow!(
                                "滚动前定位失败：在含「{marker}」的容器里找不到 {s}：{why}"
                            ));
                        }
                        "[data-cor3-scroll=\"1\"]".to_string()
                    }
                    (Some(marker), None) => {
                        return Err(anyhow!(
                            "`inside` 要与 `selector` 一起用（inside=\"{marker}\" 但没给 selector）"
                        ));
                    }
                    (None, None) => String::new(),
                };
                if sel.is_empty() {
                    return Err(anyhow!("ui_scroll_to 必须给 selector"));
                }

                // 滚到视口中央。
                //
                // `block:'center'` 而不是默认的 `'start'`：列表底部有页脚、
                // 顶部有导航，贴边滚进来时目标可能仍被遮住。
                let js = format!(
                    r#"(() => {{
  const el = document.querySelector({sel});
  if (!el) return JSON.stringify({{ok:false, why:'元素不见了'}});
  el.scrollIntoView({{block:'center', inline:'nearest'}});
  const r = el.getBoundingClientRect();
  const inView = r.top >= 0 && r.left >= 0 && r.bottom <= innerHeight && r.right <= innerWidth;
  return JSON.stringify({{ok:true, inView, rect:[Math.round(r.left),Math.round(r.top),Math.round(r.width),Math.round(r.height)]}});
}})()"#,
                    sel = serde_json::to_string(&sel)?
                );
                let v = cdp.eval(&js).await?;
                let v = match v.as_str() {
                    Some(t) => serde_json::from_str::<Value>(t).unwrap_or(Value::Null),
                    None => v.clone(),
                };
                if v.get("ok").and_then(Value::as_bool) != Some(true) {
                    let why = v.get("why").and_then(Value::as_str).unwrap_or("未知");
                    return Err(anyhow!("滚动失败：{why}"));
                }
                // **回读确认真的进了视口。**
                //
                // 只报「调了 scrollIntoView」不够 —— 元素可能不在任何
                // 可滚容器里，滚动无声无息地没生效，而后面的点击照样失败。
                //
                // 给一点时间让平滑滚动跑完（有些界面开了 scroll-behavior）。
                tokio::time::sleep(Duration::from_millis(600)).await;
                let recheck = cdp.eval(&format!(
                    r#"(() => {{
  const el = document.querySelector({sel});
  if (!el) return JSON.stringify({{ok:false, why:'元素不见了'}});
  const r = el.getBoundingClientRect();
  const inView = r.top >= 0 && r.left >= 0 && r.bottom <= innerHeight && r.right <= innerWidth;
  return JSON.stringify({{ok:true, inView, rect:[Math.round(r.left),Math.round(r.top),Math.round(r.width),Math.round(r.height)]}});
}})()"#,
                    sel = serde_json::to_string(&sel)?
                ))
                .await?;
                let p = match recheck.as_str() {
                    Some(t) => serde_json::from_str::<Value>(t).unwrap_or(Value::Null),
                    None => recheck.clone(),
                };
                if p.get("inView").and_then(Value::as_bool) != Some(true) {
                    let rect = p.get("rect").cloned().unwrap_or(Value::Null);
                    return Err(anyhow!(
                        "滚了 600ms 后目标仍在视口外（rect={rect}）。\n\
                         它可能不在任何可滚容器里，或者被固定定位的元素挡住了。"
                    ));
                }
                Ok(format!("scroll {sel} 进视口"))
            }
            Action::UiPressKey { key } => {
                // 走 CDP 的真实按键事件，不用 DOM 合成——2026-12-07 实测：
                // 游戏内界面（尤其浏览器地址栏）只认真实键盘，DOM 派发的
                // KeyboardEvent 会被它自己的状态机忽略。
                match key.as_str() {
                    "Enter" => cdp.press_enter().await?,
                    "Tab" => cdp.press_tab().await?,
                    "Escape" => cdp.press_escape().await?,
                    "Space" => cdp.press_space().await?,
                    // 清空输入框要它。2026-12-07 之前白名单里没有这个键，
                    // 脚本清不掉地址栏已有内容，只会越堆越长。
                    "Backspace" => cdp.press_backspace().await?,
                    // 单字母键：游戏界面自己提示过的键位（比如星图节点下方的 `[E] 连接`）。
                    // 白名单在 `Action::PRESS_KEYS` 里，这里只负责派发。
                    k if k.len() == 1 => {
                        let ch = k.chars().next().expect("len==1 必有字符");
                        cdp.press_letter(ch).await?
                    }
                    other => return Err(anyhow!("不认识的按键 {other}")),
                }
                Ok(format!("press {key}"))
            }
            Action::ExtTrigger { kind } => {
                // 只走扩展已经写好的工作流，不在页面里即兴拼逻辑。
                match kind.as_str() {
                    // 只读：连扩展后台读状态，不写 storage、不建 alarm、不触发工作流。
                    //
                    // 输出必须是**可直接当证据用**的形态：六个号各一条，
                    // 一眼能看出「这个号到底有没有定时器」。
                    // 所以给数量、给名字、给开关清单，而不是一句 "ok"。
                    "ext_state" => {
                        let ws = self.bb.extension_target(env_id).await?;
                        let mut sw = Cdp::connect(&ws).await?;
                        let js = r#"(async () => {
  const want = [
    'autoChoose', 'autoChooseMerc', 'autoChooseUsolFirst',
    'noWaitAutoChoose', 'autoFinishAllJobsEnabled',
    'automationQueueStatus', 'COR3_DAILY_HACK_DISABLE_TOGGLE', 'COR3_FETCH_DAILY_OPS'
  ];
  const got = await chrome.storage.sync.get(want);
  const on = want.filter(k => got[k] === true);
  const off = want.filter(k => got[k] === false);
  const missing = want.filter(k => !(k in got));

  let alarms = -1;
  let names = [];
  if (chrome.alarms && chrome.alarms.getAll) {
    const list = await chrome.alarms.getAll();
    alarms = list.length;
    names = list.map(a => a.name).slice(0, 10);
  }

  // autoRefresh 只查不写：它是唯一可能触发整页重载、进而丢登录态的开关。
  const risky = await chrome.storage.sync.get(['autoRefresh', 'autoIceWallEnabled']);
  const warnings = [];
  if (risky.autoRefresh && Object.values(risky.autoRefresh).some(Boolean)) warnings.push('autoRefresh=true');
  if (risky.autoIceWallEnabled) warnings.push('autoIceWallEnabled=true');

  // **会话令牌指纹：只给形状，不给值。**
  //
  // 2026-12-13 加。seq2/seq4 的客户端半死（WS 连着但请求不被受理、
  // 连界面点击都不响应），剩下的可能是「令牌过期但连接还在」。
  //
  // 诊断只需要知道「有没有 / 多长 / 前 8 位是否一致」，
  // 不需要看全文 —— 那是能拿去冒充账号的凭据。
  const shape = (t) => {
    if (t === null || t === undefined) return { present: false };
    const s = String(t);
    return {
      present: true,
      len: s.length,
      head: s.slice(0, 8),
      jwtLike: /^[\w-]+\.[\w-]+\.[\w-]+$/.test(s)
    };
  };
  const syncTok = await chrome.storage.sync.get(['bearerToken']);
  const localTok = await chrome.storage.local.get(['bearerToken']);
  const token = {
    sync: shape(syncTok && syncTok.bearerToken),
    local: shape(localTok && localTok.bearerToken)
  };

  return JSON.stringify({ on, off, missing, alarms, names, warnings, token });
})()"#;
                        let v = sw.eval(js).await?;
                        // `eval` 返回的是 `Value`。JS 侧 `return JSON.stringify(...)`，
                        // 所以这里拿到的是 `Value::String`。
                        // 直接 `format!("ext_state {v}")` 会把字符串**连引号一起**打进去
                        // （得到 `ext_state "{...}"`），下游 `serde_json::from_str` 就失败，
                        // 表现是「任务 done 但 result 里什么都没有」。
                        // 必须先取 `as_str()`。
                        let body = v.as_str().unwrap_or("{}");
                        Ok(format!("ext_state {body}"))
                    }
                    "auto_jobs" => {
                        // 连扩展的后台，创建一次 alarm，让扩展自己跑完整的接单→解任务流程。
                        // 同时强制关掉 ICE Wall 求解器：它卡住时会 reload 页面，会丢授权。
                        let ws = self.bb.extension_target(env_id).await?;
                        let mut sw = Cdp::connect(&ws).await?;
                        let js = r#"(async () => {
  await chrome.storage.sync.set({ autoFinishAllJobsEnabled: true, autoIceWallEnabled: false });
  const before = await chrome.alarms.getAll();
  await chrome.alarms.create("autoFinishAllJobs", { delayInMinutes: 0.05 });
  const after = await chrome.alarms.getAll();
  // 把扩展内部状态一起带出来，否则"触发了但没干活"根本查不出来
  const loc = await chrome.storage.local.get([
    "autoJobsRunning", "autoJobsQueue", "autoJobsTracker", "initialFetchDoneAt",
    "autoJobsCompletedResults", "autoJobsLockedJobs"
  ]);
  const byStatus = {};
  for (const j of (loc.autoJobsTracker || [])) {
    const k = j.status || "unknown";
    byStatus[k] = (byStatus[k] || 0) + 1;
  }
  const queuedNames = (loc.autoJobsQueue || []).slice(0, 6).map(j => j.name || j.jobId || "?");
  return JSON.stringify({
    hadAlarm: before.some(a => a.name === "autoFinishAllJobs"),
    running: !!loc.autoJobsRunning,
    queued: (loc.autoJobsQueue || []).length,
    queuedNames,
    byStatus,
    locked: (loc.autoJobsLockedJobs || []).length,
    initialFetch: !!loc.initialFetchDoneAt
  });
})()"#;
                        let v = sw.eval(js).await?;
                        // 同 `ext_state`：`eval` 给的是 `Value::String`，
                        // 直接 Display 会带引号，下游解析会失败。先取 as_str。
                        let body = v.as_str().unwrap_or("{}");
                        Ok(format!("auto_jobs {body}"))
                    }
                    "valuable_seller" => {
                        let js = r#"(() => {
  window.postMessage({ type: "COR3_VALUABLE_START_SELLER", selectedServers: [], selectedDownloads: [] }, "*");
  return true;
})()"#;
                        cdp.eval(js).await?;
                        Ok("valuable_seller 已触发".into())
                    }
                    "collect_all" => {
                        let js = r#"(() => {
  if (typeof window.__cor3CollectAll !== "function") return false;
  window.__cor3CollectAll();
  return true;
})()"#;
                        let ok = cdp.eval(js).await?;
                        if ok.as_bool() != Some(true) {
                            return Err(anyhow!("页面上没有 __cor3CollectAll，扩展可能没加载"));
                        }
                        Ok("collect_all 已触发".into())
                    }
                    "refresh_markets" => {
                        let js = r#"(() => {
  if (typeof window.__cor3RefreshAllMarketsSequential !== "function") return false;
  window.__cor3RefreshAllMarketsSequential();
  return true;
})()"#;
                        let ok = cdp.eval(js).await?;
                        if ok.as_bool() != Some(true) {
                            return Err(anyhow!(
                                "页面上没有 __cor3RefreshAllMarketsSequential，扩展可能没加载"
                            ));
                        }
                        Ok("refresh_markets 已触发".into())
                    }
                    "keep_alive" => {
                        let js = r#"(() => {
  if (typeof window.__cor3KeepAlive !== "function") return false;
  window.__cor3KeepAlive();
  return true;
})()"#;
                        let ok = cdp.eval(js).await?;
                        if ok.as_bool() != Some(true) {
                            return Err(anyhow!("页面上没有 __cor3KeepAlive，扩展可能没加载"));
                        }
                        Ok("keep_alive 已触发".into())
                    }
                    other => Err(anyhow!("未知的扩展工作流：{other}")),
                }
            }
            Action::HelperCall {
                func,
                args,
                wait_for,
                wait_ms,
                allow_error,
            } => {
                // 少传参数不会报错：拼出来的 WS 消息只是缺一段，服务端收到畸形帧静默丢弃，
                // 页面函数照样返回 true。所以在这里再挡一次——总管直接下发的任务
                // 不经过脚本解析，这条是它唯一的防线。
                Action::check_helper_args(func, args).map_err(|e| anyhow!("{e}"))?;
                let list = match args {
                    Value::Null => "[]".to_string(),
                    Value::Array(a) => serde_json::to_string(a)?,
                    other => format!("[{}]", serde_json::to_string(other)?),
                };
                // **先确认这个函数真的在页面上，再调用。**
                //
                // 2026-12-08 实测的教训：`window[fn]` 不存在时抛 `TypeError`，
                // 这个失败被记成 `unknown`，**连几次就把账号推进 `blocked`**。
                // 本轮 seq2 就因为三条不同类型的 not-found（open_app 认不出英文名、
                // ui_click 按 text 点侧栏、nth-of-type 选择器不存在）被推了三次。
                //
                // 而脚本里写错一个函数名（或者用了扩展没提供的函数）是**必然会发生**的事：
                // 页面上一共 91 个 `__cor3*` 函数，脚本只用了 11 个，
                // 剩下 80 个闲置 —— 写脚本时凭记忆填名字，填错的概率极高。
                //
                // 提前判一次，报出来的是「页面上没有这个函数（可用清单见 observe_page functions）」，
                // 而不是一个含糊的 `TypeError` 加一次 `unknown` 计数。
                //
                // 探测表达式由 `cdp::helper_exists_js` 生成并单测过 ——
                // 那里的测试是真行为测试（给函数名、断言生成的表达式），
                // 不是「在源码里找字符串」，那样写死的期望值在源码里也出现、断言会自证。
                let exists_js = crate::cdp::helper_exists_js(func);
                if cdp.eval(&exists_js).await?.as_bool() != Some(true) {
                    return Err(anyhow!(
                        "页面上没有函数 {func}。\n\
                         这不是「调用失败」，是这个名字根本不存在 —— \
                         用 {{\"do\":\"observe_page\",\"fields\":[\"functions\"]}} 拉真实清单再改脚本。\n\
                         注意：这里报错不会计入 unknown，但脚本里写错名字在真号上重试几次就会推进 blocked。"
                    ));
                }
                let js = format!(
                    "Promise.resolve(window[{f}](...{list}))",
                    f = serde_json::to_string(func)?
                );

                // ## 等回执（`waitFor`）
                //
                // 扩展里那批 `__cor3AutoJob*` 是「发一条 WS 帧就返回」，
                // 返回值恒为 undefined；结果由 content-early.js 收到 WS 消息后
                // `window.postMessage({type: ...})` 发出来。
                //
                // 不等回执的话，「调用了」会被当成「成功了」——
                // 主线 Step3 连接服务器就这么假成功过：调用返回 undefined、
                // 任务记 done、访问权限其实还是「否」。
                //
                // 做法：**先装监听器，再调用**。顺序反了会漏掉立即回执。
                if let Some(kind) = wait_for.as_deref() {
                    // **`waitFor` 支持多个类型，用 `|` 分隔，任一命中就算到手。**
                    //
                    // 2026-12-11 实测的需求：`mainline-hack` 只等
                    // `COR3_AUTOJOB_SAI_HACK_START`，而截图证明小游戏真的起来了
                    // （「简单解密 / 连接中」窗口），回执却没等到 —— 因为
                    // 游戏有时走 `COR3_AUTOJOB_MINIGAME_START` 那条分支。
                    //
                    // 扩展自己的参考实现就是这么判的（content-early.js 3394-3434）：
                    //
                    //   if (type === "COR3_AUTOJOB_SAI_HACK_START") { ... }
                    //   if (type === "COR3_AUTOJOB_MINIGAME_START")  { ... }
                    //   if (type === "COR3_AUTOJOB_MINIGAME_LOCKED") { ... }
                    //
                    // 三条都是「hack.start 已经生效」的合法回执，只认第一条
                    // 就会在第二条路径上白等 35 秒然后报失败 —— 而游戏里
                    // 小游戏正在正常运行。
                    //
                    // 判据：任一类型命中即返回，返回体里带 `type` 字段，
                    // 脚本下一步据此分辨是哪条分支。
                    let kinds: Vec<&str> = kind
                        .split('|')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    if kinds.is_empty() {
                        return Err(anyhow!("`waitFor` 是空的"));
                    }

                    // 监听器把回执写进 **`window.__cor3FleetWait.got`**，
                    // 不能写进局部变量 `rec`。
                    //
                    // 这是 2026-12-10 用 CDP 直连诊断时抓到的真 bug：
                    // 原来写的是
                    //   const rec = { type, got: null };
                    //   window.__cor3FleetWait = { type, h };   // ← 只存了 listener
                    // 于是轮询读 `window.__cor3FleetWait.got` 永远是 undefined，
                    // 而监听器确实收到了消息、只是写在了别人看不到的 `rec` 上。
                    //
                    // 同一轮诊断证明扩展侧完全正常：手工调 get.map，
                    // 8 秒内收到 ["COR3_WS_LOG","COR3_WS_NETWORK_MAP","COR3_WS_MAP_DATA"]，
                    // ServerTypeMap 也有 6 个服务器。
                    // 所以「等不到回执」不是扩展不响应，是这里存错了地方。
                    let arm = format!(
                        r#"(() => {{
  if (window.__cor3FleetWait) {{
    try {{ window.removeEventListener('message', window.__cor3FleetWait.h); }} catch (e) {{}}
    window.__cor3FleetWait = null;
  }}
  const kinds = {t};
  const box = {{ kinds, got: null }};
  const h = (evt) => {{
    if (!evt || !evt.data) return;
    if (kinds.indexOf(evt.data.type) === -1) return;
    box.got = evt.data;
  }};
  window.addEventListener('message', h);
  window.__cor3FleetWait = box;
  window.__cor3FleetWait.h = h;
  return true;
}})()"#,
                        t = serde_json::to_string(&kinds)?
                    );
                    cdp.eval(&arm).await?;
                }

                let v = cdp.eval(&js).await?;

                if let Some(kind) = wait_for.as_deref() {
                    let ms = wait_ms.unwrap_or(10_000);
                    // 这个表达式没有任何插值，直接给字面量即可。
                    // 原来写成 `format!(...)` 是为了让 `{{ }}` 转义成 `{ }`，
                    // 但没有占位符时那是多余的 —— clippy 会拦。
                    let poll = r#"(() => {
  const rec = window.__cor3FleetWait;
  if (!rec) return JSON.stringify({state:'no-listener'});
  if (rec.got) {
    try { window.removeEventListener('message', rec.h); } catch (e) {}
    window.__cor3FleetWait = null;
    return JSON.stringify({state:'got', msg: rec.got});
  }
  return JSON.stringify({state:'waiting'});
})()"#;
                    let deadline = std::time::Instant::now() + Duration::from_millis(ms);
                    let got = loop {
                        let raw = cdp.eval(poll).await?.as_str().unwrap_or("{}").to_string();
                        let rec: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
                        match rec.get("state").and_then(Value::as_str) {
                            Some("got") => {
                                break Some(rec.get("msg").cloned().unwrap_or(Value::Null))
                            }
                            Some("no-listener") => {
                                return Err(anyhow!(
                                    "等 {kind} 回执时监听器不见了 —— 页面可能刷新过。\
                                     这条不能当成功，否则又是假成功。"
                                ));
                            }
                            _ => {}
                        }
                        if std::time::Instant::now() >= deadline {
                            break None;
                        }
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    };
                    match got {
                        Some(msg) => {
                            // 回执里带 error 就是失败。扩展自己的代码也是这么判的
                            // （见 content-early.js 对 set.endpoint 的处理）。
                            //
                            // ## 两类例外，都不算失败
                            //
                            // 1. `allowError: true` —— 调用方显式标了「这条的失败可接受」。
                            //    只给**幂等操作**用（卸载没装的东西、清理本来就没有的东西）。
                            //
                            // 2. `IDEMPOTENT_ERRORS` 里那几个错误码 —— 「目标状态已经达成」。
                            //    这是 2026-12-11 实测补的：
                            //
                            //    `__cor3AutoJobHackStart` 对一个**已经有访问权**的服务器
                            //    会回 `sai-hack-already-granted`。那不是「hack 失败」，
                            //    是「不用再 hack 了」—— 目标恰恰达成了。
                            //
                            //    当时脚本把这条当错误报出去，于是：
                            //    修好了解密、真的拿到了 access，任务却记 failed。
                            //    而总管看到 failed 会再派一次，每次都被同一个错误拦下。
                            //
                            //    这类误判最坏的地方在于：它让人去修**已经好了**的东西。
                            //
                            // 判据写死成常量而不是正则匹配任意文本 ——
                            // 「错误信息里含 already」这种判法会把
                            // 「already-failed」也放过去。
                            if let Some(err) = msg.get("error").filter(|e| !e.is_null()) {
                                let desc = err
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .map(str::to_string)
                                    .unwrap_or_else(|| err.to_string());

                                let idempotent = IDEMPOTENT_ERRORS.contains(&desc.as_str());
                                if !idempotent && *allow_error != Some(true) {
                                    return Err(anyhow!(
                                        "{func} 调用后收到 {kind} 回执，但里面是错误：{desc}"
                                    ));
                                }
                                // 放行：记一条 info 让它在日志里可见，
                                // 回执本身原样返回（error 字段还在，脚本下一步能看到）。
                                tracing::info!(
                                    func,
                                    kind,
                                    err = %desc,
                                    why = if idempotent {
                                        "目标状态已经达成，这条错误等价于成功"
                                    } else {
                                        "这条标了 allowError"
                                    },
                                    "回执带 error，但不算失败，继续往下走"
                                );
                            }
                            let s = serde_json::to_string(&msg)?;
                            guard.note_output(&s);
                            return Ok(s);
                        }
                        None => {
                            return Err(anyhow!(
                                "调用了 {func}，但 {ms} 毫秒内没等到 {kind} 回执。\n\
                                 这通常有三种原因：游戏没连上（WS 断了）、\
                                 这个动作本来就不发这条回执、或者界面还在加载。\n\
                                 不管哪种，都不能当成功 —— 不然又是「调用成功、实际没做」。"
                            ));
                        }
                    }
                }

                let s = serde_json::to_string(&v)?;
                guard.note_output(&s);
                Ok(s)
            }
            Action::Playbook { name, args } => {
                // 按名字在目录里找文件，不拼路径：名字带 `../` 也出不了脚本目录
                let path = crate::playbooks::resolve(&self.playbook_dir, name)
                    .with_context(|| format!("脚本目录里没有 {name}.json"))?;
                let raw = std::fs::read_to_string(&path)
                    .with_context(|| format!("找不到脚本 {}", path.display()))?;
                // 和 --check 同一套规则：动作红线、空脚本、脚本套脚本，在执行第一步之前就拒
                let book = cor3_common::parse_playbook(&raw, &cor3_common::GuardPolicy::default())
                    .map_err(|e| anyhow!("脚本 {name} 不合规：{e}"))?;
                let steps = book.steps;
                // **调用方给的 args 覆盖脚本的 defaults。**
                //
                // 2026-12-10 实测：总管派任务时往往只写
                // `{"do":"playbook","name":"mainline-hack"}` 不带 args，
                // 于是 `${serverId}` 全取不到、12 步全跳过 —— 任务报 done 而一步没跑。
                // 面板上显示成「连续 3 次在跳：12 步全跳过」。
                //
                // 主线服务器 id 是固定的（RM7-E1L2CT 永远是那一串 UUID），
                // 没有「每次都得现给」的理由。脚本里写死默认值，
                // 调用方要给就给、不给就用默认。
                let args = {
                    let mut merged = serde_json::Map::new();
                    for (k, v) in &book.defaults {
                        merged.insert(k.clone(), v.clone());
                    }
                    // 调用方给的覆盖默认值
                    match args {
                        Value::Object(m) => {
                            for (k, v) in m {
                                merged.insert(k.clone(), v.clone());
                            }
                        }
                        Value::Null => {}
                        _ => {}
                    }
                    Value::Object(merged)
                };

                // 先占一个位置，边跑边填：中途出错时这条统计也不丢，
                // 回执里能看出卡在哪个脚本、已经跑了几步。
                let slot = books.len();
                books.push(PlaybookStat {
                    name: name.clone(),
                    ran: 0,
                    skipped: 0,
                    // 先存快照再跑：中途失败时这份快照也得留下，
                    // 否则「跑了一半失败」的任务同样查不出参数对不对。
                    args: cor3_common::args_snapshot(&args),
                });
                for (i, step) in steps.iter().enumerate() {
                    // **`lookup` 存进 observed 的变量也要能填进 `${...}`。**
                    //
                    // 2026-12-11 实测的需求：主线下载文件的流程是
                    // 「先 get.files 拿清单 → lookup 按文件名查出 fileId →
                    //   file.download(serverId, fileId)」。
                    //
                    // 而 `fill_args` 只查 `args`（脚本 defaults + 调用方参数），
                    // 不查 `observed`。于是 lookup 存下的 fileId 填不进去，
                    // 那一步会因为「参数不全」被**静默跳过** —— 跳过不报错，
                    // 任务照样报 done。那是这个项目反复踩的假成功。
                    //
                    // 所以每步之前把 `observed` 里的**标量**合并进 args：
                    // 只合并字符串/数字/布尔，不合并对象和数组 ——
                    // 后者塞进 args 会让 `args_snapshot` 撑大，
                    // 而且脚本里真要引用整份回执的情况没有。
                    //
                    // 优先级：脚本参数 > observed。
                    // 参数是调用方明确要的，observed 是推导出来的中间值。
                    let mut fill: serde_json::Map<String, Value> = serde_json::Map::new();
                    for (k, v) in observed.iter() {
                        if matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
                            fill.insert(k.clone(), v.clone());
                        }
                    }
                    if let Value::Object(m) = &args {
                        for (k, v) in m {
                            fill.insert(k.clone(), v.clone());
                        }
                    }
                    // 参数没给全的步骤直接跳过，脚本里不用写条件分支
                    let Some(step) = cor3_common::fill_args(step, &Value::Object(fill))
                        .with_context(|| format!("脚本 {name} 第 {i} 步的参数填不进去"))?
                    else {
                        books[slot].skipped += 1;
                        continue;
                    };
                    guard.check(&step, false)?;
                    let boxed = Box::pin(self.execute(
                        &step, env_id, cdp, guard, dir, evidence, status, books, observed,
                    ));
                    // **报错必须带上真正的原因，不能只留「第 N 步失败」。**
                    //
                    // 2026-12-09 实测的坑：这里原来用 `with_context`，
                    // 它会拼成「脚本 X 第 8 步失败: 点击失败 ... not-found」——
                    // 但 `anyhow::Context` 的 Display 只显示最外层，
                    // 而服务器把它存进 `result.error` 时只取 `e.to_string()`，
                    // 于是**真正的原因被吞掉了**，只剩「第 8 步失败」。
                    //
                    // 后果：执行 agent 的 `classify_failure` 拿不到「not-found」，
                    // 判成 Unknown，于是不敢自动解封 —— 账号就那样卡在 blocked。
                    // 一条任务卡一整天，根因居然是错误信息被截断了。
                    //
                    // 用 `format!("{e:#}")` 把整条上下文链带上（anyhow 的 `#` 修饰符），
                    // 既保留「第几步」，也保留底层原因。
                    let note = boxed.await.map_err(|e| step_error(name, i, &e))?;
                    // 只读步骤的读数要落到 result 里，不能只活在 evidence 的文本里。
                    //
                    // 这和外面 `for (idx, action)` 那段是同一个道理：
                    // observe_* 的价值就是「读到的东西能被外部拿到」。
                    // 脚本里的 observe 如果只在 evidence 留一行字，
                    // 「跑一个只读诊断脚本」这件事就等于白跑 —— 数据出不来。
                    //
                    // 2026-12-10 补 `helper_call`：扩展那批 `__cor3AutoJob*`
                    // 是 WebSocket 协议，加上 `waitFor` 之后回执是一整个 JSON 对象
                    // （比如登录状态里的 `activeAccesses`、get.map 里的 `servers`）。
                    // 这些**就是主线的判断依据**，不收进 result 等于什么都没拿回。
                    //
                    // 判据用「输出是不是 JSON 对象」而不是「动作是不是只读」：
                    // helper_call 里也有写操作（如 EquipSoftware），
                    // 它们的回执同样是判断成功与否的依据，一样需要能被外部看到。
                    //
                    // 规则抽在 `collect_reading` 里，和顶层循环共用一份 ——
                    // 2026-12-10 踩过：只在脚本里改、忘了顶层那处，
                    // 于是「直接用 actions 数组下发的任务」拿不到回执，
                    // 而「跑脚本」能拿到，同一个能力两种行为。
                    collect_reading(&step, &note, observed);
                    books[slot].ran += 1;
                }
                let (ran, skipped) = (books[slot].ran, books[slot].skipped);
                if ran == 0 {
                    return Err(anyhow!(
                        "脚本 {name} 一步都没跑：{skipped} 步全因缺参数被跳过"
                    ));
                }
                Ok(format!(
                    "playbook {name}（执行 {ran} 步，跳过 {skipped} 步）"
                ))
            }
            Action::Wait { ms } => {
                let ms = (*ms).min(60_000);
                tokio::time::sleep(Duration::from_millis(ms)).await;
                Ok(format!("wait {ms}ms"))
            }
            Action::Lookup {
                field,
                path,
                where_key,
                equals,
                take,
                save_as,
            } => {
                // **在回执里按值查找，把结果存进 result。**
                //
                // 2026-12-11 实测的需求：主线要在 RM7-E1L2CT 上下载三个文件，
                // 文件名固定、fileId 随机。而 `file.download` 要的是 fileId。
                //
                // `fill_args` 只认脚本参数，不能从回执里取值 ——
                // 于是 `${fileId}` 填不进去、整步被跳过，而**跳过不报错**，
                // 任务照样报 done。又一个假成功。
                //
                // 这个动作补上那一环。
                let Some(start) = observed.get(field.as_str()) else {
                    return Err(anyhow!(
                        "lookup 失败：result 里没有 `{field}`。\n\
                         前面没有步骤真的收到这条回执 —— 检查那个 helper_call 的 waitFor 名字。"
                    ));
                };
                let mut cur: Value = start.clone();

                if let Some(p) = path.as_deref().filter(|p| !p.is_empty()) {
                    for seg in p.split('.') {
                        let next = match &cur {
                            Value::Object(m) => m.get(seg).cloned(),
                            Value::Array(a) => match seg.parse::<usize>() {
                                Ok(i) => a.get(i).cloned(),
                                Err(_) => a.last().and_then(|last| match last {
                                    Value::Object(m) => m.get(seg).cloned(),
                                    _ => None,
                                }),
                            },
                            _ => None,
                        };
                        match next {
                            Some(v) => cur = v,
                            None => {
                                return Err(anyhow!(
                                    "lookup 失败：`{field}` 里没有路径 `{p}`（卡在 `{seg}`）"
                                ));
                            }
                        }
                    }
                }

                let Some(items) = cur.as_array() else {
                    return Err(anyhow!(
                        "lookup 失败：`{field}`{} 不是数组，没法按 `{where_key}` 匹配。\n\
                         实际类型：{}",
                        path.as_deref()
                            .filter(|p| !p.is_empty())
                            .map(|p| format!(" 的 `{p}`"))
                            .unwrap_or_default(),
                        match &cur {
                            Value::Null => "null",
                            Value::Bool(_) => "bool",
                            Value::Number(_) => "number",
                            Value::String(_) => "string",
                            Value::Object(_) => "object",
                            Value::Array(_) => "array",
                        }
                    ));
                };

                let hit = items.iter().find(|it| {
                    it.get(where_key.as_str())
                        .map(|v| match v {
                            Value::String(s) => s == equals,
                            other => &other.to_string() == equals,
                        })
                        .unwrap_or(false)
                });

                let Some(hit) = hit else {
                    // **报错要列出候选值。**
                    //
                    // 只说「没找到」的话，改脚本的人不知道是名字打错了
                    // 还是这个文件根本不在这台服务器上。
                    let near: Vec<String> = items
                        .iter()
                        .filter_map(|it| it.get(where_key.as_str()))
                        .filter_map(Value::as_str)
                        .take(8)
                        .map(str::to_string)
                        .collect();
                    return Err(anyhow!(
                        "lookup 失败：在 {} 个元素里找不到 `{where_key}` == `{equals}`。\n\
                         前几个候选：{}\n\
                         如果这里没有你要的名字，说明它不在这台服务器上 ——\
                         别改脚本去凑，先确认目标服务器对不对。",
                        items.len(),
                        near.join(" / ")
                    ));
                };

                let Some(v) = hit.get(take.as_str()) else {
                    return Err(anyhow!(
                        "lookup 失败：命中的元素里没有 `{take}`。\n\
                         命中元素：{}",
                        serde_json::to_string(hit)
                            .unwrap_or_default()
                            .chars()
                            .take(400)
                            .collect::<String>()
                    ));
                };

                observed.insert(save_as.clone(), v.clone());
                Ok(format!(
                    "lookup {field}: {where_key}={equals} -> {save_as}={}",
                    match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    }
                ))
            }
            Action::ReloadPage { wait_ms } => {
                // **刷新页面清掉卡死的浮层。**
                //
                // 2026-12-11 实测：`mainline-hack` 连跑几次后，页面上
                // 留着一个卡死的「简单解密」浮层（`SimpleDecryptApplication`，
                // 进度 0%、按钮「连接中」）。它是 `hack.start` 弹出来
                // 之后没能正常收尾的残留。
                //
                // 这个浮层会挡住后续所有操作：
                //   ui_click 命中测试报「被 div 挡住」
                //   app_close_all 管不到（它不是 Application-*）
                //   Escape 无效
                //
                // 而它不该被当成 hack 小游戏继续解 —— 那是解密加密文件
                // 用的，主线在 RM7-E1L2CT 上要的是协议求解（matchup）。
                //
                // 刷新安全：装备、余额、进度全在服务器端，
                // 扩展自己的 ICE Wall 求解器卡住时也会 `location.reload()`。
                // 唯一代价是丢掉前端未提交的临时状态，所以这个动作
                // 不该进正常流程，只在确认页面卡死时用。
                cdp.eval("(() => { location.reload(); return true; })()")
                    .await?;

                // 等页面重新进游戏。SPA 要重新加载 + 重新登录，
                // 15 秒是实测的保守值（比 ICE Wall 求解器自带的等待更久一点）。
                let ms = wait_ms.unwrap_or(15_000).min(60_000);
                tokio::time::sleep(Duration::from_millis(ms)).await;

                // **回读确认真的活过来了。**
                //
                // 只报「调了 location.reload」不算 —— 刷新后页面可能
                // 停在登录页、或者游戏还没连上 WS。那时后面所有步骤
                // 都会以一种含糊的方式失败（找不到元素 / 收不到回执），
                // 而错误指向的是那些步骤，不是「页面没起来」。
                //
                // 判据用账号面板：游戏进得去才会显示余额与 `FREEL_` 编号。
                let alive = cdp
                    .eval(
                        r#"(() => {
  const t = document.body ? document.body.innerText : '';
  return JSON.stringify({
    hasFreel: /FREEL_[0-9A-F-]+/i.test(t),
    len: t.length
  });
})()"#,
                    )
                    .await?;
                let alive = match alive.as_str() {
                    Some(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                    None => alive.clone(),
                };
                if alive.get("hasFreel").and_then(Value::as_bool) != Some(true) {
                    return Err(anyhow!(
                        "刷新后 {ms} 毫秒页面还没进游戏（读不到 FREEL_ 账号编号）。\n\
                         页面可能停在登录页，或者 WS 还没连上。\n\
                         这时后面的步骤都会以「找不到元素」的方式失败，\
                         而根因在这里 —— 别去改那些步骤。"
                    ));
                }
                Ok(format!("reload_page 已重新进游戏（{ms}ms）"))
            }
            Action::Assert {
                field,
                path,
                not_empty,
                equals,
                why,
            } => {
                // **把「什么算成功」写进脚本。**
                //
                // 2026-12-11 实测的假成功：`mainline-hack` 走完所有步骤报 done，
                // 而 `activeAccess` 是 `none`、小游戏卡在「连接中 0%」——
                // 入侵根本没成功。
                //
                // 结构性原因：剧本引擎只是「按顺序执行，全执行完就成功」。
                // 它不知道什么算成功。所以任何脚本只要不发错就能报 done。
                //
                // 这个动作让脚本自己声明判据。查的是 `observed`（前面步骤
                // 真实回执的累积），不是页面此刻的样子 —— 后者会被时序骗。
                let Some(start) = observed.get(field.as_str()) else {
                    return Err(anyhow!(
                        "断言失败：result 里没有 `{field}`。\n\
                         这说明前面**没有**任何步骤真的收到了这条回执 ——\
                         不是「收到了但是空」。\n\
                         检查那个 helper_call 的 `waitFor` 名字对不对。\n\
                         断言目的：{why}"
                    ));
                };
                let mut cur: Value = start.clone();

                // 往下钻路径。空路径 = 看回执本身。
                if let Some(p) = path.as_deref().filter(|p| !p.is_empty()) {
                    for seg in p.split('.') {
                        // 匹配 `&cur` 而不是 `cur` —— 否则 `Value::Object(m)`
                        // 会把 `cur` 整个移走，后面 dump 时就没得用了。
                        //
                        // **数组遇到非数字路径段时，自动取最后一个元素。**
                        //
                        // 2026-12-11 实测：`mainline-hack` 连着读三次
                        // `get.login.status`，`collect_reading` 会把同名回执
                        // 累积成数组（那是给「hack 前后对比」用的，设计如此）。
                        //
                        // 于是 result 里是 `[{...}, {...}, {...}]`，
                        // 而断言写的 `data.activeAccesses` 在数组上走不通 ——
                        // 报「走不通的那一段是 data」。
                        //
                        // 语义上，多次读数里**最后一份才是当前状态**：
                        // 前两次可能是「还没拿到 access」，第三次拿到了。
                        // 断言应该看最后一份，否则永远在判过时的数据。
                        //
                        // 显式写数字索引（`0.data.x`）仍然可用 —— 那时走
                        // 数字分支，不被这里影响。
                        let next = match &cur {
                            Value::Object(m) => m.get(seg).cloned(),
                            Value::Array(a) => match seg.parse::<usize>() {
                                Ok(i) => a.get(i).cloned(),
                                Err(_) => a.last().and_then(|last| match last {
                                    Value::Object(m) => m.get(seg).cloned(),
                                    _ => None,
                                }),
                            },
                            _ => None,
                        };
                        match next {
                            Some(v) => cur = v,
                            None => {
                                let dump = serde_json::to_string(&cur)
                                    .unwrap_or_default()
                                    .chars()
                                    .take(400)
                                    .collect::<String>();
                                return Err(anyhow!(
                                    "断言失败：`{field}` 里没有路径 `{p}`\
                                     （走不通的那一段是 `{seg}`）。\n\
                                     回执实际内容：{dump}\n\
                                     断言目的：{why}"
                                ));
                            }
                        }
                    }
                }

                if *not_empty {
                    let empty = match &cur {
                        Value::Null => true,
                        Value::String(s) => s.trim().is_empty(),
                        Value::Array(a) => a.is_empty(),
                        Value::Object(m) => m.is_empty(),
                        _ => false,
                    };
                    if empty {
                        return Err(anyhow!(
                            "断言失败：`{field}`{}是空的（实际 {}）。\n\
                             {why}",
                            path.as_deref()
                                .filter(|p| !p.is_empty())
                                .map(|p| format!(" 的 `{p}` "))
                                .unwrap_or_else(|| " ".into()),
                            serde_json::to_string(&cur).unwrap_or_default()
                        ));
                    }
                }

                if let Some(want) = equals {
                    // 统一按字符串比：回执里的值可能是数字、布尔、字符串，
                    // 脚本里写的一定是字符串。直接比 `Value` 会因为
                    // `8` 和 `"8"` 不相等而误报。
                    let got = match &cur {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    if &got != want {
                        return Err(anyhow!(
                            "断言失败：`{field}`{}实际是 `{got}`，期望 `{want}`。\n\
                             {why}",
                            path.as_deref()
                                .filter(|p| !p.is_empty())
                                .map(|p| format!(" 的 `{p}` "))
                                .unwrap_or_else(|| " ".into())
                        ));
                    }
                }

                Ok(format!("assert {field} 通过"))
            }
        }
    }

    /// 挑一个真正装着游戏的页面。
    ///
    /// 不看 URL 看内容：进游戏之后地址栏可能还停在 cor3.gg，
    /// 同一环境里还挂着指纹浏览器的控制台标签。
    /// 判据是页面上能不能读到账号面板（含 `FREEL_` 编号）。
    async fn pick_page(&self, env_id: &str) -> Result<(Cdp, String)> {
        let cands = self.bb.page_candidates(env_id).await?;
        if cands.is_empty() {
            return Err(anyhow!(
                "环境 {env_id} 里没有可用页面（只有控制台标签或都连不上）"
            ));
        }
        const PROBE: &str = r#"(() => {
  const t = document.body ? document.body.innerText : "";
  if (t.includes("FREEL_")) return "game";
  return t.length > 200 ? "page" : "blank";
})()"#;

        let mut fallback: Option<(String, String)> = None;
        for (ws, url) in &cands {
            let Ok(mut c) = Cdp::connect(ws).await else {
                continue;
            };
            let kind = c
                .eval(PROBE)
                .await
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
            drop(c);
            if kind == "game" {
                tracing::info!(env = %env_id, url = %url, "选中游戏页面");
                return Ok((Cdp::connect(ws).await?, url.clone()));
            }
            if fallback.is_none() && kind == "page" {
                fallback = Some((ws.clone(), url.clone()));
            }
        }
        if let Some((ws, url)) = fallback {
            tracing::warn!(env = %env_id, url = %url, "页面上读不到账号面板，先退回这个页面");
            return Ok((Cdp::connect(&ws).await?, url));
        }
        let (ws, url) = cands[0].clone();
        tracing::warn!(env = %env_id, url = %url, "所有候选页面都是空白，用第一个");
        Ok((Cdp::connect(&ws).await?, url))
    }

    /// 读右上角账号面板（余额、名望、进度、FREEL 编号）。
    ///
    /// 纯读取，不发按键、不点击、不导航。读到就返回，读不到返回 Ok(None)。
    async fn read_panel(&self, cdp: &mut Cdp) -> Result<Option<StatusReading>> {
        let js = r#"(() => {
  const t = (document.body && document.body.innerText) || "";
  const grab = (re) => { const m = t.match(re); return m ? m[1] : null; };
  const toNum = (s) => s === null ? null : Number(String(s).replace(/[^0-9.]/g, ""));
  const credits = toNum(grab(/余额[^\d]{0,24}([\d,]+)/));
  const renown = toNum(grab(/([\d]+(?:\.[\d]+)?)\s*名望/));
  const prog = grab(/\[\s*(\d+)\s*\/\s*(\d+)\s*\]/);
  const freel = grab(/(FREEL_[0-9A-Fa-f-]+)/);
  return JSON.stringify({
    credits, renown,
    progress: prog,
    total: grab(/\[\s*\d+\s*\/\s*(\d+)\s*\]/),
    freel,
    sample: t.slice(0, 800)
  });
})()"#;
        let v = cdp.eval(js).await?;
        let text = v.as_str().unwrap_or("").to_string();
        // 解析放在纯函数里（`status_from_panel`）：这里只负责把 JS 的回值递过去
        Ok(status_from_panel(&text))
    }

    async fn open_app(&self, cdp: &mut Cdp, app: &str) -> Result<()> {
        // 桌面图标：先看是否已经在前台（body 里有应用特征），没有才点。
        //
        // ⚠ **只对界面上的文字名有效，对英文应用名无效。**
        // 2026-12-08 实测：`{"do":"app_open","app":"TERMINAL"}` 报
        // `桌面上找不到应用 TERMINAL：{"ok":false,"reason":"not-found"}` ——
        // 终端窗口标题是中文「终端」，`body.innerText` 里根本没有 `TERMINAL` 这个词。
        //
        // 而这个失败会被记成 `unknown`，**连几次就把账号推进 `blocked`**。
        // 本轮 seq2 就这样被推了两次。
        //
        // **用任务栏图标一律走 `ui_click` + `[data-component-name="TabBarItem-XXX"]`**，
        // 那是语义标识，不随界面语言变。
        let probe = format!(
            r#"(() => document.body && document.body.innerText.includes({}))()"#,
            serde_json::to_string(app)?
        );
        if cdp.eval(&probe).await?.as_bool() == Some(true) {
            return Ok(());
        }
        let r = cdp.eval(&click_by_text_js(app)).await?;
        if r.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err(anyhow!(
                "桌面上找不到应用 {app}：{r}\n\
                 注意：`app_open` 按 innerText 找中文显示名，英文应用名多半找不到。\
                 开任务栏应用请用 ui_click + [data-component-name=\"TabBarItem-{app}\"]。"
            ));
        }
        tokio::time::sleep(Duration::from_millis(900)).await;
        Ok(())
    }

    /// 在终端里输入一条命令。输入框在屏幕外，必须先聚焦再逐字符发送。
    async fn terminal(&self, cdp: &mut Cdp, guard: &mut Guard, cmd: &str) -> Result<()> {
        let focus_js = r#"(() => {
            const cands = Array.from(document.querySelectorAll('textarea,input,[contenteditable="true"]'));
            const el = cands.find(e => e.offsetParent !== null || e.getClientRects().length > 0) || cands[0];
            if (!el) return false;
            el.focus();
            return true;
        })()"#;
        if cdp.eval(focus_js).await?.as_bool() != Some(true) {
            return Err(anyhow!("终端里找不到输入框"));
        }
        for ch in cmd.chars() {
            guard.note_keys(1)?;
            cdp.type_text(&ch.to_string()).await?;
        }
        cdp.press_enter().await?;
        Ok(())
    }
}

/// 把脚本统计塞进任意一份结果里（成功、失败、护栏中断都带着）。
///
/// 没有跑过脚本时保持结果干净，不塞空的 `playbooks`。
fn with_books(mut result: Value, books: &[PlaybookStat]) -> Value {
    if !books.is_empty() {
        let (rows, skipped) = playbook_report(books);
        result["playbooks"] = rows;
        result["skippedSteps"] = json!(skipped);
    }
    result
}

#[derive(Debug, Clone, Default)]
pub struct ExtensionState {
    pub alarms: u32,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct StatusReading {
    pub credits: i64,
    pub renown: f64,
    /// 面板上第一个 `[已完成/总数]` 的分子。主线进度就是靠这个数看有没有动，
    /// 以前 `read_panel` 已经把它抓下来了，却只留在 `raw` 里扔掉——
    /// 于是 `expect` 想写「进度到 25」也无从判定（见 `crates/server/src/store.rs` 的 `eval_expect`）。
    pub progress: Option<i64>,
    /// 同一个 `[n/m]` 的 m，给「还剩多少」用；没有就是 None，不猜。
    pub total: Option<i64>,
    pub raw: String,
}

/// 把 `read_panel` 那段 JS 的返回值解析成读数。
///
/// 单独抽成纯函数是为了能测：里面全是「字符串里抠数字」，不是浏览器的事。
/// 面板的 `progress` / `total` 是字符串（JS 里 `grab()` 返回字符串），
/// 所以这里两种形态都收；`credits` 没有就返回 None——余额读不到时整条读数不可信，
/// 和以前一样当作「没读到」，让调用方走终端那条退路。
pub fn status_from_panel(text: &str) -> Option<StatusReading> {
    let v: Value = serde_json::from_str(text).ok()?;
    let credits = num_of(&v["credits"])?;
    let renown = num_of(&v["renown"]).unwrap_or(0.0);
    Some(StatusReading {
        credits: credits as i64,
        renown,
        progress: num_of(&v["progress"]).map(|n| n as i64),
        total: num_of(&v["total"]).map(|n| n as i64),
        raw: text.to_string(),
    })
}

/// `grab()` 给的是字符串（`"24"`），`toNum()` 给的是数字。两种都认，别的当没读到。
fn num_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t: String = s
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            if t.is_empty() {
                None
            } else {
                t.parse::<f64>().ok()
            }
        }
        _ => None,
    }
}

/// 从终端输出里解析余额与名望。解析不到就返回 None，绝不猜。
pub fn parse_status(text: &str) -> Option<(i64, f64)> {
    let lower = text.to_lowercase();
    let credits = extract_number_near(&lower, text, &["credits", "credit", "cr "])
        .or_else(|| extract_number_near(&lower, text, &["余额"]))?;
    let renown = extract_number_near_f(&lower, text, &["renown", "名望"]).unwrap_or(0.0);
    Some((credits, renown))
}

fn extract_number_near(lower: &str, original: &str, keys: &[&str]) -> Option<i64> {
    for key in keys {
        if let Some(pos) = lower.find(key) {
            let tail: String = original[pos..].chars().take(80).collect();
            if let Some(n) = first_number(&tail) {
                return Some(n.round() as i64);
            }
        }
    }
    None
}

fn extract_number_near_f(lower: &str, original: &str, keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Some(pos) = lower.find(key) {
            let tail: String = original[pos..].chars().take(80).collect();
            if let Some(n) = first_number(&tail) {
                return Some(n);
            }
        }
    }
    None
}

/// `observe_page` 允许读取的字段 → 页面里的取值表达式。
///
/// 封闭集合：加字段只能改这里，任务里出现别的名字直接报错。
/// `observe_page` 允许的字段清单（封闭集合）。
///
/// 抽成常量而不是散在各处：错误提示、测试、表达式表三处必须同步，
/// 漏一处就会变成「文档说支持、实际报错」或者反过来。
/// **幂等错误码：这些「错误」等价于「目标状态已经达成」。**
///
/// ## 为什么需要这份清单（2026-12-11 实测）
///
/// `__cor3AutoJobHackStart` 对一个**已经有访问权**的服务器会回
/// `sai-hack-already-granted`。那不是「hack 失败」，是「不用再 hack 了」。
///
/// 当时脚本把它当错误报出去，结果很荒诞：
/// 解密跑通、access 真的拿到了（`activeAccess = regular`），
/// 任务却记 failed。而总管看到 failed 会再派一次，
/// 每次都被同一个错误拦下 —— 看起来像「一直失败」，实际早就成功了。
///
/// 这类误判最坏的地方：它让人去修**已经好了**的东西。
///
/// ## 为什么不按「含 already 就算」判
///
/// 那种判法会把 `already-failed`、`already-in-use-by-another-session`
/// 这类真错误也放过去。清单是封闭的，只列**确认过**的。
const IDEMPOTENT_ERRORS: [&str; 2] = [
    // hack.start 时服务器已经有访问权 —— 目标已达成
    "sai-hack-already-granted",
    // 卸载一个本来就没装的软件 —— 目标已达成
    // （这条和 allowError 覆盖同一件事，列在这里是因为换装脚本
    //   有时会跨账号复用，不该逼每个调用方都记得标 allowError）
    "module-not-found",
];

const OBSERVE_FIELDS: [&str; 21] = [
    "url",
    "flowStage",
    "helper",
    "text",
    "functions",
    "storageKeys",
    "ui_components",
    "addressbar",
    "extension",
    "versions",
    // `taskbar` 是 2026-12-08 加的：`ui_components` 按名字去重，
    // **抓不到「同一个东西出现几次、各自锁没锁」**。
    //
    // 当时要在 seq2 上确认「点了 NETWORK_MAP 为什么没反应」：
    // 截图里任务栏明显有几个图标带小锁，而 `ui_components` 只吐出一个
    // `TabBarItem-NETWORK_MAP visible=true` —— 看着完全正常，点下去毫无反应。
    //
    // 这个字段把每个任务栏项的名字、能不能点、锁图标在不在，逐项列出来。
    "taskbar",
    // `foreground` 是 2026-12-09 加的，起因是 `ui_click` 报「被 div 挡住」。
    //
    // 光看 DOM 只知道某个坐标上有别的东西，看不出那是哪个窗口、多大、在哪儿。
    // 这个字段按 z 序把当前所有可见的应用窗口列出来，一眼能看出谁在最上面。
    "foreground",
    // `observe_page` 里那个 localStorage 的 stage 数据。
    //
    // **改名前叫 `progress`，那是个真 bug（2026-12-11 发现）**：
    //
    // 两个不同的东西共用了同一个字段名：
    //
    // | 来源 | `progress` 是什么 |
    // |---|---|
    // | `observe_status` | 面板右上角 `[305/400]` 的分子，**数字** |
    // | `observe_page fields:["progress"]` | `localStorage['system-flow-progress']`，**JSON 对象** |
    //
    // 后果：
    // - `expect: {"metric":"progress","op":">=","than":25}` 读到的是
    //   `{"sv2":{"stage":"os",...}}`，比较必然失败，判定永远「无法判定」
    // - 面板「主线进度」区显示 `(stage 数据)` 而不是真实数字
    // - 总管看到一堆形状不同的东西，判断混乱
    //
    // 现在分开命名：`progress` 归 `observe_status`（数字），
    // `flowStage` 归 `observe_page`（stage JSON）。
    "flowStage",
    // 关键组件的读数与命中诊断。
    "probe",
    // `components` 是 2026-12-09 加的：`ui_components` 有 120 条上限，
    // 而 seq3 实测 137 个 —— 写主线脚本时正好差那 17 个，其中包括
    // Market / Loadout / SAI 这些必须用到的选择器。
    //
    // 这个字段只给名字、不带坐标，因此可以全量列出而不撑大回执。
    // 写脚本时先用它把真实选择器抄下来，再回头写步骤，
    // 不靠猜组件名。
    "components",
    // 市场卡片结构诊断：LotCard 与 LotCardCartButton 的嵌套关系。
    // 只在买软件排错时用，正常跑不需要。
    "lots",
    // solver 注入状态：区分「没注入」和「注入了但选择器对不上」。
    "solvers",
    // 当前解密小游戏的名字、进度、按钮状态。
    "minigame",
    // solver 自己的日志：分辨「没看到 DOM」「点了但时机不对」「卡在等关闭」。
    "solverLog",
    // 页面上所有可输入元素（Messenger 的输入框没有 data-component-name）。
    "inputs",
    // 会话令牌指纹：只给「有没有/多长/前 8 位」，不给完整值。
    // 用于排查「令牌过期但连接还在」这种静默失败。
    "tokenFingerprint",
];

/// `functions` 与 `storageKeys` 是诊断用：脚本库里的 `__cor3*` 函数名没在真实环境验证过，
/// 第一次上机先用这两个字段把页面上的真实清单导出来，再回头改脚本。
fn observe_expr(field: &str) -> Option<&'static str> {
    Some(match field {
        "url" | "location.href" => "location.href",
        // 改名过：原来也叫 `progress`，和 `observe_status` 的数字撞名。
        // 详见 OBSERVE_FIELDS 里 flowStage 的注释。
        "flowStage" => "localStorage.getItem('system-flow-progress') || ''",
        "helper" => "Object.keys(window).filter(k=>k.startsWith('__cor3')).length",
        // **三个 solver 的注入状态。**
        //
        // 2026-12-11 加。起因：`hack.start` 之后小游戏窗口确实出现了
        // （截图里「简单解密 / 连接中」），但 DECRYPTION 一直 0%，
        // 而 `activeAccess` 始终是 `none` —— 没有任何 solver 在工作。
        //
        // 「窗口在跑但进度不动」这个现象有两种完全不同的原因：
        //
        //   1. solver 没注入（content.js 的 message 监听器没收到、
        //      或 chrome.storage 权限不足导致注入失败）
        //   2. solver 注入了但选择器对不上（游戏改了组件名）
        //
        // 只看进度是分不出来的。这个字段一次说清是哪种。
        //
        // 三个 flag 都由对应 solver 自己写在窗口上，见：
        //   simple-decrypt-solver.js:13  window.__simpleDecryptSolverActive
        //   ice-wall-solver.js          window.__iceWallSolverActive
        //   decrypt-solver.js           window.__decryptSolverActive
        "solvers" => {
            r#"JSON.stringify({
  simpleDecrypt: !!window.__simpleDecryptSolverActive,
  iceWall: !!window.__iceWallSolverActive,
  decrypt: !!window.__decryptSolverActive,
  abort: {
    simpleDecrypt: !!window.__simpleDecryptSolverAbort,
    iceWall: !!window.__iceWallSolverAbort,
    decrypt: !!window.__decryptSolverAbort
  }
})"#
        }
        // **solver 自己的日志。**
        //
        // 2026-12-11 加。起因：`SimpleDecryptApplication` 在 DOM 里、
        // 按钮写着「解密」（可点）、solver 也注入着（simpleDecrypt: true），
        // 但进度一直 0%。三种可能分不出来：
        //
        //   a. watcher 根本没看到这个 DOM（选择器不对）
        //   b. watcher 看到了、点了，但点击时机不对（按钮当时是「连接中」）
        //   c. solver 点完之后卡在「等待游戏关闭」的循环里，不再重试
        //
        // `console-logger.js` 在 MAIN world 把日志存进
        // `window.__cor3ConsoleLogs`，读它就能分辨。
        //
        // ## 2026-12-13 改：同时给出「开头」的日志
        //
        // 只给尾部会把**启动阶段的错误**过滤掉。实测 seq2 的
        // WS 拦截层起不来，而尾部全是 `market fetch timeout`
        // （那是 WS 断了的**结果**，不是原因），
        // 真正的原因在页面刚加载的那几条里。
        //
        // 所以现在给三份：
        //   lines  —— 尾部里跟 solver/minigame 相关的（原用途）
        //   head   —— 最开头 30 条**不过滤**（启动阶段报错在这里）
        //   errors —— 全部日志里含 error/fail/exception 的
        "solverLog" => {
            r#"(() => {
  const all = window.__cor3ConsoleLogs;
  if (!Array.isArray(all)) return JSON.stringify({ available: false });
  const text = (e) => {
    if (typeof e === 'string') return e;
    return String(e && (e.msg || e.text || e.message || e.args || ''));
  };
  const flat = all.map(text);
  const tail = flat.slice(-400);
  return JSON.stringify({
    available: true,
    total: flat.length,
    lines: tail.filter(s => /solver|Decrypt|minigame|COR3 Helper/i.test(s)).slice(-25),
    // 启动阶段的日志：扩展有没有注入、WS 拦截器有没有挂上
    head: flat.slice(0, 30),
    // 任何看起来像错误的行
    errors: flat.filter(s => /error|fail|exception|Cannot|undefined is not|not a function/i.test(s)).slice(-15)
  });
})()"#
        }
        // 当前开着的解密类小游戏，以及它的进度。
        // 「小游戏在不在」和「进度多少」是两个独立事实：
        // 在但 0% 说明 solver 没动它，那和「小游戏没起来」是两回事。
        "minigame" => {
            r#"(() => {
  const pick = (names) => {
    for (const n of names) {
      const el = document.querySelector('[data-component-name="' + n + '"]');
      if (el) return el;
    }
    return null;
  };
  const app = pick(['SimpleDecryptApplication', 'IceWallApplication', 'DecryptApplication']);
  if (!app) return JSON.stringify({ present: false });
  // 进度：从页脚标签里抠百分比。三个游戏都用同一个样式组件。
  const label = document.querySelector('[data-sentry-element="FooterCenterLabelStyled"]');
  const txt = label ? (label.textContent || '') : '';
  const m = txt.match(/(\d+)\s*%/);
  // 按钮：solver 靠它启动。找不到就说明 solver 也没法动。
  const btn = document.querySelector(
    '[data-sentry-element="DecryptButtonStyled"], button.go1966296074'
  );
  return JSON.stringify({
    present: true,
    name: app.getAttribute('data-component-name'),
    percent: m ? parseInt(m[1], 10) : null,
    label: txt.slice(0, 40),
    buttonFound: !!btn,
    // 按钮文字能看出游戏处于哪个阶段（「解密」/「连接中」）
    buttonText: btn ? (btn.textContent || '').trim().slice(0, 20) : ''
  });
})()"#
        }
        // **页面上所有可输入的元素。**
        //
        // 2026-12-11 加。起因：Messenger 的对话输入框**没有**
        // `data-component-name` —— 整个 `ui_components` 清单里
        // 找不到它，只有 `Message` / `MessageContent` 那些展示用的组件。
        //
        // 而 `ui_type` 需要一个选择器。没有这个字段就只能靠猜，
        // 猜错了会打到别的地方（比如搜索框）。
        //
        // 第一版只找 `input, textarea, [contenteditable]`，返回 0 条 ——
        // 说明那个输入框三种都不是。所以第二版把判据放宽成
        // 「**看起来能打字**」：tabindex >= 0、或者 role=textbox、
        // 或者带 contenteditable 属性（值可能是任意字符串）。
        //
        // 输出：tag、类型、附近组件名、是否可见、以及一个能直接用的选择器。
        "inputs" => {
            r#"(() => {
  const out = [];
  const seen = new Set();
  const add = (el) => {
    if (!el || seen.has(el)) return;
    seen.add(el);
    const r = el.getBoundingClientRect();
    let sel = '';
    if (el.id) {
      sel = '#' + el.id;
    } else {
      const cls = (el.className || '').toString().trim().split(/\s+/).filter(Boolean).slice(0, 1);
      const tag = el.tagName.toLowerCase();
      sel = cls.length ? tag + '.' + cls[0] : tag;
    }
    const holder = el.closest('[data-component-name]');
    out.push({
      tag: el.tagName.toLowerCase(),
      type: el.getAttribute('type') || '',
      role: el.getAttribute('role') || '',
      editable: el.getAttribute('contenteditable') || '',
      tabindex: el.getAttribute('tabindex') || '',
      placeholder: el.getAttribute('placeholder') || '',
      nearText: holder ? holder.getAttribute('data-component-name') : '',
      value: (el.value || el.textContent || '').slice(0, 40),
      visible: r.width > 0 && r.height > 0,
      size: Math.round(r.width) + 'x' + Math.round(r.height),
      selector: sel,
      className: (el.className || '').toString().slice(0, 80)
    });
  };

  // 标准输入
  document.querySelectorAll('input, textarea').forEach(add);
  // contenteditable（值可能是 true / "" / plaintext-only）
  document.querySelectorAll('[contenteditable]').forEach(add);
  // 富文本编辑器常见的 role
  document.querySelectorAll('[role="textbox"], [role="combobox"]').forEach(add);
  // 兜底：可聚焦且不是按钮/链接的元素
  document.querySelectorAll('[tabindex]').forEach((el) => {
    const tag = el.tagName.toLowerCase();
    if (tag === 'button' || tag === 'a') return;
    add(el);
  });

  return JSON.stringify({ total: out.length, items: out });
})()"#
        }
        "text" => "document.body ? document.body.innerText.slice(0,20000) : ''",
        // 页面上所有和 cor3 有关的全局名字，用来核对脚本里的函数名是否有对得上的
        "functions" => r#"JSON.stringify(Object.keys(window).filter(k => /cor3/i.test(k)).sort())"#,
        // 扩展真实写进 chrome.storage.sync 的开关清单。
        // MV3 里 get 返回 Promise，必须 await；页面里没有 chrome 对象时返回空数组，不报错。
        "storageKeys" => {
            r#"(async () => { try { const all = await chrome.storage.sync.get(null); return JSON.stringify(Object.keys(all || {}).sort()); } catch (e) { return "[]"; } })()"#
        }
        // **会话令牌指纹。只给形状，不给值。**
        //
        // ## 为什么需要它（2026-12-13）
        //
        // seq2/seq4 的游戏客户端半死：WS 连着、`loadout` 事件能收到，
        // 但 `network-map` / `market` 收不到，连界面点击都不响应。
        //
        // 剩下的可能之一是「令牌过期但连接还在」——
        // 那种状态下请求会被服务端静默丢弃。
        //
        // ## 为什么不直接给令牌
        //
        // 这是能拿去冒充账号的凭据。诊断只需要知道
        // 「有没有」「多长」「前几位是否一致」，不需要看全文。
        //
        // 判据：
        //   正常号  tokenLen=32  tokenHead=eyJhbGci
        //   坏号    tokenLen=0（缺失）或 tokenHead 不同（换过令牌）
        "tokenFingerprint" => {
            r#"(async () => {
  const out = { sync: null, local: null };
  const shape = (t) => {
    if (t === null || t === undefined) return { present: false };
    const s = String(t);
    return {
      present: true,
      len: s.length,
      // 前 8 位足够区分两个令牌，又不足以还原
      head: s.slice(0, 8),
      // 只看是不是 JWT 形状（三段点分），不解析内容
      jwtLike: /^[\w-]+\.[\w-]+\.[\w-]+$/.test(s)
    };
  };
  try {
    const s = await chrome.storage.sync.get(['bearerToken']);
    out.sync = shape(s && s.bearerToken);
  } catch (e) { out.sync = { error: String(e).slice(0, 60) }; }
  try {
    const l = await chrome.storage.local.get(['bearerToken']);
    out.local = shape(l && l.bearerToken);
  } catch (e) { out.local = { error: String(e).slice(0, 60) }; }
  return JSON.stringify(out);
})()"#
        }
        // 页面上所有 `data-component-name` 的值，按出现顺序去重。
        //
        // 这是 `ui_click` 最可靠的定位依据：游戏界面**没有 canvas、全是 DOM**，
        // 每个组件都带 `data-component-name="TabBarItem-UPDATER"`、`close-app-btn`
        // 这种语义标识（2026-12-07 在 seq1 真号上确认）。比坐标稳（不随分辨率变）、
        // 比文字稳（不随语言变）。
        //
        // 输出带每个组件的可见性，因为同名组件可能有一堆隐藏的副本
        // （同一个界面多个状态下同时挂在 DOM 里，只显示其中一个）。
        //
        // 封顶 120 个：个别界面（比如仓库格子）会有成百上千个同名组件，
        // 不封顶会让一条 `observe_page` 的回执撑到几百 KB，而真正有用的
        // 界面级组件早就在前几十个里出现了。`truncated` 标出来，别让人以为看全了。
        "ui_components" => {
            r#"(() => {
  const all = [...document.querySelectorAll('[data-component-name]')].map(e => {
    const r = e.getBoundingClientRect();
    return { name: e.getAttribute('data-component-name'), visible: r.width > 0 && r.height > 0 };
  }).filter((v, i, a) => a.findIndex(x => x.name === v.name) === i);
  const capped = all.slice(0, 120);
  return JSON.stringify({ total: all.length, truncated: all.length > capped.length, items: capped });
})()"#
        }
        // 全部组件的名字清单，不带坐标、不截断。
        //
        // `ui_components` 封顶 120 条是为了防「仓库格子」那种成百上千同名组件
        // 把回执撑到几百 KB。但写主线脚本时正好需要完整的名字表：
        // 2026-12-09 实测 seq3 有 137 个组件，被截掉的 17 个里就有
        // Market / Loadout / SAI 这些必须用到的选择器 —— 于是只能靠猜，
        // 而猜出来的选择器点下去只会报 not-found。
        //
        // 这里只给名字与可见性，不给 rect，所以哪怕几百条也只有几 KB。
        // 名字去重后按字母序，便于对照着抄。
        "components" => {
            r#"(() => {
  const seen = new Set();
  const items = [];
  for (const e of document.querySelectorAll('[data-component-name]')) {
    const name = e.getAttribute('data-component-name');
    if (!name || seen.has(name)) continue;
    seen.add(name);
    const r = e.getBoundingClientRect();
    items.push({ name, visible: r.width > 0 && r.height > 0 });
  }
  items.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  return JSON.stringify({ total: items.length, items });
})()"#
        }
        // **市场卡片的结构诊断**：回答「LotCard 和 LotCardCartButton 是不是父子」。
        //
        // 2026-12-11 加。起因是买软件一直点错卡片 —— 三次改判据都没修好：
        // 先是选到标题那段 div、再是选到整个市场、最后选到 Access 区的卡片。
        //
        // 纯靠 innerText 猜容器不可靠。要改成按结构定位，就得先知道
        // 真实嵌套关系是「LotCard > ... > LotCardCartButton」还是
        // 「LotCard 和 LotCardActions 是兄弟」。这个字段一次说清。
        //
        // 输出每张卡片：序号、标题文字、子元素数、内部有没有购物车按钮、
        // 以及它内部所有 LotCard* 组件的名字。
        "lots" => {
            r#"(() => {
  const cards = [...document.querySelectorAll('[data-component-name="LotCard"]')];
  const out = [];
  for (let i = 0; i < cards.length; i++) {
    const c = cards[i];
    const inside = [...c.querySelectorAll('[data-component-name]')]
      .map(n => n.getAttribute('data-component-name'))
      .filter(n => String(n).startsWith('LotCard'));
    out.push({
      i,
      text: (c.innerText || '').replace(/\s+/g, ' ').trim().slice(0, 60),
      kids: c.childElementCount,
      hasBtn: !!c.querySelector('[data-component-name="LotCardCartButton"]'),
      lotParts: [...new Set(inside)]
    });
  }
  // 也报一下「页面上总共有几个购物车按钮」——
  // 如果比 cards.length 多，说明按钮不在 LotCard 里
  const btns = document.querySelectorAll('[data-component-name="LotCardCartButton"]').length;
  return JSON.stringify({ cards: cards.length, cartButtons: btns, items: out });
})()"#
        }
        // 浏览器地址栏的**精确内容**。
        //
        // 为什么要单独一个字段：`text` 只给 `body.innerText`，而地址栏是个组件，
        // 它的前缀与输入区混在一行文本里，肉眼从截图上能看出「`CORIEcorietech.corie`」
        // 却分不清哪一段是固定前缀、哪一段是输进去的。
        //
        // 2026-12-07 实测踩到：`ui_type` 往 `AddressBarInput` 打了 `corietech.corie`，
        // 截图显示成 `CORIEcorietech.corie`。`CORIE` 是地址栏自带的固定前缀，
        // **删不掉**（退格键在这里无效，UI-GUIDE 记过）。
        // 于是「输完就回车」会导航到 `CORIEcorietech.corie` —— 一个不存在的地址。
        //
        // 这个字段把三样一起吐出来，好让人判断到底该不该按回车：
        // `shown` 是显示层全文（带前缀），`input` 是那个 -9999px 隐藏 input 的 value
        // （可能和显示层不同步，UI-GUIDE 记过 DOM 写 value 不生效），
        // `prefix` 试着把「输入之前就有的那段」单列出来。
        "addressbar" => {
            r#"(() => {
  const q = (n) => {
    const el = document.querySelector(`[data-component-name="${n}"]`);
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return { el, visible: r.width > 0 && r.height > 0 };
  };
  const bar = q('TopBarAddressBar');
  const inp = q('AddressBarInput');
  const shown = inp ? (inp.el.innerText || inp.el.textContent || '').trim() : null;
  const hidden = inp ? inp.el.querySelector('input') : null;
  return JSON.stringify({
    present: !!inp,
    visible: inp ? inp.visible : false,
    shown,
    inputValue: hidden ? hidden.value : null,
    // 地址栏未聚焦时通常只显示固定前缀（如 `CORIE`）。
    // 这里不做猜测，只把「显示层 / 隐藏 input」两个真实值都给出，
    // 由调用方比对 —— 猜错的判据比没有判据更危险。
    barPresent: !!bar,
    url: location.href
  });
})()"#
        }
        // 扩展状态：开关是否真的写进去了、定时器注册了几个。
        //
        // **为什么要一个字段而不是只看日志**：节点每 30 分钟跑一次
        // `maintain_extension`，日志里会留「扩展开关已维持 alarms=N」。
        // 但那条日志只在节点本机，B 机的看不到；而且它只证明「那一刻」的状态。
        // 这个字段让服务器能随时问一句「你现在几个定时器」，
        // 不必等下一轮、也不必登 B 机。
        //
        // 只读：不写 storage、不创建 alarm。查和改分开 ——
        // 观察字段里出现 `chrome.alarms.create` 就等于侦察动作能改状态。
        //
        // 页面上没有 `chrome` 对象时（比如扩展没注入），返回
        // `{present:false}` 而不是报错：那样调用方看得出「扩展没加载」，
        // 比一个含糊的 error 有用。
        // 版本号与市场可用性：把页面上几个关键 `__cor3*` 键的**值**原样读出来。
        //
        // **为什么需要这个字段**（2026-12-08 补步 11 时发现）：
        // `helper_call __cor3WebVersion` 报 `TypeError: window.__cor3WebVersion is not a function`
        // —— 说明这些键**存在但不是函数**，是普通值。`helper_call` 只会 `window[fn](...)`，
        // 对非函数必然抛错，而且抛错会被记成 `unknown`、连几次把账号推进 blocked。
        //
        // 这个字段走另一条路：`typeof` 判过再决定调不调，非函数原样取出。
        //
        // 除了版本，还读两个**市场可用性**的标志（03 文档记过它们是关键）：
        // `__cor3ServerTypeMap`（false = 没进服务器列表）、`__cor3HomeMarketCache`。
        // 这两个也是值不是函数，同样不能用 helper_call 读。
        //
        // 输出形如：
        //   {"window":{"__cor3SystemVersion":3.01,"__cor3ServerTypeMap":{...}},
        //    "storage":{"system-flow-progress":"..."},"meta":{"updaterShown":"3.104.9"}}
        // 读不到的键不出现在结果里 —— 不写 null，免得跟「读到了但是 null」混。
        "versions" => {
            r#"(() => {
  const out = { window: {}, storage: {}, meta: {} };
  // 1) window 上的关键键：版本 + 市场可用性
  for (const k of Object.keys(window)) {
    if (!/cor3/i.test(k)) continue;
    // 版本类，或市场可用性标志
    const isVersion = /version|patch/i.test(k);
    const isMarket = /ServerTypeMap|HomeMarketCache|LastMarketId/i.test(k);
    if (!isVersion && !isMarket) continue;
    try {
      const v = window[k];
      if (typeof v === 'function') {
        try { out.window[k] = v(); } catch (e) { out.window[k] = '[call failed: ' + e.message + ']'; }
      } else {
        out.window[k] = v;
      }
    } catch (e) {
      out.window[k] = '[get failed: ' + e.message + ']';
    }
  }
  // 2) localStorage 里键名带 version/patch/system 的
  try {
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (!/version|patch|system/i.test(k)) continue;
      out.storage[k] = localStorage.getItem(k);
    }
  } catch (e) { out.meta.storageError = e.message; }
  // 3) Updater 界面上显示的那个版本号（如果窗口开着）
  try {
    const t = document.querySelector('[data-component-name="UpdaterApplicationVersionTrigger"]');
    if (t) out.meta.updaterShown = (t.innerText || t.textContent || '').trim();
  } catch (e) { out.meta.updaterError = e.message; }
  return JSON.stringify(out);
})()"#
        }
        "extension" => {
            r#"(async () => {
  if (typeof chrome === 'undefined' || !chrome.storage || !chrome.storage.sync) {
    return JSON.stringify({ present: false });
  }
  const want = [
    'autoChoose', 'autoChooseMerc', 'autoChooseUsolFirst',
    'noWaitAutoChoose', 'autoFinishAllJobsEnabled',
    'automationQueueStatus', 'COR3_DAILY_HACK_DISABLE_TOGGLE', 'COR3_FETCH_DAILY_OPS'
  ];
  const got = await chrome.storage.sync.get(want);
  const on = want.filter(k => got[k] === true);
  const off = want.filter(k => got[k] === false);
  const missing = want.filter(k => !(k in got));

  let alarms = -1;      // -1 = 这个扩展拿不到 alarms API
  let alarmNames = [];
  if (chrome.alarms && chrome.alarms.getAll) {
    const list = await chrome.alarms.getAll();
    alarms = list.length;
    alarmNames = list.map(a => a.name).slice(0, 10);
  }

  // autoRefresh 只查不写：它一旦为 true，扩展会自己刷市场页面，
  // 那是唯一可能触发整页重载、进而丢登录态的开关。
  const risky = await chrome.storage.sync.get(['autoRefresh', 'autoIceWallEnabled']);
  const warnings = [];
  if (risky.autoRefresh && Object.values(risky.autoRefresh).some(Boolean)) warnings.push('autoRefresh=true');
  if (risky.autoIceWallEnabled) warnings.push('autoIceWallEnabled=true');

  return JSON.stringify({
    present: true,
    on, off, missing,
    alarms, alarmNames,
    warnings
  });
})()"#
        }
        // 任务栏逐项状态：名字、能不能点、有没有锁图标。
        //
        // 为什么需要它：`ui_components` 按名字去重，只能告诉你
        // 「`TabBarItem-NETWORK_MAP` 存在且 visible=true」——
        // 而 seq2 上的真实情况是**它存在、看得见、点下去毫无反应**。
        // 差异全在被去重掉的那部分：锁图标是独立的 DOM 节点，
        // 它出现在哪个任务栏项身上，`ui_components` 一个字都不说。
        //
        // 判定「锁住」用的是**结构**（图标旁边有没有锁的节点），
        // 不是坐标、不是颜色 —— 后者会随分辨率与主题变。
        "taskbar" => {
            r#"(() => {
  const out = [];
  const items = [...document.querySelectorAll('[data-component-name^="TabBarItem-"]')];
  for (const it of items) {
    const name = it.getAttribute('data-component-name') || '';
    if (!/^TabBarItem-/.test(name)) continue;
    const r = it.getBoundingClientRect();
    const visible = r.width > 1 && r.height > 1;
    // 锁图标可能在这个元素内部，也可能是它的兄弟/父级里的独立节点。
    // 三种都查，因为不同应用的 DOM 结构不一样（实测 Loadout/Stash 是内部，
    // 任务栏主项是外部浮层）。
    const hasLockInside = !!it.querySelector('[class*="lock" i],[data-component-name*="Lock"]');
    const parent = it.parentElement;
    const hasLockSibling = !!(parent && parent.querySelector('[class*="lock" i],[data-component-name*="Lock"]'));
    // 元素自身是否被标成禁用/不可点
    const ariaDisabled = it.getAttribute('aria-disabled') === 'true';
    const disabledClass = /disabled|locked|inactive/i.test(it.className || '');
    // 有没有绑点击监听（React 会挂 __reactProps 之类），只读判断，不触发
    let hasHandler = false;
    try {
      const keys = Object.keys(it).filter(k => k.startsWith('__react'));
      hasHandler = keys.length > 0;
    } catch (e) { hasHandler = false; }
    out.push({
      name, visible,
      lockInside: hasLockInside,
      lockNearby: hasLockSibling,
      ariaDisabled, disabledClass, hasHandler,
      x: Math.round(r.left), y: Math.round(r.top),
      w: Math.round(r.width), h: Math.round(r.height)
    });
  }
  return JSON.stringify({ count: out.length, items: out });
})()"#
        }
        // 前景窗口列表：按 z 序返回所有可见的应用窗口，带坐标和尺寸。
        "foreground" => crate::cdp::foreground_js(),
        // `probe` 是 2026-12-09 加的，专门用来**回答「界面现在是什么状态」**。
        //
        // 起因是主线脚本老是失败，而失败信息只有一个「被 div 挡住」——
        // 看不出是哪个窗口、也没法判断是界面没打开还是按钮不可用。
        // `ui_components` 只能给出「这个组件在不在」，
        // 给不出「它上面压着什么」「里面的按钮禁没禁用」。
        //
        // 这里列的是一组固定的关键组件，每个给出：
        //   文本、可见性、位置尺寸、内部按钮、以及中心点的命中诊断。
        //
        // 加的组件必须同时登记到 `observe_page` 的字段校验里
        // 由 OBSERVE_FIELDS 统一管；这里只是具体实现的表达式。
        "probe" => {
            r#"(() => {
  // 关注的关键组件。按主线顺序排，一眼能看出走到哪一步。
  const keys = [
    'PanelStatusRowAccessValue',
    'PanelStatusRowStatusValue',
    'PanelStatusRowIpValue',
    'ActionsRow',
    'ServerInfoPanel',
    // 2026-12-09 加：搜索框经常「被 div 挡住」，而错误信息只给 tagName，
    // 看不出是谁。把它的命中诊断放进来，一次就能定位拦截者是谁、在哪、多大。
    'MapServerSearchField',
    'MapServerSearchInput'
  ];
  const out = {};
  for (const k of keys) {
    const el = document.querySelector(`[data-component-name="${k}"]`);
    if (!el) { out[k] = null; continue; }
    const r = el.getBoundingClientRect();
    const btns = [...el.querySelectorAll('button,[role="button"]')].map(b => {
      const br = b.getBoundingClientRect();
      return {
        text: (b.innerText || '').trim().slice(0, 40),
        disabled: b.disabled === true || b.getAttribute('aria-disabled') === 'true',
        visible: br.width > 1 && br.height > 1
      };
    });
    // 中心点命中测试：那个坐标上真正是什么元素。
    //
    // 这是整个 probe 最有用的字段。被挡住时这里直接给出拦截者的
    // tag / class / 坐标 / 文本，比错误信息里一个光秃秃的 "div" 有用得多。
    let hit = null;
    try {
      const cx = r.left + r.width / 2, cy = r.top + r.height / 2;
      if (cx >= 0 && cy >= 0 && cx <= innerWidth && cy <= innerHeight) {
        const top = document.elementFromPoint(cx, cy);
        const owned = !!top && (top === el || el.contains(top));
        const desc = (n) => n ? {
          tag: n.tagName ? n.tagName.toLowerCase() : '?',
          // class 只取前 60 字：够认人，又不至于把回执撑大
          cls: (typeof n.className === 'string' ? n.className : '').slice(0, 60),
          name: n.getAttribute ? n.getAttribute('data-component-name') : null,
          rect: (() => { const b = n.getBoundingClientRect();
            return [Math.round(b.left), Math.round(b.top), Math.round(b.width), Math.round(b.height)]; })(),
          text: (n.innerText || '').trim().slice(0, 40)
        } : null;
        hit = { onTop: owned, at: [Math.round(cx), Math.round(cy)],
                top: owned ? null : desc(top) };
      }
    } catch (e) { hit = { error: e.message }; }

    out[k] = {
      text: (el.innerText || '').trim().slice(0, 200),
      visible: r.width > 1 && r.height > 1,
      rect: [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)],
      hit,
      buttons: btns.length ? btns : undefined
    };
  }
  return JSON.stringify(out);
})()"#
        }
        _ => return None,
    })
}

/// 把一步动作的输出解析成 JSON，供 `result` 使用。
///
/// 两种形态：
/// - `observe_page` 的 note 就是纯 JSON；
/// - `ext_trigger ext_state` 的 note 是 `"ext_state {json}"`（前缀是工作流名）。
///
/// 不管形态，**解析不出就返回 None**，不塞半个对象进 result ——
/// 混进一个 `{"ext_state": "..."}` 会让下游以为读到了字段，
/// 而真相是那一步什么都没读出来。
/// 判断一个动作的输出算不算「读数」，算的话写进 `observed`。
///
/// ## 为什么抽成函数
///
/// 同一个判断在两处要用：顶层 `for (idx, action)` 循环和脚本里的 `for (i, step)`。
/// 2026-12-10 实测的坑：只在脚本那处加了 `HelperCall`，忘了顶层 ——
/// 于是「直接用 actions 数组下发的任务」拿不到 WS 回执，
/// 而「跑脚本」能拿到。同一个能力，两种行为，查起来极其费劲。
///
/// ## 判据
///
/// 不是「动作是不是只读」，而是「输出是不是一个 JSON 对象」：
///
/// - `observe_page` / `ext_state`：只读，输出就是读数
/// - `helper_call`：读写都有，但它的回执（登录状态、服务器清单、文件清单）
///   同样是判断下一步的依据。写操作的回执就是「写成功了没有」的证据。
///
/// 反过来，`observe_shot` 的输出是一句描述、`ui_click` 是 `click xxx @1,2`，
/// 都不是 JSON 对象，`parse_step_output` 会把它们拒掉，自然进不了 result。
fn collect_reading(action: &Action, note: &str, observed: &mut serde_json::Map<String, Value>) {
    let worth = matches!(
        action,
        Action::ObservePage { .. } | Action::HelperCall { .. }
    ) || matches!(action, Action::ExtTrigger { kind } if kind == "ext_state");
    if !worth {
        return;
    }
    let Some(obj) = parse_step_output(note).and_then(|v| v.as_object().cloned()) else {
        return;
    };

    // **回执本身带 `type` 时，用它做前缀。**
    //
    // 2026-12-10 实测：`get.login.status` 和 `loadout` 两份回执
    // 都只有 `data` 一个字段，靠累积成数组也分不清哪个是哪个。
    // 而回执里的 `type`（`COR3_AUTOJOB_SAI_LOGIN_STATUS` /
    // `COR3_AUTOJOB_LOADOUT`）本来就是用来区分的 —— 它是扩展自己写的。
    //
    // 所以：有 `type` 时把整份回执挂到 `type` 名下，
    // 形如 `{"COR3_AUTOJOB_SAI_LOGIN_STATUS": {...}}`。
    // 这样面板/脚本可以按名字直接取，不用猜数组顺序。
    //
    // 没有 `type` 的（`observe_page` 的 probe / versions 之类）保持原样，
    // 它们本来就只有一个来源。
    if let Some(kind) = obj.get("type").and_then(Value::as_str) {
        if kind.starts_with("COR3_") {
            let kind = kind.to_string();
            let whole = Value::Object(obj);
            match observed.get_mut(&kind) {
                None => {
                    observed.insert(kind, whole);
                }
                Some(existing) => {
                    // 同名回执读多次（比如 hack 前后各读一次）时累积成数组，
                    // 那正是「前后对比」需要的东西。
                    if let Some(arr) = existing.as_array_mut() {
                        arr.push(whole);
                    } else {
                        let first = existing.clone();
                        *existing = serde_json::json!([first, whole]);
                    }
                }
            }
            return;
        }
    }

    for (k, val) in obj {
        // **同名键不能直接覆盖，要留成数组。**
        //
        // 2026-12-10 实测：一份诊断脚本里连着两次 `helper_call` ——
        // `get.login.status` 和 `get.map`。两份回执都有 `data` 字段，
        // 后一个把前一个盖掉了，于是 result 里只剩服务器拓扑，
        // 登录状态（hackTools / activeAccess）一个字都没留下。
        //
        // 那种丢失极难发现：任务 done、字段看着齐全、只是内容不全。
        //
        // 现在的做法：
        //   - 第一次出现，直接放
        //   - 第二次出现同名键，把它变成数组 `[旧, 新]`
        //   - 第三次往后，追加进数组
        //
        // 这样「两次读数的差异」也能一眼看出来（对比数组两个元素），
        // 那正是「换装前后」「hack 前后」这类判断需要的。
        match observed.get_mut(&k) {
            None => {
                observed.insert(k, val);
            }
            Some(existing) => {
                if existing.is_array() {
                    if let Some(arr) = existing.as_array_mut() {
                        arr.push(val);
                    }
                } else {
                    let first = existing.clone();
                    *existing = serde_json::json!([first, val]);
                }
            }
        }
    }
}

fn parse_step_output(note: &str) -> Option<Value> {
    let trimmed = note.trim();
    // 第一形态：整串就是 JSON。但**必须是对象**才算数 ——
    // 一个裸字符串（比如被 Display 污染后的 `"{\"alarms\":1}"`）
    // 虽然是合法 JSON，却不是一个「读数的结果」。
    // 放行它会让下游以为读到了字段，实际那一步什么都没读出来。
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if v.is_object() {
            return Some(v);
        }
    }
    // 第二形态：`ext_state {json}` —— 剥掉前缀再试，同样要求是对象。
    let (_, rest) = trimmed.split_once(' ')?;
    match serde_json::from_str::<Value>(rest.trim()) {
        Ok(v) if v.is_object() => Some(v),
        _ => None,
    }
}

fn first_number(s: &str) -> Option<f64> {
    let mut buf = String::new();
    let mut started = false;
    for ch in s.chars() {
        if ch.is_ascii_digit() || (started && ch == '.') || (started && ch == ',') {
            if ch != ',' {
                buf.push(ch);
            }
            started = true;
        } else if started {
            break;
        }
    }
    buf.parse::<f64>().ok()
}

fn base64_decode(s: &str) -> Result<Vec<u8>> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0u32;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => continue,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
        let _ = TABLE;
    }
    Ok(out)
}

/// 把脚本某一步的失败包成一条**带完整原因链**的错误消息。
///
/// ## 为什么单独抽出来
///
/// 2026-12-09 实测的坑：这里原来用 `anyhow::Context` 的 `with_context`，
/// 它会拼成「脚本 X 第 8 步失败: 点击失败 ... not-found」——
/// 但 `anyhow` 的 `Display` **只显示最外层**，而服务器把它存进
/// `result.error` 时取的是 `e.to_string()`，于是真正的原因被吞掉了，
/// 只剩「脚本 X 第 8 步失败」。
///
/// 后果不是「不好看」，而是**执行 agent 判不出失败类型**：
/// `classify_failure` 拿不到「not-found」，判成 Unknown，不敢自动解封，
/// 账号就那样卡在 blocked 一整天。
///
/// 抽成纯函数是为了能直接测行为（给一个真错误、断言输出里含底层原因），
/// 而不是在源码里找某个格式化字符串 —— 那样注释里也有，断言会自证。
fn step_error(name: &str, step: usize, e: &anyhow::Error) -> anyhow::Error {
    anyhow!("脚本 {name} 第 {step} 步失败：{e:#}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 脚本失败必须报出**底层原因**，不能只留「第 N 步失败」。
    ///
    /// 这条测的是行为：造一个带 context 链的真错误，断言输出里同时有
    /// 「第 8 步」和底层那句「not-found」。
    ///
    /// 之前的写法是在源码里找 `{e:#}` 这个格式化字符串 ——
    /// **注释里也有，断言会自证**（本项目反复踩的第 N 次「扫描器扫到自己」）。
    /// 现在抽成纯函数 `step_error`，直接测它吐出来的东西。
    ///
    /// 为什么这条重要：`classify_failure` 靠错误文本判断该怎么处理。
    /// 底层原因被吞掉 → 判成 Unknown → 不敢自动解封 → 账号卡在 blocked 一整天。
    #[test]
    fn step_error_keeps_the_underlying_reason() {
        use anyhow::Context;

        // 造一个和真实点击失败同形的错误链：
        // 底层是 not-found，外面套一层「第 8 步」
        let inner = anyhow::anyhow!(
            r#"点击失败 [data-component-name="TabBarItem-NETWORK_MAP"]：{{"ok":false,"reason":"not-found"}}"#
        );
        let with_ctx = Err::<(), _>(inner).context("外层上下文").unwrap_err();

        let msg = step_error("mainline-step3-connect", 8, &with_ctx).to_string();

        assert!(
            msg.contains("第 8 步"),
            "必须保留步号，不然看不出卡在哪：{msg}"
        );
        assert!(
            msg.contains("not-found"),
            "**底层原因必须出现**。被吞掉的话 classify_failure 判成 Unknown，\
             账号就卡在 blocked 不会自动解封：{msg}"
        );

        // 反向确认：如果只取最外层（anyhow 的 Display 默认行为），
        // 就只剩 context，看不到 not-found —— 这正是原来的 bug。
        let outer_only = with_ctx.to_string();
        assert!(
            !outer_only.contains("not-found"),
            "前提校验：anyhow 的 Display 确实只给最外层，\
             所以必须用 {{:#}} 才能拿到完整链"
        );
    }

    #[test]
    fn parses_status_output() {
        let text = "OPERATIVE STATUS\nCredits: 17,620 CR\nRenown: 10.395 [79/200]\n";
        let (c, r) = parse_status(text).unwrap();
        assert_eq!(c, 17620);
        assert!((r - 10.395).abs() < 0.001);
    }

    /// 截图失败**不许**把整条任务判死。
    ///
    /// 这是一个真事故的成因：2026-12-06 三个号全 `blocked`，根因是 `observe_shot`
    /// 在 `Page.captureScreenshot` 超时后直接 `?` 抛出，任务记 `failed`；
    /// 连续三次后 `no_progress >= max_no_progress`，账号进 `blocked`，再也接不到活。
    /// 截图是**观察**动作、不是写操作——它失败只说明这一步没拿到图，
    /// 不该让「读余额」这种真正有价值的步骤一起作废。
    ///
    /// 这里钉的是源码契约（真正的 CDP 失败没法在单测里造）：
    /// `ObserveShot` 分支必须走 `match ... Err(e)` 而不是 `?`。
    #[test]
    fn failed_screenshot_does_not_fail_the_task() {
        let src = include_str!("executor.rs");
        let body = src
            .split("Action::ObserveShot { tag } =>")
            .nth(1)
            .expect("找不到 ObserveShot 分支")
            .split("Action::ObservePage")
            .next()
            .unwrap_or("");

        assert!(
            !body.contains("screenshot_b64().await?"),
            "截图失败不许用 `?` 直接抛出：那会让整条任务 failed，三次后账号 blocked"
        );
        assert!(
            body.contains("match cdp.screenshot_b64().await"),
            "截图失败必须被 match 住，走降级分支"
        );
        assert!(
            body.contains("screenshot-failed"),
            "失败要在 evidence 里留一条 `screenshot-failed`，否则事后查不出「这一步没图」"
        );
        assert!(
            body.contains("已跳过，不影响任务"),
            "结果里要明说这一步没成但任务继续，别让人以为图拍到了"
        );
    }

    #[test]
    fn returns_none_when_missing() {
        assert!(parse_status("页面还在加载").is_none());
    }

    /// 脚本统计要能进回执：跑了多少、跳过多少，一眼看出参数对不对得上。
    #[test]
    fn playbook_report_counts_skipped_steps() {
        let stats = vec![
            PlaybookStat {
                name: "market-refresh".into(),
                ran: 3,
                skipped: 2,
                args: cor3_common::args_snapshot(&json!({"jobId":"FREEL_1"})),
            },
            PlaybookStat {
                name: "status-snapshot".into(),
                ran: 2,
                skipped: 0,
                args: cor3_common::args_snapshot(&Value::Null),
            },
        ];
        let (rows, skipped) = playbook_report(&stats);
        assert_eq!(skipped, 2);
        assert_eq!(rows[0]["name"], "market-refresh");
        assert_eq!(rows[0]["ran"], 3);
        assert_eq!(rows[0]["skipped"], 2);
        assert_eq!(rows[1]["skipped"], 0);
        // 参数快照随每一行进回执：只看「跳过 2 步」分不清是没写还是写了空串
        assert_eq!(rows[0]["args"]["jobId"], "FREEL_1");
        assert_eq!(rows[1]["args"], json!({}), "没给参数就是空对象");
    }

    /// `ui_click` 的 DOM 点击必须派发完整事件序列。
    ///
    /// 2026-12-07 在真页面上验证过：游戏界面**没有 canvas，全是 DOM**，
    /// 每个组件带 `data-component-name="TabBarItem-UPDATER"`、`close-app-btn` 这种稳定标识。
    /// 但只调 `el.click()` 时灵时不灵——组件多数监听 pointer/mouse 的按下抬起。
    /// 补全 `pointerdown → mousedown → pointerup → mouseup → click` 之后 100% 触发
    /// （点 UPDATER 真的弹出更新器窗口，`close-app-btn` 真的关掉它）。
    /// 开任务栏应用必须能走 `ui_click` + `TabBarItem-XXX`，因为 `app_open` 认不出英文名。
    ///
    /// 钉的是 2026-12-08 实测踩到的坑：
    /// `{"do":"app_open","app":"TERMINAL"}` 报 `桌面上找不到应用 TERMINAL` ——
    /// 终端窗口标题是中文「终端」，`body.innerText` 里没有 `TERMINAL` 这个词。
    /// 失败被记成 `unknown`，**连几次把账号推进 `blocked`**（本轮 seq2 被推了两次）。
    ///
    /// 这条测试守两件事：
    /// 1. 报错信息里要**明确告诉人该怎么改**，否则下一个人还得再踩一次；
    /// 2. `ui_click` 必须支持 `[data-component-name="TabBarItem-XXX"]` 这种语义选择器。
    #[test]
    fn app_open_failure_tells_you_to_use_tabbar_selector() {
        let src = include_str!("executor.rs");
        let at = src.find("async fn open_app").expect("找不到 open_app");
        let end = src[at..]
            .find("/// 在终端里输入一条命令")
            .map(|i| at + i)
            .unwrap_or(src.len());
        let body = &src[at..end];

        assert!(
            body.contains("TabBarItem-"),
            "报错必须提示改用 ui_click + TabBarItem-XXX。\
             不提示的话，下一个人还得再踩一次「英文名找不到」"
        );
        assert!(
            body.contains("innerText"),
            "必须说清根因是按 innerText 找显示名 —— 否则看报错只会以为是「应用没开」"
        );

        // ui_click 的选择器分支要真的能按 data-component-name 定位。
        // 2026-12-09：查询动作挪进了 `cdp::element_hit_test_js`（先查元素、
        // 算坐标、验遮挡，一步做完），所以 `querySelector` 不在分支体内了。
        // 断言改成「分支用了那个 helper，且 helper 里真的有 querySelector」。
        //
        // 2026-12-11 两次踩同一个坑：先是 3000 字符不够，改成 6000 还是不够 ——
        // 加 `inside` 之后那个分支长了很多（找容器 + 打标记 + 两个失败分支 + 诊断）。
        //
        // 固定窗口天生会随代码增长而失效。改成**按分支边界找**：
        // 从 `Action::UiClick {` 到下一个同级 `Action::` 分支为止。
        // 这样无论分支多长都正确。
        let click_at = src.find("Action::UiClick {").expect("找不到 UiClick 分支");
        let tail = &src[click_at..];
        let end = tail.find("\n            Action::").unwrap_or(tail.len());
        let click_body = &tail[..end];
        assert!(
            click_body.contains("element_hit_test_js"),
            "ui_click 必须用 element_hit_test_js 定位并验遮挡 —— \
             TabBarItem-XXX 就是靠它在 data-component-name 上查的"
        );
        let cdp_src = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cdp.rs"),
        )
        .expect("读不到 cdp.rs");
        assert!(
            cdp_src.contains("document.querySelector"),
            "定位动作在 cdp::element_hit_test_js 里，必须真的用 querySelector"
        );
    }

    /// `ui_components` 会截断（`truncated=true`），不能拿它断言「组件不存在」。
    ///
    /// 2026-12-08 实测踩到：seq2 的 `total=121` 但 `items` 只有 120；
    /// 浏览器与 Updater 开着时前 40 个名额被它们占掉，
    /// **Messenger 的 40 多个组件全被挤出了可见范围**。
    /// 我一度据此判断「seq2 没有 Messenger 组件」，关掉窗口后它们全在。
    ///
    /// 这条守的是：表达式必须把 `total` 与 `truncated` **一起吐出来**，
    /// 让读的人能立刻看出「你看到的不是全部」。
    #[test]
    fn ui_components_reports_truncation() {
        let e = observe_expr("ui_components").expect("ui_components 应当被允许");
        assert!(
            e.contains("truncated"),
            "必须报 truncated —— 不报的话，看到 120 条会以为是全部，\
             于是把「被截断挤掉」误判成「组件不存在」"
        );
        assert!(
            e.contains("total"),
            "必须报 total（去重后的真实总数），才能和 items 的长度对比"
        );
    }

    /// 双击必须在**同一个 JS 执行里**连派发，不能写成两条 `ui_click`。
    ///
    /// 这条钉的是 2026-12-08 实测：
    /// 桌面文件夹 `Chris_Tong_Intel` 需要**双击**才打开。
    /// 写成两条 `ui_click` 时，两次点击之间隔着一次 CDP 往返，
    /// 浏览器**不认这是双击** —— 结果是文件夹被选中（蓝色高亮）、界面没动。
    /// 截图 `data/evidence/2026-12-08/dbl-seq2-200023.png` 就是这个状态。
    ///
    /// 双击的判定窗口是几百毫秒，只有把两次点击放进同一个 JS 执行里才能稳定命中。
    ///
    /// 断言四件事：
    /// 1. `count` 字段存在且上限 3（再多就不是双击而是连点器，那是 G7 的事）；
    /// 2. JS 里有循环按 `times` 派发，不是只派发一次；
    /// 3. 双击要额外补一个 `dblclick`（有些组件只监听它）；
    /// 4. 连点必须用 selector 定位 —— 按文字定位两次匹配之间 DOM 可能已变。
    #[test]
    fn double_click_dispatches_twice_in_one_eval() {
        let src = include_str!("executor.rs");
        let at = src.find("Action::UiClick {").expect("找不到 UiClick 分支");
        let end = src[at..]
            .find("Action::UiType")
            .map(|i| at + i)
            .unwrap_or(src.len());
        let body = &src[at..end];

        assert!(
            body.contains("count"),
            "必须有 count 字段：文件夹双击打不开就是缺了它"
        );
        assert!(
            body.contains("clamp(1, 3)"),
            "连点上限必须是 3 —— 再多就是连点器，该由 G7 拦，不是这里悄悄放行"
        );
        assert!(
            body.contains("click_xy_times"),
            "双击必须走 click_xy_times（真实鼠标 + clickCount）。\
             合成事件绕过命中测试，被挡住时也会报成功"
        );
        assert!(
            body.contains("click_by_text_count_js"),
            "按文字定位也要支持连点：桌面文件夹就是这么打开的"
        );
    }

    /// `ui_click` 的动作签名必须区分单击与双击。
    ///
    /// 不区分的话，G6「同一动作重复」会把「双击打开文件夹」当成
    /// 重复点击同一个地方，第 6 次就报 G6 拦下来 ——
    /// 而那是完全正常的操作。
    #[test]
    fn click_signature_distinguishes_double_from_single() {
        let single = cor3_common::Action::UiClick {
            selector: Some("#a".into()),
            text: None,
            count: None,
            verify: None,
            inside: None,
            optional: false,
        };
        let double = cor3_common::Action::UiClick {
            selector: Some("#a".into()),
            text: None,
            count: Some(2),
            verify: None,
            inside: None,
            optional: false,
        };
        assert_ne!(
            single.signature(),
            double.signature(),
            "单击与双击必须是不同签名，否则 G6 会把双击当成重复点击拦掉"
        );
    }

    /// `helper_call` 必须在调用之前先确认函数存在。
    ///
    /// 这条钉的是 2026-12-08 实测的坑：`window[fn]` 不存在时抛 `TypeError`，
    /// 失败记成 `unknown`，**连几次把账号推进 `blocked`**（本轮 seq2 被推了三次）。
    /// 页面上有 91 个 `__cor3*` 函数、脚本只用 11 个，写脚本凭记忆填名字必然出错。
    ///
    /// **探测表达式本身由 `cdp::helper_exists_js` 单测**（那边是真行为测试）。
    /// 这里只钉三件靠源码结构就能确定的事：
    /// 1. 它确实调用了那个纯函数，而不是自己手搓一份；
    /// 2. 判断在调用之前；
    /// 3. 报错要说清「名字不存在」并指向 observe_page functions。
    #[test]
    fn helper_call_checks_function_exists_before_calling() {
        let src = include_str!("executor.rs");
        // 分支头现在带 waitFor/waitMs，所以只匹配到 `Action::HelperCall {` 就够，
        // 不把字段列表写死在断言里 —— 那种写法每加一个字段就要改测试，
        // 而测试守的从来不是「字段有几个」。
        let at = src
            .find("Action::HelperCall {")
            .expect("找不到 HelperCall 分支");
        let end = src[at..]
            .find("Action::Playbook")
            .map(|i| at + i)
            .unwrap_or(src.len());
        let body = &src[at..end];

        assert!(
            body.contains("helper_exists_js(func)"),
            "必须复用 cdp::helper_exists_js —— 那边有真行为测试；\
             自己手搓一份等于绕开了那层保护"
        );
        assert!(
            body.contains("页面上没有函数"),
            "报错要说清「这个名字不存在」，而不是含糊的调用失败 —— 两者处理方式完全不同"
        );
        assert!(
            body.contains("observe_page") && body.contains("functions"),
            "报错必须告诉人怎么拿真实清单 —— 光说「没有这个函数」，下一个人还是得猜"
        );
        let check_pos = body.find("helper_exists_js(func)").unwrap();
        let call_pos = body.find("Promise.resolve(window[").unwrap();
        assert!(check_pos < call_pos, "先判后调。顺序反了等于没判");
    }

    /// `ui_click` 必须先验遮挡，再用真实鼠标事件。
    ///
    /// 原来这条断言的是「派发 pointerdown/mousedown/pointerup/mouseup 四段」——
    /// 那是**合成事件**的做法，绕过浏览器命中测试：
    /// 元素被别的窗口挡住时，事件照样「派发成功」，任务报 ok，游戏里什么都没发生。
    ///
    /// 实测现场：`Chris_Tong_Intel` 文件夹压在 Messenger 上，
    /// 脚本点搜索框报 12 步全成功，截图一看根本没点到。
    ///
    /// 现在要求：
    /// 1. 点击前用 `elementFromPoint` 确认那个坐标上就是目标元素；
    /// 2. 被挡住要报错并**点名拦截者**，不能硬点；
    /// 3. 点击本身走 `click_xy_times`（真实鼠标，有命中测试）。
    #[test]
    fn ui_click_verifies_hit_test_before_clicking() {
        let src = include_str!("executor.rs");
        let at = src.find("Action::UiClick {").expect("找不到 UiClick 分支");
        let end = src[at..]
            .find("Action::UiType")
            .map(|i| at + i)
            .unwrap_or(src.len());
        let body = &src[at..end];

        assert!(
            body.contains("element_hit_test_js"),
            "必须先做命中测试：合成事件能绕过遮挡，真实鼠标不能"
        );
        assert!(
            body.contains("onTop"),
            "要看 elementFromPoint 那个点上的元素是不是目标自己"
        );
        assert!(
            body.contains("blocker"),
            "被挡住时要能报出拦截者是谁 —— 只说「点击失败」没法排查"
        );
        assert!(
            body.contains("被「"),
            "报错要说清「被哪个元素挡住」，而不是含糊的失败"
        );
        assert!(
            body.contains("click_xy_times"),
            "点击必须走真实鼠标事件（click_xy_times）"
        );
        let check = body.find("element_hit_test_js").unwrap();
        let click = body.find("click_xy_times").unwrap();
        assert!(check < click, "先验遮挡再点。顺序反了等于没验");
    }

    /// 按文字点击的 JS 也必须走完整事件序列（两条路径不能一个强一个弱）。
    #[test]
    fn click_by_text_dispatches_full_pointer_sequence() {
        let js = crate::cdp::click_by_text_js("UPDATER");
        for evt in ["pointerdown", "mousedown", "pointerup", "mouseup"] {
            assert!(js.contains(evt), "按文字点击缺少 {evt}");
        }
        assert!(js.contains("PointerEvent"));
        // 文字要能正确转义（引号、反斜杠不会破坏 JS）
        let tricky = crate::cdp::click_by_text_js(r#"he said "hi""#);
        assert!(
            tricky.contains(r#"\"hi\""#) || tricky.contains(r#"\"hi\""#),
            "引号没转义好"
        );
    }

    /// 回执里的参数快照不许带令牌——它是给面板看的，会被复制粘贴到聊天里。
    #[test]
    fn playbook_report_never_leaks_tokens() {
        let stats = vec![PlaybookStat {
            name: "daily-ops".into(),
            ran: 1,
            skipped: 1,
            args: cor3_common::args_snapshot(&json!({"token":"s3cr3t-value","jobId":""})),
        }];
        let (rows, _) = playbook_report(&stats);
        let text = serde_json::to_string(&rows).unwrap();
        assert!(!text.contains("s3cr3t"), "令牌漏进回执了：{text}");
        assert_eq!(rows[0]["args"]["token"], "***");
        // 空串必须原样留着：那正是「总管给了参数但没填」的证据
        assert_eq!(rows[0]["args"]["jobId"], "");
    }

    /// 没跑过脚本的任务，结果里不该出现空的 playbooks 字段。
    #[test]
    fn with_books_keeps_result_clean_without_playbook() {
        let v = with_books(json!({"url": "/x"}), &[]);
        assert!(v.get("playbooks").is_none());
        assert!(v.get("skippedSteps").is_none());

        let stats = vec![PlaybookStat {
            name: "daily-ops".into(),
            ran: 4,
            skipped: 1,
            args: cor3_common::args_snapshot(&json!({})),
        }];
        let v = with_books(json!({"url": "/x"}), &stats);
        assert_eq!(v["skippedSteps"], 1);
        assert_eq!(v["playbooks"][0]["name"], "daily-ops");
        // 原有字段不能被覆盖
        assert_eq!(v["url"], "/x");
    }

    /// 观察字段是封闭集合，只读且不碰页面状态。
    /// `taskbar` 必须只读，且必须吐出「锁在不在」。
    ///
    /// 这个字段是 2026-12-08 逼出来的：`ui_components` 按名字去重，
    /// seq2 上 `TabBarItem-NETWORK_MAP visible=true` 看着一切正常，
    /// 点下去毫无反应 —— 而截图里那个图标明明带锁。
    ///
    /// **去重把「锁」这个关键信息洗掉了**：锁是独立 DOM 节点，
    /// 不是任务栏项自己的属性，`ui_components` 只记名字，一个都不说。
    ///
    /// 测试钉三条：
    /// 1. 只读：不 click、不改 value、不导航；
    /// 2. 必须查锁（`Lock`），否则这字段和 `ui_components` 没区别；
    /// 3. 必须同时看内部与邻近两种位置，因为结构随应用变。
    #[test]
    fn taskbar_reports_lock_state_and_is_read_only() {
        let e = observe_expr("taskbar").expect("taskbar 应当被允许");
        let low = e.to_lowercase();

        assert!(
            low.contains("lock"),
            "必须查锁。不查锁的话，这字段和 ui_components 没区别 —— \
             而 ui_components 正是把「带锁」这个信息洗掉的那个"
        );
        assert!(
            e.contains("lockInside") && e.contains("lockNearby"),
            "锁可能在这个元素内部，也可能是它的兄弟/父级里的独立节点，\
             三种都要查（实测 Loadout/Stash 是内部，任务栏主项是外部浮层）"
        );
        // **输出必须直接来自查询结果，不许写死。**
        //
        // 这条是补的：我最初只断言表达式里出现 `Lock` 字样，
        // 然后把 `lockInside: hasLockInside` 改成 `lockInside: false` 做反证 ——
        // **测试照样绿**。因为查询代码还在，只是结果被扔了。
        // 断言要落在「输出 → 查询变量」这条赋值上。
        assert!(
            e.contains("lockInside: hasLockInside") && e.contains("lockNearby: hasLockSibling"),
            "输出必须直接来自查询变量。写成 `lockInside: false` 这种硬编码，\
             查询跑了也白跑，而断言「表达式里有 Lock」是查不出来的"
        );
        assert!(e.contains("TabBarItem-"), "必须只扫任务栏项");

        // 只读：这几个词一个都不许出现
        for bad in [
            ".click(",
            "dispatchevent",
            "location.reload",
            "location.href =",
            "window.open",
            ".value =",
        ] {
            assert!(!low.contains(bad), "taskbar 表达式里出现了写操作：{bad}");
        }
    }

    /// `components` 必须只读、按名字去重、且不吐坐标。
    ///
    /// 这个字段是 2026-12-09 逼出来的：`ui_components` 封顶 120 条，
    /// seq3 实测 137 个组件，被截掉的 17 个里就有 Market / Loadout / SAI
    /// 这些主线必须用到的选择器 —— 于是写脚本只能靠猜，猜出来的选择器
    /// 点下去只会报 not-found。
    ///
    /// 测试钉四条：
    /// 1. 只读：不 click、不改 value、不导航、不派发事件；
    /// 2. 必须去重（`seen`），否则几百个同名格子会把清单撑爆；
    /// 3. **不许吐坐标**（`getBoundingClientRect` 只用来判可见性，
    ///    结果里不能带 `rect` / `left` / `top`）—— 否则它和 `ui_components`
    ///    一样会被撑大，而它存在的理由恰恰是不撑大；
    /// 4. 必须真的扫 `[data-component-name]`。
    #[test]
    fn components_lists_every_name_without_coordinates() {
        let e = observe_expr("components").expect("components 应当被允许");
        let low = e.to_lowercase();

        assert!(
            e.contains("[data-component-name]"),
            "必须按组件名扫描；换成别的选择器就扫不到真实组件"
        );
        assert!(
            e.contains("seen"),
            "必须去重。同名组件在仓库这种界面有成百上千个，\
             不去重会把回执撑到几百 KB，而它存在的理由正是不撑大"
        );

        // 只读
        for bad in [
            ".click(",
            "dispatchevent",
            "location.reload",
            "location.href =",
            "window.open",
            ".value =",
        ] {
            assert!(!low.contains(bad), "components 表达式里出现了写操作：{bad}");
        }

        // 不许吐坐标：结果对象里不能有这些键
        for bad in ["rect:", "left:", "top:", "width:", "height:"] {
            assert!(
                !e.contains(bad),
                "components 不许吐坐标（发现 {bad}）。\
                 它只用 getBoundingClientRect 判可见性，回执里只留 name 与 visible。\
                 带坐标会让它和 ui_components 一样被撑大"
            );
        }
    }

    #[test]
    fn observe_fields_are_closed_set() {
        for f in OBSERVE_FIELDS {
            assert!(observe_expr(f).is_some(), "{f} 应当被允许");
        }
        // 典型误用：想读什么就写什么，必须拒绝
        for f in ["eval", "cookie", "document.cookie", "", "reload"] {
            assert!(observe_expr(f).is_none(), "{f} 不该被允许");
        }
        // 任何表达式里都不能出现刷新/导航
        for f in OBSERVE_FIELDS {
            let e = observe_expr(f).unwrap().to_lowercase();
            for bad in [
                "location.reload",
                "location.href =",
                "window.open",
                "navigate",
            ] {
                assert!(!e.contains(bad), "{f} 的表达式里出现了 {bad}");
            }
        }
    }

    /// `addressbar` 必须只读，且不许把「猜出来的前缀」当成事实。
    ///
    /// 这个字段是 2026-12-07 实测逼出来的：`ui_type` 往 `AddressBarInput` 打了
    /// `corietech.corie`，截图显示成 `CORIEcorietech.corie` —— `CORIE` 是地址栏
    /// 自带的固定前缀，删不掉（退格键在这栏无效）。于是「输完就回车」会导航到
    /// `CORIEcorietech.corie`，一个不存在的地址。
    ///
    /// 测试钉两条：
    /// 1. 表达式只读（不点、不输入、不改 value、不导航）；
    /// 2. 它把 `shown` 与 `inputValue` **两个真实值都吐出来**，不自己判「前缀是什么」。
    ///    猜错的判据比没有判据更危险 —— 一个写死的 `prefix:"CORIE"` 会在地址栏
    ///    换成别的前缀时给出错误结论，而那种错误看起来像是「已经验过了」。
    #[test]
    fn addressbar_field_is_readonly_and_does_not_guess() {
        let e = observe_expr("addressbar").expect("addressbar 应当被允许");

        // 只读：不能出现任何写操作
        for bad in [
            ".click(",
            "dispatchEvent",
            "value =",
            ".value=",
            "focus()",
            "location.href =",
            "location.assign",
            "reload",
        ] {
            assert!(
                !e.contains(bad),
                "addressbar 的表达式里出现了写操作 {bad}：观察字段必须只读"
            );
        }

        // 两个真实值都要给出来
        assert!(e.contains("shown"), "要给出显示层的内容");
        assert!(e.contains("inputValue"), "要给出隐藏 input 的 value");
        assert!(
            e.contains("TopBarAddressBar") || e.contains("AddressBarInput"),
            "要按 data-component-name 定位，不能按坐标或文字"
        );

        // 不许把前缀写死成结论
        assert!(
            !e.contains("\"CORIE\"") && !e.contains("'CORIE'"),
            "不许把前缀写死 —— 地址栏前缀不是恒定的事实，写死会给出假判据"
        );
    }

    /// `ui_components` 是 `ui_click` 的配套：先列出来，才知道该点什么。
    ///
    /// 2026-12-07 在真号上发现游戏界面**没有 canvas、全是 DOM**，每个组件带
    /// `data-component-name`。这个字段就是把那些名字导出来，比让人凭截图猜坐标靠谱。
    /// 三条硬要求：
    /// - 名字去重（同一个组件有隐藏副本，不去重会刷出一屏同名条目）；
    /// - 带 `visible`（同名的只有一个真显示，点错副本等于没点）；
    /// - 有上限 + `truncated`（仓库格子之类会有成百上千个，不封顶一条回执几百 KB）。
    #[test]
    fn ui_components_lists_clickable_names_safely() {
        let e = observe_expr("ui_components").expect("ui_components 应当被允许");
        assert!(
            e.contains("data-component-name"),
            "要按语义标识取，不靠坐标"
        );
        assert!(e.contains("getBoundingClientRect"), "要带可见性判断");
        assert!(e.contains("visible"), "输出里要有 visible 字段");
        assert!(
            e.contains("findIndex(x => x.name === v.name)"),
            "要去重：同组件常有隐藏副本"
        );
        assert!(
            e.contains("slice(0, 120)"),
            "要有上限，否则大界面一条回执几百 KB"
        );
        assert!(e.contains("truncated"), "截断了要标出来，别让人以为看全了");
        assert!(e.contains("total"), "要给出实际总数，才知道截掉多少");
        // 只读：不许出现点击/输入
        for bad in [".click(", "dispatchEvent", "value =", "focus("] {
            assert!(!e.contains(bad), "观察动作里不许出现 {bad}");
        }
    }

    /// 面板读数里的 `[24/200]` 以前抓到了又被扔掉（只留在 `raw` 里）。
    /// 结果就是「进度有没有动」永远判不出来，`expect` 里那条进度子句永远落在「无法判定」。
    #[test]
    fn status_from_panel_reads_progress() {
        // 真实回包：`grab()` 返回的是字符串，`toNum()` 返回的是数字，两种都得认
        let payload = r#"{"credits":9992,"renown":10.12,"progress":"24","total":"200",
            "freel":"FREEL_01A1BE30-A281","sample":"余额 CR 9,992 10.12 名望 [24/200]"}"#;
        let s = status_from_panel(payload).expect("这份读数应当解得出来");
        assert_eq!(s.credits, 9992);
        assert!((s.renown - 10.12).abs() < 0.001);
        assert_eq!(s.progress, Some(24));
        assert_eq!(s.total, Some(200));
        assert!(s.raw.contains("[24/200]"), "原始回包要留着，排查靠它");
    }

    /// 面板上还没有 `[n/m]`（刚进游戏、面板没渲染完）时，进度就该是 None。
    /// 塞个 0 进去会让 `progress >= 1` 这种期望被误判成未达标——没读到不等于读到 0。
    #[test]
    fn status_from_panel_leaves_progress_empty_when_absent() {
        let s = status_from_panel(r#"{"credits":5000,"renown":3.5}"#).unwrap();
        assert_eq!(s.progress, None);
        assert_eq!(s.total, None);

        // 数字形态也认（万一哪天 JS 那边换了写法）
        let s =
            status_from_panel(r#"{"credits":5000,"renown":3.5,"progress":7,"total":50}"#).unwrap();
        assert_eq!(s.progress, Some(7));
    }

    /// 余额读不到 = 这份读数不可信，要返回 None 让调用方去走终端那条退路，
    /// 而不是带着 `credits: 0` 继续往下跑（那会记出一笔「余额归零」的假账）。
    /// `extension` 字段必须**只读**，且能区分「扩展没加载」与「定时器为零」。
    ///
    /// 这是步 7 的证据来源：节点每 30 分钟跑一次 `maintain_extension`，
    /// 日志里有「扩展开关已维持 alarms=N」，但那条日志只在节点本机 ——
    /// B 机的看不到，而且只代表「那一刻」。这个字段让服务器能随时问。
    ///
    /// 三条硬要求，缺一条这个字段就不能用来当证据：
    /// 1. **只读**：不许 `chrome.alarms.create` / `chrome.storage.sync.set`。
    ///    侦察动作能改状态的话，「查到的」和「它自己改的」就分不清了。
    /// 2. **`present:false` 要能表达「扩展没注入」**，不能跟「扩展在但没闹钟」混成一个值。
    /// 3. **`alarms:-1` 表达「拿不到 alarms API」**，与「真的 0 个」区分开。
    #[test]
    fn extension_field_is_readonly_and_distinguishes_missing_from_zero() {
        let e = observe_expr("extension").expect("extension 应当被允许");

        for bad in [
            "chrome.alarms.create",
            "chrome.storage.sync.set",
            ".set(",
            "create(",
        ] {
            assert!(
                !e.contains(bad),
                "extension 字段里出现了写操作 {bad}：观察字段必须只读，\
                 否则「查到的状态」和「它自己改的状态」分不清"
            );
        }

        assert!(
            e.contains("present: false") || e.contains("present:false"),
            "扩展没注入时要返回 present:false，不能和「有扩展但没闹钟」混为一谈"
        );
        assert!(
            e.contains("alarms = -1"),
            "拿不到 alarms API 时要给 -1，不能报 0 —— 0 表示「拿到了，确实是零个」"
        );
        assert!(
            e.contains("chrome.alarms.getAll"),
            "必须真的读 getAll，不能只数字段名"
        );
    }

    /// `ext_state` 必须真的只读，且输出能直接当证据。
    ///
    /// 补步 7 时发现的困境：要证「六个环境定时器数 > 0」，原本只有两条路 ——
    /// 看节点日志（只在节点本机、只代表那一刻），
    /// 或用 `auto_jobs`（它会 `chrome.alarms.create`，等于「为查状态先改状态」）。
    /// 观察类动作不能有副作用，所以单独开了这个只读的。
    #[test]
    fn ext_state_is_readonly_and_returns_counts() {
        let src = include_str!("executor.rs");
        let at = src.find("\"ext_state\" =>").expect("找不到 ext_state 分支");
        // 截到下一个分支开头
        let tail = &src[at..(at + 1800).min(src.len())];

        assert!(
            !tail.contains("chrome.alarms.create"),
            "ext_state 不许建 alarm：观察动作有副作用，查到的数就不可信"
        );
        assert!(
            !tail.contains("chrome.storage.sync.set"),
            "ext_state 不许写 storage：理由同上"
        );
        assert!(
            tail.contains("chrome.alarms.getAll"),
            "必须真读 getAll 才能给数量"
        );
        assert!(
            tail.contains("alarms = -1"),
            "拿不到 alarms API 要给 -1，不能报 0 —— 0 表示「拿到了确实是零个」"
        );
        assert!(
            tail.contains("missing"),
            "要报出「哪些键不存在」，否则分不清「开关是 false」和「根本没写过」"
        );
    }

    /// `parse_step_output` 必须能吃下两种 note 形态，且**不许把带引号的串当成功**。
    ///
    /// 这里钉的是 2026-12-07 踩到的坑：
    /// `ext_state {v}` 里 `v` 是 `Value::String`，Display 会连引号一起打进去，
    /// 得到 `ext_state "{\"alarms\":1}"` —— 看着像 JSON，`from_str` 却失败。
    /// 表现极具误导：**任务报 done，result 里却什么都没有**。
    #[test]
    fn parse_step_output_handles_both_forms_and_rejects_quoted_json() {
        // observe_page 的形态：纯 JSON
        let a = parse_step_output(r#"{"url":"https://os.cor3.gg/"}"#);
        assert_eq!(
            a.and_then(|v| v.get("url").and_then(|x| x.as_str()).map(str::to_string)),
            Some("https://os.cor3.gg/".into()),
            "纯 JSON 应当能解析"
        );

        // ext_state 的形态：`ext_state {json}`
        let b = parse_step_output(r#"ext_state {"alarms":1,"on":["autoChoose"]}"#);
        assert_eq!(
            b.and_then(|v| v.get("alarms").and_then(|x| x.as_i64())),
            Some(1),
            "带前缀的 JSON 应当能解析"
        );

        // 被 Display 污染过的形态：引号包住了整个 JSON —— 必须返回 None
        let bad = parse_step_output(r#"ext_state "{\"alarms\":1}""#);
        assert!(
            bad.is_none(),
            "带引号包裹的串不该被当成解析成功 —— \
             那会让下游以为读到了字段，实际是那一步什么都没读出来"
        );

        // 完全不是 JSON
        assert!(parse_step_output("ok").is_none());
        assert!(parse_step_output("").is_none());
    }

    /// `versions` 字段必须只读、且能区分「不是函数」与「调用失败」。
    ///
    /// 这条钉的是 2026-12-08 踩到的坑：
    /// `helper_call __cor3WebVersion` 报 `TypeError: window.__cor3WebVersion is not a function`
    /// —— 说明这些键**存在但不是函数**。`helper_call` 只会 `window[fn](...)`，
    /// 对非函数必然抛错，所以「读版本」这条路不能走 helper_call。
    ///
    /// 三条硬要求：
    /// 1. 只读：不许写 localStorage / 改 window 上的值；
    /// 2. 是函数才调用，非函数原样取出（`typeof` 判过）；
    /// 3. 调用失败要留下 `[call failed: ...]`，不能吞掉 ——
    ///    吞掉的话「读不到」和「读到了空」分不清。
    #[test]
    fn versions_field_is_readonly_and_handles_non_functions() {
        let e = observe_expr("versions").expect("versions 应当被允许");

        for bad in [
            "localStorage.setItem",
            "localStorage.removeItem",
            "delete window[",
        ] {
            assert!(
                !e.contains(bad),
                "versions 字段里出现了写操作 {bad}：观察字段必须只读"
            );
        }
        // `out.window[k] = v` 写的是**本地结果对象**，不是页面的 window。
        // 所以不能简单禁 `window[k] =`（那会误伤）。只禁真正的全局写入：
        // 直接给 `window.xxx =` 赋值，或 `window[k] =` 而不带 `out.` 前缀。
        assert!(
            !e.contains("\n  window[") && !e.contains("window.__cor3"),
            "不许直接往页面的 window 上写东西"
        );
        assert!(
            e.contains("typeof v === 'function'"),
            "必须先判类型再调用 —— 不判就会对非函数抛 TypeError，\
             那正是 helper_call __cor3WebVersion 失败的原因"
        );
        assert!(
            e.contains("call failed"),
            "调用失败要留下标记，不能吞掉：吞掉的话「读不到」和「读到了空」分不清"
        );
        assert!(
            e.contains("localStorage.key"),
            "要扫 localStorage —— 版本可能记在那里而不是 window 上"
        );
    }

    /// `app_close` 必须真的关掉窗口，且必须**回读确认**。
    ///
    /// 这条钉的是 2026-12-08 发现的真 bug：
    /// 原来 `app_close` 只往 document 派发一个 `Escape` 就返回 Ok，
    /// **而且完全忽略 `app` 参数**。
    ///
    /// 实测后果：`{"do":"app_close","app":"BROWSER"}` 报 done，
    /// 但 `Application-BROWSER` 依然在 DOM 里（组件数 88 前后不变）—— 窗口根本没关。
    /// 于是后续「点 NETWORK_MAP」落在被遮住的区域，画面完全不动，任务依旧报 done。
    ///
    /// **这条坑很深**：任务成功、日志干净、截图却什么都没变。
    /// 唯一能发现的地方是对比操作前后的组件数。
    ///
    /// 断言三件事：
    /// 1. 必须用到 `app` 参数（拼 `Application-<APP>` 选择器）；
    /// 2. 必须点 `close-app-btn`；
    /// 3. 必须**回读确认**窗口真的没了，不能点完就报成功。
    #[test]
    fn app_close_really_closes_and_verifies() {
        let src = include_str!("executor.rs");
        let at = src
            .find("Action::AppClose { app } =>")
            .expect("找不到 AppClose 分支");
        let end = src[at..]
            .find("Action::TerminalCmd { cmd } =>")
            .map(|i| at + i)
            .unwrap_or(src.len());
        let tail = &src[at..end];
        assert!(tail.len() > 500, "AppClose 分支太短，截取可能失效");

        assert!(
            tail.contains("Application-${{appName}}") || tail.contains("Application-{}"),
            "必须用 app 参数拼 `Application-<APP>` 选择器 —— \
             原来那版完全忽略 app，传什么都只按 Escape"
        );
        assert!(tail.contains("close-app-btn"), "必须点真正的关闭按钮");
        assert!(
            tail.contains("Application-{}") && tail.contains("as_bool() == Some(true)"),
            "必须回读确认窗口真的没了：`probe` 查 `Application-<APP>` 是否还在，\
             查到还在就报错。不回读的话，点了没反应也会报 done —— \
             那正是原来的毛病：任务成功、日志干净、截图却什么都没变"
        );
    }

    /// 脚本失败时必须报出**底层原因**，不能只留「第 N 步失败」。
    ///
    /// 2026-12-09 实测的坑：原来用 `with_context`，`anyhow` 的 Display
    /// 只显示最外层，而服务器存 `result.error` 时取的是 `to_string()`——
    /// 真正的原因被吞掉了，只剩「脚本 X 第 8 步失败」。
    ///
    /// 后果不是「不好看」，而是**执行 agent 判不出失败类型**：
    /// `classify_failure` 拿不到「not-found」，判成 Unknown，不敢自动解封，
    /// 账号就那样卡在 blocked 一整天。
    ///
    /// 脚本里的只读步骤，读数必须回到 result，不能只活在 evidence 的文本里。
    ///
    /// 2026-12-09 修的真 bug：`playbook` 分支把子步骤的返回值整个丢掉，
    /// 只回一句「执行 4 步」。
    ///
    /// 后果：写一份只读诊断脚本（读 progress / versions / taskbar），
    /// 跑完 result 里只有 `steps` 和 `url` —— 数据一个字都没出来。
    /// 那等于这个脚本白跑，而写主线脚本最需要的恰恰是这些读数。
    #[test]
    fn playbook_probe_output_reaches_result() {
        let src = include_str!("executor.rs");

        // execute 的签名必须带 observed
        let sig_at = src.find("async fn execute(").expect("找不到 execute");
        let sig_end = src[sig_at..]
            .find(") -> Result<String>")
            .map(|i| sig_at + i)
            .unwrap_or(sig_at + 2000);
        let sig = &src[sig_at..sig_end];
        assert!(
            sig.contains("observed: &mut serde_json::Map<String, Value>"),
            "execute 必须接收 observed：不接收的话脚本里的 observe 结果无处可写"
        );

        // playbook 分支里必须把子步骤的读数并进 observed。
        //
        // 具体写法是调 `collect_reading`（2026-12-10 抽出来的共用函数），
        // 所以断言落在「这里调了它」而不是「这里内联了 parse_step_output」——
        // 后者会把「规则只有一份」这个更重要的性质反过来当成缺陷。
        let pb_at = src
            .find("Action::Playbook { name, args } =>")
            .expect("找不到 playbook 分支");
        let pb_end = src[pb_at..]
            .find("Action::Wait { ms } =>")
            .map(|i| pb_at + i)
            .unwrap_or(src.len());
        let pb = &src[pb_at..pb_end];
        assert!(
            pb.contains("collect_reading("),
            "playbook 分支里必须调 collect_reading 把子步骤的读数并进 observed。\
             只有最外层那份不够 —— 脚本跑的每一步都是子步骤"
        );
    }

    #[test]
    fn status_from_panel_needs_credits() {
        assert!(status_from_panel(r#"{"renown":3.5,"progress":"7"}"#).is_none());
        assert!(status_from_panel("页面还在加载").is_none());
        assert!(status_from_panel("").is_none());
    }

    /// 护栏必须在**执行之前**检查。顺序反了就是真事故。
    ///
    /// 这条钉的是 `run_task` 里的两行相对位置：
    ///
    /// ```text
    /// for (idx, action) in task.actions.iter().enumerate() {
    ///     if let Err(hit) = guard.check(action, false) { ... return Outcome { ... } }   // ← 先查
    ///     let step_result = self.execute(...).await;                                    // ← 后做
    /// ```
    ///
    /// **为什么值得单独一条测试**：`restore` 那类清档命令一旦漏过护栏，
    /// 后果是不可逆的丢档。而「先查后做」这个顺序在代码里只是两个相邻语句，
    /// 谁为了「把日志打全一点」把 execute 提到 check 之前，编译器不会报错，
    /// 测试也不会红 —— 除非有这条。
    ///
    /// 断言方式：取 `for (idx, action)` 到第一次 `self.execute(` 之间的源码，
    /// 要求 `guard.check` 出现在这段里。这比数行号稳（加注释不会让它红），
    /// 又比「跑一遍看结果」快（不需要真浏览器）。
    #[test]
    fn guard_runs_before_any_action_executes() {
        let src = include_str!("executor.rs");
        let loop_at = src
            .find("for (idx, action) in task.actions.iter().enumerate()")
            .expect("找不到逐动作执行的循环 —— 循环写法变了就要同步改这条测试");
        let exec_at = src[loop_at..]
            .find("self\n                .execute(")
            .or_else(|| src[loop_at..].find("self.execute("))
            .expect("找不到 execute 调用");
        let window = &src[loop_at..loop_at + exec_at];

        assert!(
            window.contains("guard.check(action"),
            "护栏检查没有出现在「执行动作」之前。\n\
             这是清档事故的防线：顺序反了，restore 会先打到浏览器再被拦，等于没拦。\n\
             实际 window:\n{window}"
        );
    }

    /// G4 必须在节点侧真能触发 —— `frozen` 要从服务器一路传到 `guard.check`。
    ///
    /// **这条钉的是一个真实缺口**（2026-12-07 发现）：
    /// 节点侧 `guard.check(action, frozen)` 的第二个参数原本**写死成 `false`**，
    /// 因为 `Task` 结构里没有这个字段、`ServerMsg::Task` 也不带。
    /// 结果 G4 在节点侧永远不触发。
    ///
    /// 服务器侧 `validate_task` 虽然会拦，但那是在**入队时**判的。
    /// 如果账号是在任务入队**之后**才被冻结，这条任务照样会跑到浏览器上执行写操作 ——
    /// 冻结形同虚设。
    ///
    /// 断言三件事，缺一条这个洞就还在：
    /// 1. `run_task` 有 `frozen` 参数
    /// 2. `guard.check` 用的是它，不是字面量 `false`
    /// 3. `handle_task` 与 `link.rs` 都把它传下来了
    #[test]
    fn frozen_flag_reaches_the_guard() {
        let exec_src = include_str!("executor.rs");
        assert!(
            exec_src.contains("frozen: bool"),
            "run_task 必须接收 frozen 参数"
        );
        // **不能直接扫 include_str! 找 `guard.check(action, false)`** ——
        // 这条断言自己的文字里就含那个串，扫到自己，永远红。
        // 这个坑在这个项目已经踩到第四次（前三次：文档守卫识别不出常量表、
        // 发布校验扫到自己的注释、架构守卫扫到自己）。
        //
        // 改成只看「真正以 if let 开头的调用行」，注释和字符串都不匹配。
        let real_calls: Vec<&str> = exec_src
            .lines()
            .map(|l| l.trim())
            .filter(|l| l.starts_with("if let Err(hit) = guard.check(action"))
            .collect();
        assert!(
            !real_calls.is_empty(),
            "找不到真正的 guard.check 调用行 —— 循环写法变了就要同步改这条测试"
        );
        for line in &real_calls {
            assert!(
                line.contains("frozen"),
                "guard.check 的调用行写死了其它值：{line}\n\
                 必须是 frozen —— 写死 false 的话 G4 在节点侧永远不触发"
            );
        }

        let link_src = include_str!("link.rs");
        assert!(
            link_src.contains("frozen: bool"),
            "handle_task 必须接收 frozen"
        );
        assert!(
            link_src.contains("run_task(task, frozen,"),
            "handle_task 必须把 frozen 传给 run_task"
        );
        assert!(
            link_src.contains("frozen,"),
            "link.rs 从 ServerMsg::Task 解出 frozen 后要往下传"
        );
    }

    /// 服务器必须真的下发 frozen，否则节点收到的永远是默认 `false`。
    #[test]
    fn server_sends_the_frozen_flag() {
        let api_src = include_str!("../../server/src/api.rs");
        assert!(
            api_src.contains("ServerMsg::Task { task, frozen }"),
            "服务器下发任务时要带 frozen 字段"
        );
        assert!(
            api_src.contains("read_only"),
            "frozen 的值要来自账号的 read_only"
        );

        let common_src = include_str!("../../common/src/lib.rs");
        assert!(
            common_src.contains("frozen: bool"),
            "ServerMsg::Task 里必须有 frozen 字段"
        );
    }

    ///
    /// 补的是上一条的另一面：检查在执行前，但检查失败后如果只是 `continue`，
    /// 后面的动作照样会跑 —— 而 `restore` 之后往往紧跟一个 `y` 确认，
    /// 那才是真正落刀的动作。
    #[test]
    fn guard_rejection_returns_instead_of_continuing() {
        let src = include_str!("executor.rs");
        let at = src
            .find("if let Err(hit) = guard.check(action")
            .expect("找不到 guard.check 的 Err 分支");
        // 取这之后的 900 字符，足够覆盖整个 Err 块
        let tail = &src[at..(at + 900).min(src.len())];
        assert!(
            tail.contains("return Outcome"),
            "护栏拒绝后必须 `return Outcome`，不能 `continue`。\n\
             否则 restore 被拦了，后面紧跟的 `y` 确认还是会执行 —— 那才是落刀那一下。\n\
             实际:\n{tail}"
        );
    }
}
